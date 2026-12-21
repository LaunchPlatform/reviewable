//! Immutable Git file lists only. Live PR data and comment permissions never
//! enter the disk cache. All operations run on a comparison worker.
use crate::git::{ChangedFile, review::Retention};
use reviewable_model::Cache;
use std::{
    io::{Read, Write},
    path::PathBuf,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_HUNKS: usize = 1_000_000;

pub(super) struct Entry {
    path: PathBuf,
    base: gix::ObjectId,
    head: gix::ObjectId,
}

impl Entry {
    pub(super) fn open(
        root: &std::path::Path,
        retention: Retention,
        base: &str,
        head: &str,
    ) -> Option<Self> {
        if retention != Retention::Persistent
            || budget() == Some(0)
            || gix::open(root)
                .ok()?
                .objects
                .store_ref()
                .replacements()
                .next()
                .is_some()
        {
            return None;
        }
        Self::at(&Cache::project()?, base, head)
    }

    fn at(cache: &Cache, base: &str, head: &str) -> Option<Self> {
        let base = gix::ObjectId::from_hex(base.as_bytes()).ok()?;
        let head = gix::ObjectId::from_hex(head.as_bytes()).ok()?;
        let path = cache
            .root()
            .join("code")
            .join(reviewable_model::cache::FORMAT_VERSION)
            .join("comparisons/v1")
            .join(format!("{base}-{head}.json"));
        Some(Self { path, base, head })
    }

    pub(super) fn read(&self) -> Option<Vec<ChangedFile>> {
        let file = std::fs::File::open(&self.path).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if u64::try_from(bytes.len()).ok()? > MAX_BYTES {
            return None;
        }
        let (base, head, files): (String, String, Vec<ChangedFile>) =
            serde_json::from_slice(&bytes).ok()?;
        if gix::ObjectId::from_hex(base.as_bytes()).ok()? != self.base
            || gix::ObjectId::from_hex(head.as_bytes()).ok()? != self.head
            || !valid(&files)
        {
            return None;
        }
        Some(files)
    }

    pub(super) fn write(&self, files: &[ChangedFile]) -> std::io::Result<()> {
        if !valid(files) {
            return Ok(());
        }
        let dir = self.path.parent().expect("comparison cache directory");
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let mut writer = std::io::BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(
            &mut writer,
            &(self.base.to_string(), self.head.to_string(), files),
        )?;
        writer.flush()?;
        drop(writer);
        if tmp.as_file().metadata()?.len() <= MAX_BYTES {
            tmp.persist(&self.path)?;
        }
        Ok(())
    }
}

fn budget() -> Option<u64> {
    std::env::var("REVIEWABLE_CACHE_BYTES").ok()?.parse().ok()
}

// Coalesce budget checks and keep directory scans off the review path.
pub(super) fn schedule_eviction() {
    use std::sync::{OnceLock, mpsc};
    static EVICT: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let Some(limit) = budget() else { return };
    if let Some(tx) = EVICT.get_or_init(|| {
        let cache = Cache::project()?.with_budget(limit);
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("comparison-evict".into())
            .spawn(move || {
                for () in rx {
                    let _ = cache.evict(&[]);
                }
            })
            .ok()?;
        Some(tx)
    }) {
        let _ = tx.try_send(());
    }
}

fn valid(files: &[ChangedFile]) -> bool {
    let mut remaining = MAX_HUNKS;
    let path = |s: &str| !s.is_empty() && !s.contains('\0') && crate::worktree::safe_rel(s);
    files.iter().all(|f| {
        if f.hunk_count > remaining {
            return false;
        }
        remaining -= f.hunk_count;
        path(&f.path)
            && f.old_path.as_deref().is_none_or(path)
            && matches!(f.status.as_str(), "A" | "D" | "M" | "R" | "C" | "T")
    })
}

#[test]
fn restart_preserves_renames_but_rejects_wrong_revisions_and_damaged_entries() {
    let dir = tempfile::tempdir().unwrap();
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    let first = Entry::at(&Cache::open(dir.path()), &a, &b).unwrap();
    let file = ChangedFile {
        hunk_count: 2,
        status: "R".into(),
        path: "new.rs".into(),
        old_path: Some("old.rs".into()),
        stat: crate::git::FileStat::Renamed,
    };
    first.write(std::slice::from_ref(&file)).unwrap();
    let cache = Cache::open(dir.path());
    let reopened = Entry::at(&cache, &a, &b).unwrap();
    assert_eq!(reopened.read().unwrap(), std::slice::from_ref(&file));
    let other = Entry::at(&cache, &b, &a).unwrap();
    std::fs::copy(&first.path, &other.path).unwrap();
    assert!(other.read().is_none());
    std::fs::write(&first.path, b"[").unwrap();
    assert!(reopened.read().is_none());
    assert!(!valid(&[ChangedFile {
        hunk_count: usize::MAX,
        ..file
    }]));
    assert!(Entry::open(dir.path(), Retention::Session, &a, &b).is_none());
    assert!(Entry::at(&cache, "../other", &b).is_none());
    cache.with_budget(0).evict(&[]).unwrap();
    assert!(!first.path.exists());
}

#[test]
#[ignore = "release comparison cache probe using REVIEWABLE_BENCH_REPO"]
fn comparison_cache_latency() {
    use std::time::Instant;
    let root = PathBuf::from(std::env::var_os("REVIEWABLE_BENCH_REPO").unwrap());
    let base = crate::git::commit_id(&root, "HEAD~5").unwrap();
    let head = crate::git::commit_id(&root, "HEAD").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let entry = Entry::at(&Cache::open(temp.path()), &base, &head).unwrap();
    let cancel = std::sync::atomic::AtomicBool::default();
    let mut cold = Vec::new();
    let mut hits = Vec::new();
    for _ in 0..21 {
        let start = Instant::now();
        let files = crate::git::review::changed_files(&root, &base, &head, &cancel).unwrap();
        cold.push(start.elapsed());
        entry.write(&files).unwrap();
        let start = Instant::now();
        let restored = entry.read().unwrap();
        hits.push(start.elapsed());
        assert_eq!(restored, files);
    }
    cold.sort();
    hits.sort();
    println!(
        "File list median from Git {:?}, from disk {:?}",
        cold[10], hits[10]
    );
}
