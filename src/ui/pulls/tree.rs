//! Immutable review sources. Tree entries select exact objects, never checkout paths.
use crate::{
    github::{Operation, Repositories},
    ui::file_icons::EntryKind,
    worktree::TreeNode,
};
use serde_json::Value;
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
const INVALID: &str = "Could not read the reviewed tree from GitHub.";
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

fn objects(data: &Value) -> Result<BTreeMap<String, String>, &'static str> {
    if data["truncated"] != false {
        return Err(LARGE);
    }
    let mut files = BTreeMap::new();
    let mut bytes = 0;
    for item in data["tree"].as_array().ok_or(INVALID)? {
        if !matches!(item["mode"].as_str(), Some("100644" | "100755")) {
            continue;
        }
        let path = item["path"].as_str().ok_or(INVALID)?;
        let id = item["sha"].as_str().filter(|s| valid(s)).ok_or(INVALID)?;
        let size = item["size"].as_u64().ok_or(INVALID)?;
        if size > 1_000_000
            || !crate::worktree::safe_rel(path)
            || path.matches('/').count() > 100
            || path
                .rsplit_once('/')
                .is_some_and(|(d, _)| d.split('/').any(crate::worktree::skip_dir))
        {
            continue;
        }
        bytes += size;
        if files.len() >= 20_000 || bytes > LIMIT {
            return Err(LARGE);
        }
        files.insert(path.to_owned(), id.to_owned());
    }
    Ok(files)
}

fn local(repo: &gix::Repository, id: &str) -> Option<Vec<u8>> {
    let blob = repo
        .find_object(gix::ObjectId::from_hex(id.as_bytes()).ok()?)
        .ok()?
        .try_into_blob()
        .ok()?;
    (reviewable_model::blob_id(&blob.data, reviewable_model::ObjectHash::Sha1) == id)
        .then(|| blob.data.clone())
}

pub(super) fn load(
    api: &Repositories,
    repo: &str,
    oid: &str,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Tree, &'static str> {
    if !valid(oid) {
        return Err(INVALID);
    }
    let tree = api
        .request(repo, Operation::Tree(oid), cancel)
        .map_err(|_| INVALID)?;
    let files = objects(&tree.data)?;
    let local_repo = gix::open(root).ok();
    let mut sources = Sources::new();
    let mut missing = Vec::new();
    let mut root = node("", EntryKind::Directory);
    for (path, id) in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(INVALID);
        }
        insert(&mut root, &path);
        if let Some(bytes) = local_repo.as_ref().and_then(|r| local(r, &id)) {
            if !bytes.contains(&0)
                && let Ok(text) = String::from_utf8(bytes)
            {
                sources.insert(path, text);
            }
        } else {
            missing.push((path, id));
        }
    }
    // Only validated object IDs enter the query. No filenames or user text.
    for group in missing.chunks(16) {
        let fields = group
            .iter()
            .enumerate()
            .map(|(i, (_, id))| {
                format!("b{i}:object(oid:\"{id}\"){{... on Blob{{text isBinary isTruncated}}}}")
            })
            .collect::<Vec<_>>()
            .join(" ");
        let query = format!(
            "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{fields}}}}}"
        );
        let result = api
            .request(repo, Operation::Graph(&query, None), cancel)
            .map_err(|_| INVALID)?;
        for (i, (path, _)) in group.iter().enumerate() {
            let blob = &result.data["data"]["repository"][format!("b{i}")];
            if blob["isBinary"] == true {
                continue;
            }
            if blob["isTruncated"] != false {
                return Err(INVALID);
            }
            let text = blob["text"].as_str().ok_or(INVALID)?;
            sources.insert(path.clone(), text.into());
        }
    }
    Ok(Tree {
        root,
        paths: sources.keys().cloned().collect(),
        sources,
    })
}
