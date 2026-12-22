//! Walk a working tree or pinned commit into published file models.
//!
//! The cache key is the blob id and the grammar. A hit loads the archive with
//! `rkyv::access` and copies the stored tables. It does not parse the blob again.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Instant;

use tree_sitter::Parser;

use reviewable_model::Cache;
use reviewable_model::Language;
use reviewable_model::MAX_FILE_BYTES;
use reviewable_model::ObjectHash;
use reviewable_model::PackedFile;
use reviewable_model::TreeInput;
use reviewable_model::TreeModel;
use reviewable_model::blob_id;
use reviewable_model::build_tree;
use reviewable_model::content_key;
use reviewable_model::extract_with;
use reviewable_model::for_path;
use reviewable_model::from_archived_bytes;
use reviewable_model::publish;
use reviewable_model::tree_from_archived_bytes;

use crate::worktree::rel_slash;
use crate::worktree::skip_dir;

const MAX_FILES: usize = 1_500;
const PROGRESS_FILE_STRIDE: usize = 16;

#[derive(Debug)]
pub(super) struct IndexedSource {
    pub(super) path: String,
    pub(super) blob_id: String,
    pub(super) grammar: String,
    pub(super) model: PackedFile,
    pub(super) source: String,
}

/// Only live for one comparison. Resolution stays outside these file facts.
pub(super) type SharedFiles = BTreeMap<String, Arc<IndexedSource>>;

pub(super) struct SnapshotIndex {
    pub(super) files: Vec<Arc<IndexedSource>>,
    pub(super) lockfile: Option<String>,
    pub(super) manifests: BTreeMap<String, String>,
    pub(super) tree: TreeModel,
    pub(super) files_skipped: usize,
    pub(super) truncated: bool,
}

