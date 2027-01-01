//! Resolve PR metadata to immutable local comparisons on the request worker.
mod cache;
use super::{Changes, Failure, Pull, Revisions, github};
use crate::git::{
    self,
    review::{PrFetchTarget, Store},
};
use crate::timing::{Phase, Progress};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

impl From<&Pull> for PrFetchTarget {
    fn from(p: &Pull) -> Self {
        Self {
            number: p.number,
            base_branch: p.base_branch.clone(),
            base_oid: p.base_oid.clone(),
            head_oid: p.head_oid.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct PrComparisonLoader {
    pub parent: Arc<AtomicBool>,
    pub progress: Progress,
    pub root: PathBuf,
    pub retention: crate::git::review::Retention,
    pub target: Option<PrFetchTarget>,
    pub store: Option<Arc<Store>>,
}

fn error(s: &str) -> Failure {
    Failure::Message(s.to_owned())
}

impl PrComparisonLoader {
    pub(super) fn changes(
        &self,
        repo: &str,
        target: &PrFetchTarget,
        selection: Option<(Option<&str>, &str)>,
        cancel: &AtomicBool,
    ) -> Result<Changes, Failure> {
        let setup = self.progress.enter(Phase::Setup);
        let url = github::fetch_url(&self.root, repo).ok_or(Failure::NoRemote)?;
        let store = match &self.store {
            Some(s) if s.retention() == self.retention => Arc::clone(s),
            _ => Arc::new(Store::open(&self.root, self.retention).map_err(error)?),
        };
        drop(setup);
        store
            .ensure(&url, target, cancel, &self.progress)
            .map_err(error)?;
        let (base, head) = selection.unwrap_or((Some(&target.base_oid), &target.head_oid));
        compare(store, &url, base, head, cancel, &self.progress)
    }
}

pub(super) fn compare(
    store: Arc<Store>,
    url: &str,
    base: Option<&str>,
    head: &str,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Result<Changes, Failure> {
    for oid in base.into_iter().chain([head]) {
        if oid.len() != 40 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(error("Invalid comparison revision."));
        }
    }
    let root = &store.root;
    let resolving = progress.enter(Phase::MergeBase);
    let before = match base {
        Some(base) => git::merge_base_commit(root, base, head)
            .ok_or_else(|| error("No merge base available. Fetch more history and retry."))?,
        None => store.parent(head).map_err(error)?,
    };
    drop(resolving);
    store
        .prepare_objects(url, &[&before, head], cancel, progress)
        .map_err(error)?;
    let _changes = progress.enter(Phase::Changes);
    let entry = cache::Entry::open(root, store.retention(), &before, head);
    let files = if let Some(files) = entry.as_ref().and_then(cache::Entry::read) {
        files
    } else {
        let files = git::review::changed_files(root, &before, head, cancel)
            .map_err(|e| error(&e.to_string()))?;
        if let Some(entry) = entry
            && !cancel.load(std::sync::atomic::Ordering::Relaxed)
            && entry.write(&files).is_ok()
        {
            cache::schedule_eviction();
        }
        files
    };
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(error("Cancelled"));
    }
    Ok(assemble(store, before, head, files))
}

pub(super) fn cached(
    root: &std::path::Path,
    repo: &str,
    target: &PrFetchTarget,
    cancel: &AtomicBool,
) -> Option<Changes> {
    let base = &target.base_oid;
    let head = &target.head_oid;
    gix::ObjectId::from_hex(base.as_bytes()).ok()?;
    gix::ObjectId::from_hex(head.as_bytes()).ok()?;
    github::fetch_url(root, repo)?;
    let before = git::merge_base_commit(root, base, head)?;
    let store = Arc::new(Store::open(root, git::review::Retention::Persistent).ok()?);
    let entry = cache::Entry::open(root, store.retention(), &before, head)?;
    let files = entry.read()?;
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    Some(assemble(store, before, head, files))
}

fn assemble(
    store: Arc<Store>,
    before: String,
    head: &str,
    files: Vec<git::ChangedFile>,
) -> Changes {
    let hunks = files
        .iter()
        .enumerate()
        .flat_map(|(i, f)| (0..f.hunk_count).map(move |h| (i, h)))
        .collect();
    Changes {
        revisions: Revisions {
            before_oid: before,
            after_oid: head.into(),
            store: Some(store),
        },
        patches: vec![super::SourceDocument::None; files.len()],
        files,
        hunks,
        ..Default::default()
    }
}

#[test]
fn local_target_prepares_and_paints_with_no_api_or_checkout_reads() {
    use crate::test_support::{TempDir, git};
    let dir = TempDir::with_files("pinned-pr", &[("lib.rs", "fn original() {}\n")]);
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "original"]);
    let base = git::commit_id(&dir, "HEAD").unwrap();
    dir.write("lib.rs", "fn reviewed() {}\n");
    git(&dir, &["commit", "-am", "head"]);
    let head = git::commit_id(&dir, "HEAD").unwrap();
    git(
        &dir,
        &["remote", "add", "origin", "git@github.com:org/main.git"],
    );
    dir.write("lib.rs", "fn dirty() {}\n");
    let target = PrFetchTarget {
        number: 3,
        base_branch: "main".into(),
        base_oid: base,
        head_oid: head,
    };
    for retention in [
        git::review::Retention::Persistent,
        git::review::Retention::Session,
    ] {
        let (tx, rx) = std::sync::mpsc::channel();
        let checkout = PrComparisonLoader {
            progress: Progress(Some(tx)),
            root: dir.to_path_buf(),
            retention,
            ..Default::default()
        };
        let cancel = AtomicBool::default();
        let changes = checkout
            .changes("org/main", &target, None, &cancel)
            .unwrap();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                Phase::Setup,
                Phase::Checking,
                Phase::MergeBase,
                Phase::Objects,
                Phase::Changes
            ]
        );
        assert_eq!(changes.files.len(), 1);
        let (center, base) =
            super::document::document(changes.revisions, &changes.files[0], &cancel).unwrap();
        assert_eq!(base, target.base_oid);
        let super::SourceDocument::Diff { parsed, .. } = center else {
            panic!("missing document")
        };
        let sources = parsed.sources.as_ref().unwrap();
        assert_eq!(sources.old.as_ref().unwrap().text, "fn original() {}\n");
        let after = sources.new.as_ref().unwrap();
        assert_eq!(after.text, "fn reviewed() {}\n");
        assert_eq!(after.retention, retention);
        assert!(after.colors("lib.rs").is_some());
    }
}

#[test]
fn local_replacements_bypass_cached_comparisons() {
    use crate::test_support::{TempDir, git};
    let dir = TempDir::with_files("pr-replacements", &[("file.rs", "base")]);
    git(&dir, &["init"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "initial"]);
    let base = git::commit_id(&dir, "HEAD").unwrap();
    dir.write("file.rs", "head");
    git(&dir, &["commit", "-am", "head"]);
    let head = git::commit_id(&dir, "HEAD").unwrap();
    let run = || {
        let store = Store::open(&dir, git::review::Retention::Persistent).unwrap();
        compare(
            Arc::new(store),
            "offline",
            Some(&base),
            &head,
            &AtomicBool::default(),
            &Progress::default(),
        )
        .unwrap()
        .files
    };
    assert_eq!(run().len(), 1);
    git(&dir, &["replace", "HEAD^{tree}", "HEAD~1^{tree}"]);
    assert!(cache::Entry::open(&dir, git::review::Retention::Persistent, &base, &head).is_none());
    assert_eq!(
        run(),
        git::review::changed_files(&dir, &base, &head, &AtomicBool::default()).unwrap()
    );
}

#[cfg(test)]
mod navigation;
