//! On-disk rkyv cache for file models and tree models.
//!
//! The key is the format version, the grammar, and the blob id. A write lands
//! in a temporary file in the same directory and then renames into place.
//! `access` checks the bytes. A rejected file is deleted and the caller
//! processes the blob again.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use rkyv::util::AlignedVec;

use crate::model::PackedFile;
use crate::tree::TreeModel;

/// On-disk cache format generation embedded in cache paths.
///
/// `v20` records Python context manager aliases.
/// `v21` records parsed names and function documentation for navigation.
/// `v22` records JSX component calls in JavaScript and TSX.
pub const FORMAT_VERSION: &str = "v22";

/// Disk-backed cache storing archived [`PackedFile`] and [`TreeModel`] payloads.
#[derive(Debug)]
pub struct Cache {
    root: PathBuf,
    budget: Option<u64>,
}

impl Cache {
    /// Opens a cache rooted at `root` with no eviction budget.
    pub fn open(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            budget: None,
        }
    }

    /// Platform cache directory from `directories`. `None` when the home
    /// directory cannot be found.
    pub fn project() -> Option<Self> {
        directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
            .map(|dirs| Self::open(dirs.cache_dir()))
    }

    /// Sets the soft byte budget enforced during cache eviction.
    #[must_use]
    pub fn with_budget(mut self, budget: u64) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Returns the root directory of this cache.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Loads a cached file archive for `(grammar, blob_id)`, building and storing it on a miss.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] on filesystem errors or [`CacheError::Archive`] if serialization
    /// or archive validation fails.
    pub fn load_or_build(
        &self,
        grammar: &str,
        blob_id: &str,
        build: impl FnOnce() -> PackedFile,
    ) -> Result<AlignedVec, CacheError> {
        if let Some(bytes) = self.load_blob(grammar, blob_id)? {
            return Ok(bytes);
        }
        let model = build();
        self.store_blob(grammar, blob_id, &model)
    }

    /// Loads and validates a cached [`PackedFile`] archive if present.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] if reading an existing cache file fails.
    pub fn load_blob(
        &self,
        grammar: &str,
        blob_id: &str,
    ) -> Result<Option<AlignedVec>, CacheError> {
        let path = self.blob_path(grammar, blob_id);
        load_checked(&path, |bytes| {
            rkyv::access::<crate::model::ArchivedPackedFile, rkyv::rancor::Error>(bytes).is_ok()
        })
    }

    /// Serializes, validates, and atomically stores a [`PackedFile`] archive.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Archive`] if serialization or validation fails, or [`CacheError::Io`]
    /// if writing or evicting cache files fails.
    pub fn store_blob(
        &self,
        grammar: &str,
        blob_id: &str,
        model: &PackedFile,
    ) -> Result<AlignedVec, CacheError> {
        let path = self.blob_path(grammar, blob_id);
        let bytes =
            rkyv::to_bytes::<rkyv::rancor::Error>(model).map_err(|_| CacheError::Archive)?;
        let bytes = store_checked(&path, &bytes, |bytes| {
            rkyv::access::<crate::model::ArchivedPackedFile, rkyv::rancor::Error>(bytes).is_ok()
        })?;
        self.evict(&[])?;
        Ok(bytes)
    }

    /// Loads and validates a cached [`TreeModel`] archive if present.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] if reading an existing cache file fails.
    pub fn load_tree(&self, tree_id: &str) -> Result<Option<AlignedVec>, CacheError> {
        let path = self.tree_path(tree_id);
        load_checked(&path, |bytes| {
            rkyv::access::<crate::tree::ArchivedTreeModel, rkyv::rancor::Error>(bytes).is_ok()
        })
    }

    /// Serializes, validates, and atomically stores a [`TreeModel`] archive.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Archive`] if serialization or validation fails, or [`CacheError::Io`]
    /// if writing or evicting cache files fails.
    pub fn store_tree(&self, tree_id: &str, model: &TreeModel) -> Result<AlignedVec, CacheError> {
        let path = self.tree_path(tree_id);
        let bytes =
            rkyv::to_bytes::<rkyv::rancor::Error>(model).map_err(|_| CacheError::Archive)?;
        let bytes = store_checked(&path, &bytes, |bytes| {
            rkyv::access::<crate::tree::ArchivedTreeModel, rkyv::rancor::Error>(bytes).is_ok()
        })?;
        self.evict(&[])?;
        Ok(bytes)
    }

    /// Returns the on-disk path for a cached blob archive.
    pub fn blob_path(&self, grammar: &str, blob_id: &str) -> PathBuf {
        let prefix = blob_id.get(..2).unwrap_or("00");
        self.root
            .join("code")
            .join(FORMAT_VERSION)
            .join("blobs")
            .join(grammar)
            .join(prefix)
            .join(format!("{blob_id}.rkyv"))
    }

    /// Returns the on-disk path for a cached tree archive.
    pub fn tree_path(&self, tree_id: &str) -> PathBuf {
        let prefix = tree_id.get(..2).unwrap_or("00");
        self.root
            .join("code")
            .join(FORMAT_VERSION)
            .join("trees")
            .join(prefix)
            .join(format!("{tree_id}.rkyv"))
    }

    /// Tree archives go first. Then the least recently used blob archives.
    /// `protected` blob ids stay, even past the budget.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] if scanning the cache directory fails.
    pub fn evict(&self, protected: &[String]) -> Result<(), CacheError> {
        self.evict_cancellable(protected, &AtomicBool::new(false))
    }

    /// Runs one maintenance pass. Cancellation stops scanning or deleting entries.
    /// Existing protected blobs remain available even over budget.
    ///
    /// # Errors
    /// Returns an I/O error when a directory cannot be scanned.
    pub fn evict_cancellable(
        &self,
        protected: &[String],
        cancel: &AtomicBool,
    ) -> Result<(), CacheError> {
        let Some(budget) = self.budget else {
            return Ok(());
        };
        let mut files = Vec::new();
        let version = self.root.join("code").join(FORMAT_VERSION);
        collect(&version.join("comparisons"), Kind::Tree, &mut files, cancel)?;
        collect(&version.join("highlights"), Kind::Tree, &mut files, cancel)?;
        collect(&version.join("trees"), Kind::Tree, &mut files, cancel)?;
        collect(&version.join("blobs"), Kind::Blob, &mut files, cancel)?;
        let mut total: u64 = files.iter().map(|file| file.len).sum();
        if total <= budget || cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let protected: std::collections::HashSet<_> = protected.iter().collect();

        files.sort_by(|left, right| {
            left.tree
                .cmp(&right.tree)
                .reverse()
                .then(left.modified.cmp(&right.modified))
        });
        for file in files {
            if total <= budget || cancel.load(Ordering::Relaxed) {
                break;
            }
            if !file.tree && protected.contains(&file.key) {
                continue;
            }
            if fs::remove_file(&file.path).is_ok() {
                total = total.saturating_sub(file.len);
            }
        }
        Ok(())
    }
}