pub(super) fn index_snapshot<F>(
    root: &Path,
    oid: Option<&str>,
    cache: Option<&Cache>,
    shared: &mut SharedFiles,
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Option<SnapshotIndex>, String>
where
    F: FnMut(super::IndexProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    report(super::IndexProgress {
        stage: super::IndexStage::Collecting,
        indexed: 0,
        total: None,
    });
    let hash = repo_hash(root);
    let mut truncated = false;
    let mut paths: Vec<String> = Vec::new();
    let mut revision = None;
    if let Some(oid) = oid {
        let tree = match crate::git::revision_sources(
            root,
            oid,
            |path| indexable(Path::new(path)),
            MAX_FILES,
            cancel,
        ) {
            Ok(tree) => tree,
            Err(crate::git::GitError::Cancelled) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        truncated = tree.truncated;
        paths.extend(tree.paths().map(str::to_owned));
        revision = Some(tree);
    } else {
        let mut local = Vec::new();
        if !collect(root, &mut local, &mut truncated, cancel) {
            return Ok(None);
        }
        paths.extend(local.iter().filter_map(|path| rel_slash(root, path)));
        paths.sort();
    }
    let read = |path: &str| match &revision {
        // Keep CRLF intact for raw Git byte addresses. A solitary CR is
        // removed by the diff renderer and would shift columns mid-line.
        Some(tree) => tree.read(path).filter(|text| {
            text.match_indices('\r')
                .all(|(at, _)| text.as_bytes().get(at + 1) == Some(&b'\n'))
        }),
        None => read_source(root, path),
    };
    Ok(
        index_files(paths, read, hash, cache, shared, cancel, report).map(|mut index| {
            index.truncated = truncated;
            index
        }),
    )
}

/// Build a syntax snapshot from a reviewed blob without accessing a checkout.
pub(super) fn review_tree(
    sources: &BTreeMap<String, String>,
    retention: crate::git::review::Retention,
    cancel: &AtomicBool,
) -> Option<SnapshotIndex> {
    let paths = sources
        .keys()
        .filter(|p| {
            indexable(Path::new(p))
                && u64::try_from(sources[*p].len()).is_ok_and(|n| n <= MAX_FILE_BYTES)
        })
        .cloned()
        .collect();
    index_files(
        paths,
        |p| sources.get(p).cloned(),
        ObjectHash::Sha1,
        (retention == crate::git::review::Retention::Persistent)
            .then(|| {
                #[cfg(test)]
                if let Some(path) = std::env::var_os("REVIEWABLE_BENCH_CACHE") {
                    return Some(Cache::open(path));
                }
                Cache::project()
            })
            .flatten()
            .as_ref(),
        &mut SharedFiles::new(),
        cancel,
        &mut |_| {},
    )
}

pub(super) fn single_file(
    path: &str,
    blob: &crate::highlight::Blob,
    cancel: &AtomicBool,
) -> Option<SnapshotIndex> {
    let lang = for_path(Path::new(path))?;
    if u64::try_from(blob.text.len()).ok()? > MAX_FILE_BYTES || cancel.load(Ordering::Relaxed) {
        return None;
    }
    let cache = (blob.retention == crate::git::review::Retention::Persistent)
        .then(Cache::project)
        .flatten();
    let mut stats = CacheStats::default();
    let model = load_model(
        cache.as_ref(),
        &mut None,
        lang,
        &blob.id,
        &blob.text,
        &mut stats,
        Some((blob, cancel)),
    )?;
    let files = vec![Arc::new(IndexedSource {
        path: path.into(),
        blob_id: blob.id.clone(),
        grammar: lang.id().into(),
        model,
        source: blob.text.clone(),
    })];
    let tree = load_tree(cache.as_ref(), &files, &mut stats, cancel);
    stats.report_errors();
    Some(SnapshotIndex {
        files,
        tree,
        lockfile: None,
        manifests: BTreeMap::new(),
        files_skipped: 0,
        truncated: false,
    })
}

#[derive(Default)]
struct FileResult {
    file: Option<Arc<IndexedSource>>,
    manifest: Option<(String, String)>,
    stats: CacheStats,
}

fn index_one(
    path: String,
    source: Option<String>,
    hash: ObjectHash,
    cache: Option<&Cache>,
    shared: &SharedFiles,
    parser: &mut Option<(String, Parser)>,
) -> FileResult {
    let mut stats = CacheStats::default();
    let Some(source) = source else {
        return FileResult::default();
    };
    let local = Path::new(&path);
    let manifest = local
        .file_name()
        .filter(|name| *name == "Cargo.toml")
        .map(|_| {
            let package = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            (package.to_owned(), source.clone())
        });
    let file = for_path(local).and_then(|lang| {
        // Hash the original bytes, including CRLF, just like Git.
        let id = blob_id(source.as_bytes(), hash);
        if let Some(file) = shared.get(&path)
            && file.blob_id == id
            && file.grammar == lang.id()
        {
            stats.hits += 1;
            return Some(Arc::clone(file));
        }
        let model = load_model(cache, parser, lang, &id, &source, &mut stats, None)?;
        Some(Arc::new(IndexedSource {
            path,
            blob_id: id,
            grammar: lang.id().to_owned(),
            model,
            source,
        }))
    });
    FileResult {
        file,
        manifest,
        stats,
    }
}

fn index_files(
    paths: Vec<String>,
    read: impl Fn(&str) -> Option<String>,
    hash: ObjectHash,
    cache: Option<&Cache>,
    shared: &mut SharedFiles,
    cancel: &AtomicBool,
    report: &mut impl FnMut(super::IndexProgress),
) -> Option<SnapshotIndex> {
    let mut manifests = BTreeMap::new();
    let mut files_skipped = 0;
    let mut paths = paths;
    let lockfile = paths
        .iter()
        .any(|p| p == "Cargo.lock")
        .then(|| read("Cargo.lock"))
        .flatten();
    paths.retain(|p| !p.ends_with("/Cargo.lock") && p != "Cargo.lock");
    let total = paths.len();
    report(super::IndexProgress {
        stage: super::IndexStage::Indexing,
        indexed: 0,
        total: Some(total),
    });
    let mut files = Vec::new();
    let mut stats = CacheStats::default();
    let mut last_report = Instant::now();
    let inputs = paths.into_iter().map(|path| {
        let source = read(&path);
        (path, source)
    });
    let timing = crate::timing::Stage::worker("index-files");
    let results = crate::parallel::map(
        inputs,
        cancel,
        |parser, (path, source)| index_one(path, source, hash, cache, shared, parser),
        |processed| {
            if processed.is_multiple_of(PROGRESS_FILE_STRIDE)
                || processed == total
                || last_report.elapsed().as_millis() >= 50
            {
                last_report = Instant::now();
                report(super::IndexProgress {
                    stage: super::IndexStage::Indexing,
                    indexed: processed,
                    total: Some(total),
                });
            }
        },
    )?;
    for FileResult {
        file,
        manifest,
        stats: delta,
    } in results
    {
        stats.hits += delta.hits;
        stats.misses += delta.misses;
        stats.read_errors += delta.read_errors;
        stats.write_errors += delta.write_errors;
        stats.bytes_written += delta.bytes_written;
        if let Some((package, source)) = manifest {
            manifests.insert(package, source);
        } else if file.is_none() {
            files_skipped += 1;
        }
        if let Some(file) = file {
            shared.insert(file.path.clone(), Arc::clone(&file));
            files.push(file);
        }
    }
    drop(timing);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    report(super::IndexProgress {
        stage: super::IndexStage::BuildingTree,
        indexed: total,
        total: Some(total),
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let tree = load_tree(cache, &files, &mut stats, cancel);
    stats.report_errors();
    if std::env::var("REVIEWABLE_CACHE_DIAGNOSTICS").as_deref() == Ok("1") {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr().lock(),
            "cache hits={} misses={} read_errors={} write_errors={} bytes_written={}",
            stats.hits,
            stats.misses,
            stats.read_errors,
            stats.write_errors,
            stats.bytes_written
        );
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(SnapshotIndex {
        lockfile,
        manifests,
        files,
        tree,
        files_skipped,
        truncated: false,
    })
}

#[derive(Default)]
struct CacheStats {
    hits: usize,
    misses: usize,
    read_errors: usize,
    write_errors: usize,
    bytes_written: usize,
}

impl CacheStats {
    fn report_errors(&self) {
        use crate::diagnostics::{Level, event};
        if self.read_errors > 0 {
            event(Level::Warn, "cache", "read_failed");
        }
        if self.write_errors > 0 {
            event(Level::Warn, "cache", "write_failed");
        }
    }

    fn read<T, E>(&mut self, result: Result<Option<T>, E>) -> Option<T> {
        match result {
            Ok(Some(value)) => {
                self.misses += 1;
                Some(value)
            }
            Ok(None) => {
                self.misses += 1;
                None
            }
            Err(_) => {
                self.read_errors += 1;
                None
            }
        }
    }
    fn write<E>(&mut self, result: &Result<usize, E>) {
        if let Ok(len) = result {
            self.bytes_written += len;
        } else {
            self.write_errors += 1;
        }
    }
}

fn load_model(
    cache: Option<&Cache>,
    parser: &mut Option<(String, Parser)>,
    lang: &dyn Language,
    blob_id: &str,
    source: &str,
    stats: &mut CacheStats,
    blob: Option<(&crate::highlight::Blob, &AtomicBool)>,
) -> Option<PackedFile> {
    let grammar = lang.id();
    if let Some(cache) = cache
        && let Some(bytes) = stats.read(cache.load_blob(grammar, blob_id))
        && let Some(model) = from_archived_bytes(&bytes)
    {
        stats.misses -= 1;
        stats.hits += 1;
        return Some(model);
    }
    let shared = cache.and_then(|_| crate::highlight::Blob::existing(blob_id, grammar));
    let tree = match blob {
        Some((source, cancel)) => source.parse_tree(lang, cancel),
        None => shared.as_deref().and_then(|b| b.tree(lang)),
    };
    if blob.is_some_and(|(_, cancel)| cancel.load(Ordering::Relaxed)) {
        return None;
    }
    let model = if let Some(tree) = tree {
        publish(reviewable_model::extract::extract_tree(tree, lang, source).file)
    } else {
        process(parser, lang, source)?
    };
    if let Some(cache) = cache {
        stats.write(
            &cache
                .store_blob(grammar, blob_id, &model)
                .map(|bytes| bytes.len()),
        );
    }
    Some(model)
}

fn process(
    slot: &mut Option<(String, Parser)>,
    lang: &dyn Language,
    source: &str,
) -> Option<PackedFile> {
    if slot
        .as_ref()
        .is_none_or(|(current, _)| current != lang.id())
    {
        let mut parser = Parser::new();
        parser.set_language(&lang.grammar()).ok()?;
        *slot = Some((lang.id().to_owned(), parser));
    }
    let parser = &mut slot.as_mut()?.1;
    let extracted = extract_with(parser, lang, source)?;
    Some(publish(extracted.file))
}

fn load_tree(
    cache: Option<&Cache>,
    files: &[Arc<IndexedSource>],
    stats: &mut CacheStats,
    cancel: &AtomicBool,
) -> TreeModel {
    let pairs: Vec<(String, String)> = files
        .iter()
        .map(|file| (file.path.clone(), file.blob_id.clone()))
        .collect();
    let key = content_key(&pairs);
    if let Some(cache) = cache
        && let Some(bytes) = stats.read(cache.load_tree(&key))
        && let Some(model) = tree_from_archived_bytes(&bytes)
        && model.paths.iter().eq(files.iter().map(|file| &file.path))
        && model
            .blob_ids
            .iter()
            .eq(files.iter().map(|file| &file.blob_id))
        && model
            .grammars
            .iter()
            .eq(files.iter().map(|file| &file.grammar))
    {
        stats.misses -= 1;
        stats.hits += 1;
        return model;
    }
    let inputs: Vec<TreeInput<'_>> = files
        .iter()
        .map(|file| TreeInput {
            path: &file.path,
            blob_id: &file.blob_id,
            grammar: &file.grammar,
            file: &file.model,
        })
        .collect();
    let model = build_tree(&inputs);
    if !cancel.load(Ordering::Relaxed)
        && let Some(cache) = cache
    {
        stats.write(&cache.store_tree(&key, &model).map(|bytes| bytes.len()));
    }
    model
}

fn repo_hash(root: &Path) -> ObjectHash {
    crate::git::object_hash(root).unwrap_or(ObjectHash::Sha1)
}

fn indexable(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "Cargo.toml" || name == "Cargo.lock")
        || for_path(path).is_some()
}

fn collect(
    dir: &Path,
    files: &mut Vec<PathBuf>,
    truncated: &mut bool,
    cancel: &AtomicBool,
) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    if files.len() >= MAX_FILES {
        *truncated = true;
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if files.len() >= MAX_FILES {
            *truncated = true;
            return true;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if meta.is_dir() {
            if !skip_dir(&name) && !collect(&path, files, truncated, cancel) {
                return false;
            }
        } else if meta.is_file() && indexable(&path) {
            files.push(path);
        }
    }
    true
}

/// Text of an indexable source file. `None` when it is unreadable, binary,
/// or over [`MAX_FILE_BYTES`]. Invalid UTF-8 is replaced, not skipped.
fn read_source(root: &Path, path: &str) -> Option<String> {
    use std::io::Read;
    let file = crate::worktree::open_regular(root, path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_FILE_BYTES) || bytes.contains(&0) {
        return None;
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}
