//! Walk a working tree into published file models.
//!
//! The cache key is the blob id and the grammar. A hit loads the archive with
//! `rkyv::access` and copies the stored tables. It does not parse the blob again.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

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

#[derive(Debug)]
pub(super) struct IndexedSource {
    pub(super) path: String,
    pub(super) blob_id: String,
    pub(super) grammar: String,
    pub(super) model: PackedFile,
    pub(super) source: String,
}

pub(super) struct WorktreeIndex {
    pub(super) files: Vec<IndexedSource>,
    pub(super) tree: TreeModel,
    pub(super) files_skipped: usize,
    pub(super) truncated: bool,
}

pub(super) fn index_worktree(root: &Path, cache: Option<&Cache>) -> WorktreeIndex {
    let hash = repo_hash(root);
    let mut paths = Vec::new();
    let mut truncated = false;
    let mut files_skipped = 0usize;
    collect(root, &mut paths, &mut truncated);
    paths.sort();
    let mut files = Vec::new();
    let mut parser: Option<(String, Parser)> = None;
    for path in paths {
        let Some(lang) = for_path(&path) else {
            continue;
        };
        let Some(source) = read_source(&path) else {
            files_skipped += 1;
            continue;
        };
        let id = blob_id(source.as_bytes(), hash);
        let grammar = lang.id();
        let Some(model) = load_model(cache, &mut parser, lang, grammar, &id, &source) else {
            files_skipped += 1;
            continue;
        };
        files.push(IndexedSource {
            path: rel_slash(root, &path).unwrap_or_else(|| path.display().to_string()),
            blob_id: id,
            grammar: grammar.to_owned(),
            model,
            source,
        });
    }
    let tree = load_tree(cache, &files);
    WorktreeIndex {
        files,
        tree,
        files_skipped,
        truncated,
    }
}

fn load_model(
    cache: Option<&Cache>,
    parser: &mut Option<(String, Parser)>,
    lang: &dyn Language,
    grammar: &str,
    blob_id: &str,
    source: &str,
) -> Option<PackedFile> {
    if let Some(cache) = cache
        && let Ok(Some(bytes)) = cache.load_blob(grammar, blob_id)
        && let Some(model) = from_archived_bytes(&bytes)
    {
        return Some(model);
    }
    let model = process(parser, lang, source)?;
    if let Some(cache) = cache {
        let _ = cache.store_blob(grammar, blob_id, &model);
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

fn load_tree(cache: Option<&Cache>, files: &[IndexedSource]) -> TreeModel {
    let pairs: Vec<(String, String)> = files
        .iter()
        .map(|file| (file.path.clone(), file.blob_id.clone()))
        .collect();
    let key = content_key(&pairs);
    if let Some(cache) = cache
        && let Ok(Some(bytes)) = cache.load_tree(&key)
        && let Some(model) = tree_from_archived_bytes(&bytes)
    {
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
    if let Some(cache) = cache {
        let _ = cache.store_tree(&key, &model);
    }
    model
}

fn repo_hash(root: &Path) -> ObjectHash {
    crate::git::object_hash(root).unwrap_or(ObjectHash::Sha1)
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>, truncated: &mut bool) {
    if files.len() >= MAX_FILES {
        *truncated = true;
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        if files.len() >= MAX_FILES {
            *truncated = true;
            return;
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
            if !skip_dir(&name) {
                collect(&path, files, truncated);
            }
        } else if meta.is_file() && for_path(&path).is_some() {
            files.push(path);
        }
    }
}

/// Text of an indexable source file. `None` when it is unreadable, binary,
/// or over [`MAX_FILE_BYTES`]. Invalid UTF-8 is replaced, not skipped.
fn read_source(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_FILE_BYTES) || bytes.contains(&0) {
        return None;
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}