struct Listed {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
    tree: bool,
    key: String,
}

#[derive(Clone, Copy)]
enum Kind {
    Tree,
    Blob,
}

fn collect(
    dir: &Path,
    kind: Kind,
    out: &mut Vec<Listed>,
    cancel: &AtomicBool,
) -> Result<(), CacheError> {
    if cancel.load(Ordering::Relaxed) || !dir.exists() {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|err| CacheError::io(dir, err))?;
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entry = entry.map_err(|err| CacheError::io(dir, err))?;
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            // A concurrent writer can publish its staging file after read_dir.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(CacheError::io(&path, err)),
        };
        if meta.is_dir() {
            collect(&path, kind, out, cancel)?;
            continue;
        }
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("rkyv" | "json")
        ) {
            continue;
        }
        let key = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        let tree = matches!(kind, Kind::Tree);
        out.push(Listed {
            path,
            len: meta.len(),
            modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            tree,
            key,
        });
    }
    Ok(())
}

fn read_aligned(path: &Path) -> Result<Option<AlignedVec>, CacheError> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read(path).map_err(|err| CacheError::io(path, err))?;
    let mut bytes = AlignedVec::new();
    bytes.extend_from_slice(&raw);
    Ok(Some(bytes))
}

fn touch(path: &Path) {
    if let Ok(file) = fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn write_atomic(path: &Path, bytes: &AlignedVec) -> Result<(), CacheError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| CacheError::io(parent, err))?;
    // Concurrent writers for the same cache key must never share a staging file.
    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).map_err(|err| CacheError::io(parent, err))?;
    tmp.write_all(bytes.as_slice())
        .map_err(|err| CacheError::io(tmp.path(), err))?;
    // Close the writer before publishing. On Windows a competing replacement
    // can fail while the published file still has an open handle.
    let tmp = tmp.into_temp_path();
    #[cfg(windows)]
    let tmp = {
        let mut pending = tmp;
        for delay in [1, 4, 16, 64] {
            match pending.persist(path) {
                Ok(()) => return Ok(()),
                Err(err) if matches!(err.error.raw_os_error(), Some(5 | 32)) => {
                    pending = err.path;
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                Err(err) => return Err(CacheError::io(path, err.error)),
            }
        }
        pending
    };
    tmp.persist(path)
        .map_err(|err| CacheError::io(path, err.error))?;
    Ok(())
}

