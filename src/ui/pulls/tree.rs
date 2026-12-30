//! Immutable review sources. Tree entries select exact objects, never checkout paths.
use crate::{ui::file_icons::EntryKind, worktree::TreeNode};

use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(in crate::ui) type Sources = BTreeMap<String, String>;
pub(in crate::ui) struct Tree {
    pub root: TreeNode,
    pub paths: std::sync::Arc<[String]>,
    pub sources: Sources,
}
const LIMIT: u64 = 64 * 1024 * 1024;
const INVALID: &str = "Could not read the reviewed tree from local Git.";
const LARGE: &str = "This revision exceeds the review limit of 20,000 files or 64 MiB of source.";
fn valid(id: &str) -> bool {
    id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn node(path: &str, kind: EntryKind) -> TreeNode {
    TreeNode {
        name: path.rsplit('/').next().unwrap_or_default().into(),
        rel: path.into(),
        is_dir: matches!(kind, EntryKind::Directory),
        children: Vec::new(),
    }
}

fn insert(root: &mut TreeNode, path: &str) {
    let mut parent = root;
    for (i, _) in path.match_indices('/') {
        let dir = &path[..i];
        if parent.children.last().is_none_or(|c| c.rel != dir) {
            parent.children.push(node(dir, EntryKind::Directory));
        }
        parent = parent.children.last_mut().expect("directory inserted");
    }
    parent.children.push(node(path, EntryKind::File));
}

pub(in crate::ui) fn load(
    oid: &str,
    dir: &Path,
    cancel: &AtomicBool,
) -> Result<Tree, &'static str> {
    if !valid(oid) {
        return Err(INVALID);
    }
    let files = crate::git::revision_sources(
        dir,
        oid,
        |path| path.matches('/').count() <= 100,
        20_000,
        cancel,
    )
    .map_err(|_| INVALID)?;
    if files.truncated {
        return Err(LARGE);
    }
    let mut root = node("", EntryKind::Directory);
    let mut sources = Sources::new();
    let mut total = 0;
    for path in files.paths() {
        if cancel.load(Ordering::Relaxed) {
            return Err(INVALID);
        }
        if let Some(text) = files.read_bounded(path, crate::git::document::LIMIT) {
            total += u64::try_from(text.len()).map_err(|_| LARGE)?;
            if total > LIMIT {
                return Err(LARGE);
            }
            insert(&mut root, path);
            sources.insert(path.to_owned(), text);
        }
    }
    Ok(Tree {
        root,
        paths: sources.keys().cloned().collect(),
        sources,
    })
}
