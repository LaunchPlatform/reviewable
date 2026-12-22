//! Both review surfaces consume the same immutable, full-context documents.
//! Never alias missing objects with additions or deletions.
use super::{ChangedFile, DiffPaths, GitError};
use crate::diff::{ParsedDiff, RevisionText, parse_unified_cancellable};
use crate::highlight::Blob;
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) const LIMIT: u64 = 1_000_000;

type Key = (Option<String>, Option<String>);
static DIFFS: Mutex<VecDeque<(Key, Arc<str>)>> = Mutex::new(VecDeque::new());

fn diff_text(
    sources: &RevisionText,
    retention: crate::git::review::Retention,
) -> Result<Arc<str>, GitError> {
    let old = sources.old.as_ref();
    let new = sources.new.as_ref();
    let key = (old.map(|b| b.id.clone()), new.map(|b| b.id.clone()));
    if retention == crate::git::review::Retention::Persistent
        && let Some((_, text)) = DIFFS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(k, _)| k == &key)
    {
        let _hit = crate::timing::Stage::worker("diff-memory-hit");
        return Ok(Arc::clone(text));
    }
    let text: Arc<str> =
        super::full_file_diff(old.map(|b| b.text.as_str()), new.map(|b| b.text.as_str()))?.into();
    if retention == crate::git::review::Retention::Persistent {
        let mut cache = DIFFS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.push_front((key, Arc::clone(&text)));
        cache.truncate(8);
    }
    Ok(text)
}

pub(crate) fn read_blob(
    root: &Path,
    oid: &str,
    path: &str,
    retention: crate::git::review::Retention,
) -> Option<Arc<Blob>> {
    if super::is_empty_tree(oid) {
        return None;
    }
    let _timer = crate::timing::Stage::worker("git-read");
    let text = super::show_blob(root, oid, path)?;
    let hash = if oid.len() == 64 {
        reviewable_model::ObjectHash::Sha256
    } else {
        reviewable_model::ObjectHash::Sha1
    };
    Some(Blob::with_hash(path, text, retention, hash))
}

pub(crate) fn load(
    root: &Path,
    before: &str,
    after: &str,
    paths: DiffPaths<'_>,
    file: Option<&ChangedFile>,
    retention: crate::git::review::Retention,
    cancel: &AtomicBool,
) -> Result<Option<ParsedDiff>, GitError> {
    let added = file.is_some_and(|f| f.status == "A") || super::is_empty_tree(before);
    let deleted = file.is_some_and(|f| f.status == "D");
    let old = if added {
        None
    } else {
        read_blob(root, before, paths.before, retention)
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    let new = if deleted {
        None
    } else {
        read_blob(root, after, paths.current, retention)
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    if (!added && old.is_none()) || (!deleted && new.is_none()) {
        return Ok(None);
    }
    let old = if old == new { new.clone() } else { old };
    let sources = RevisionText { old, new };
    let timer = crate::timing::Stage::worker("diff");
    let text = diff_text(&sources, retention)?;
    drop(timer);
    let _parse = crate::timing::Stage::worker("diff-parse");
    let mut parsed = parse_unified_cancellable(&text, cancel);
    parsed.sources = Some(sources);
    Ok(Some(parsed))
}

#[test]
fn identical_session_sides_share_only_inside_a_document() {
    use crate::test_support::{TempDir, git};
    let root = TempDir::with_files("identical", &[("a.rs", "fn same() {}\n")]);
    git(&root, &["init"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "same"]);
    let id = crate::git::commit_id(&root, "HEAD").unwrap();
    let open = || {
        load(
            &root,
            &id,
            &id,
            DiffPaths {
                before: "a.rs",
                current: "a.rs",
            },
            None,
            crate::git::review::Retention::Session,
            &AtomicBool::default(),
        )
        .unwrap()
        .unwrap()
        .sources
        .unwrap()
    };
    let first = open();
    let head = first.new.unwrap();
    assert!(Arc::ptr_eq(&head, &first.old.unwrap()));
    assert!(!Arc::ptr_eq(&head, &open().new.unwrap()));
}