fn load_checked(
    path: &Path,
    accept: impl FnOnce(&[u8]) -> bool,
) -> Result<Option<AlignedVec>, CacheError> {
    let Some(bytes) = read_aligned(path)? else {
        return Ok(None);
    };
    if accept(&bytes) {
        touch(path);
        Ok(Some(bytes))
    } else {
        let _ = fs::remove_file(path);
        Ok(None)
    }
}

fn store_checked(
    path: &Path,
    bytes: &AlignedVec,
    accept: impl FnOnce(&[u8]) -> bool,
) -> Result<AlignedVec, CacheError> {
    if !accept(bytes) {
        return Err(CacheError::Archive);
    }
    write_atomic(path, bytes)?;
    let mut owned = AlignedVec::new();
    owned.extend_from_slice(bytes);
    Ok(owned)
}

/// Errors produced when reading, validating, or writing the on-disk model cache.
#[non_exhaustive]
#[derive(Debug)]
pub enum CacheError {
    /// A filesystem operation on a cache path failed.
    Io {
        /// Path that caused the I/O failure.
        path: PathBuf,
        /// Underlying OS I/O error.
        source: std::io::Error,
    },
    /// An `rkyv` payload failed serialization or validation.
    Archive,
}

impl CacheError {
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "cache io {}: {source}", path.display())
            }
            Self::Archive => formatter.write_str("code model archive was rejected"),
        }
    }
}

impl std::error::Error for CacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Archive => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rkyv::util::AlignedVec;

    use super::Cache;
    use crate::extract::extract_with;
    use crate::hash::ObjectHash;
    use crate::hash::blob_id;
    use crate::language::by_id;
    use crate::model::publish;

    #[test]
    fn concurrent_writes_publish_one_complete_entry() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("same.rkyv");
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for tag in 1..=4 {
                let path = &path;
                let start = &start;
                scope.spawn(move || {
                    let mut bytes = AlignedVec::new();
                    bytes.extend_from_slice(&vec![tag; 65536]);
                    start.wait();
                    super::write_atomic(path, &bytes).unwrap();
                });
            }
        });
        let published = fs::read(path).unwrap();
        assert_eq!(published.len(), 65536);
        assert!((1..=4).contains(&published[0]));
        assert!(published.iter().all(|byte| *byte == published[0]));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_publish_removes_the_staging_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("occupied.rkyv");
        fs::create_dir(&path).unwrap();
        assert!(super::write_atomic(&path, &AlignedVec::new()).is_err());
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    fn model(src: &str) -> crate::model::PackedFile {
        let lang = by_id("rust").expect("rust");
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang.grammar()).unwrap();
        publish(extract_with(&mut parser, lang, src).unwrap().file)
    }

    #[test]
    fn hit_miss_grammar_edit_and_a_rejected_file() {
        let temp = tempfile::tempdir().unwrap();
        let cache = Cache::open(temp.path());
        let source = "fn parse() {}\n";
        let id = blob_id(source.as_bytes(), ObjectHash::Sha1);
        let mut builds = 0;
        let first = cache
            .load_or_build("rust", &id, || {
                builds += 1;
                model(source)
            })
            .unwrap();
        let second = cache
            .load_or_build("rust", &id, || {
                builds += 1;
                model(source)
            })
            .unwrap();
        assert_eq!(builds, 1);
        assert_eq!(first.as_slice(), second.as_slice());
        let other_grammar = cache
            .load_or_build("python", &id, || {
                builds += 1;
                model(source)
            })
            .unwrap();
        assert_eq!(builds, 2);
        assert!(cache.blob_path("rust", &id).exists());
        assert!(cache.blob_path("python", &id).exists());
        assert_ne!(cache.blob_path("rust", &id), cache.blob_path("python", &id));
        let _ = other_grammar;
        let edited = "fn parse() { let name = 1; }\n";
        let edited_id = blob_id(edited.as_bytes(), ObjectHash::Sha1);
        assert_ne!(id, edited_id);
        cache
            .load_or_build("rust", &edited_id, || {
                builds += 1;
                model(edited)
            })
            .unwrap();
        assert_eq!(builds, 3);
        assert!(cache.blob_path("rust", &id).exists());
        fs::write(cache.blob_path("rust", &id), b"not an archive").unwrap();
        cache
            .load_or_build("rust", &id, || {
                builds += 1;
                model(source)
            })
            .unwrap();
        assert_eq!(builds, 4);
        let bytes = cache.load_blob("rust", &id).unwrap().unwrap();
        assert!(
            rkyv::access::<crate::model::ArchivedPackedFile, rkyv::rancor::Error>(&bytes).is_ok()
        );
        let rust_path = cache.blob_path("rust", &id);
        let python_path = cache.blob_path("python", &id);
        assert!(rust_path.starts_with(cache.root().join("code").join(super::FORMAT_VERSION)));
        assert_ne!(rust_path, python_path);
    }

    #[test]
    fn a_previous_format_is_not_a_hit() {
        let temp = tempfile::tempdir().unwrap();
        let cache = Cache::open(temp.path());
        let source = "fn parse() {}\n";
        let id = blob_id(source.as_bytes(), ObjectHash::Sha1);
        let stale = temp
            .path()
            .join("code")
            .join("v8")
            .join("blobs")
            .join("python")
            .join(&id[..2])
            .join(format!("{id}.rkyv"));
        fs::create_dir_all(stale.parent().unwrap()).unwrap();
        fs::write(&stale, b"old archive").unwrap();
        let mut builds = 0;
        cache
            .load_or_build("python", &id, || {
                builds += 1;
                model(source)
            })
            .unwrap();
        assert_eq!(builds, 1, "a v8 archive is not the current index");
        assert!(stale.exists());
        assert!(cache.blob_path("python", &id).exists());
    }

    #[test]
    fn eviction_drops_tree_archives_before_protected_blobs() {
        let temp = tempfile::tempdir().unwrap();
        let cache = Cache::open(temp.path().join("trees"));
        let source = "fn parse() {}\n";
        let id = blob_id(source.as_bytes(), ObjectHash::Sha1);
        let file = model(source);
        cache.store_blob("rust", &id, &file).unwrap();
        let tree = crate::tree::TreeModel {
            paths: vec!["src/a.rs".to_owned()],
            blob_ids: vec![id.clone()],
            grammars: vec!["rust".to_owned()],
            defs: Vec::new(),
            names: Vec::new(),
            name_range: Vec::new(),
            name_defs: Vec::new(),
            calls: Vec::new(),
        };
        let tree_id = format!("ab{}", "cd".repeat(19));
        cache.store_tree(&tree_id, &tree).unwrap();
        assert!(cache.tree_path(&tree_id).exists());
        let tight = Cache::open(temp.path().join("trees")).with_budget(1);
        tight
            .evict_cancellable(&[], &std::sync::atomic::AtomicBool::new(true))
            .unwrap();
        assert!(cache.tree_path(&tree_id).exists());
        tight.evict(std::slice::from_ref(&id)).unwrap();
        assert!(
            !tight.tree_path(&tree_id).exists(),
            "a tree archive is the first victim once the budget is exceeded"
        );
        tight.evict(std::slice::from_ref(&id)).unwrap();
        assert!(
            cache.blob_path("rust", &id).exists(),
            "a blob the window has loaded stays"
        );
        tight.evict(&[]).unwrap();
        assert!(!cache.blob_path("rust", &id).exists());
    }
}
