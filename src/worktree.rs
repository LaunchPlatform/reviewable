//! The working tree on disk: the Files tab listing and read-only file loads.
//!
//! Nothing here runs Git. The walk skips `.git`, common build directories,
//! and symlinks, and it stops at a node budget so a huge tree stays usable.

use std::fs;
use std::io::Read;
use std::path::Component;
use std::path::Path;
use std::sync::Arc;

use thiserror::Error;

const FILE_BYTE_CAP: u64 = 1_000_000;
const TREE_BUDGET: usize = 8_000;

#[derive(Debug, Error)]
pub(crate) enum WorktreeError {
    #[error("Path is outside the repository.")]
    OutsideRepo,
    #[error("This file changed since indexing. Refresh the repository before jumping.")]
    Changed,
    #[error("Could not read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TreeNode {
    pub(crate) name: String,
    pub(crate) rel: String,
    pub(crate) is_dir: bool,
    pub(crate) children: Vec<Self>,
}

#[derive(Clone, Debug)]
pub(crate) struct LoadedFile {
    pub(crate) blob: LoadedBlob,
    // Display lines omit line endings. Keep the original Markdown for copying.
    pub(crate) markdown: Option<Arc<str>>,
    pub(crate) lines: Arc<[String]>,
    pub(crate) truncated: bool,
}

/// Compute both Git IDs on the file worker so an ordinary read never needs
/// a repository probe. Hash the exact bytes, including the final newline,
/// for comparison with whichever object format the index uses.
#[derive(Clone, Debug)]
pub(crate) enum LoadedBlob {
    Source { sha1: String, sha256: String },
    Unindexed,
    DisplayOnly(String),
    NonText(String),
}

impl LoadedBlob {
    fn from_bytes(bytes: &[u8]) -> Self {
        use reviewable_model::ObjectHash;
        use reviewable_model::blob_id;

        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > reviewable_model::MAX_FILE_BYTES
            || bytes.contains(&0)
            || std::str::from_utf8(bytes).is_err()
        {
            return Self::Unindexed;
        }
        Self::Source {
            sha1: blob_id(bytes, ObjectHash::Sha1),
            sha256: blob_id(bytes, ObjectHash::Sha256),
        }
    }

    pub(crate) fn matches(&self, expected: &str) -> bool {
        matches!(self, Self::Source { sha1, sha256 } if expected == sha1 || expected == sha256)
    }
}

#[derive(Debug)]
pub(crate) enum ReadFileOutcome {
    Ready(LoadedFile),
    Cancelled,
}

/// Reads up to [`FILE_BYTE_CAP`] bytes of `rel`, checking `cancel` between I/O steps.
///
/// `rel` must stay inside `root` after symlinks resolve.
pub(crate) fn read_worktree_file_cancellable(
    root: &Path,
    rel: &str,
    expected_blob: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<ReadFileOutcome, WorktreeError> {
    let is_cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
    if is_cancelled() {
        return Ok(ReadFileOutcome::Cancelled);
    }
    if !safe_rel(rel) {
        return Err(WorktreeError::OutsideRepo);
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if is_cancelled() {
        return Ok(ReadFileOutcome::Cancelled);
    }
    let path = root.join(rel);
    let canon = path.canonicalize().map_err(read_error(&path))?;
    if !canon.starts_with(&root) {
        return Err(WorktreeError::OutsideRepo);
    }
    if is_cancelled() {
        return Ok(ReadFileOutcome::Cancelled);
    }
    let meta = fs::metadata(&canon).map_err(read_error(&canon))?;
    let truncated = meta.len() > FILE_BYTE_CAP;
    let mut reader = fs::File::open(&canon)
        .map_err(read_error(&canon))?
        .take(FILE_BYTE_CAP);
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8 * 1024];
    loop {
        if is_cancelled() {
            return Ok(ReadFileOutcome::Cancelled);
        }
        let read = reader.read(&mut chunk).map_err(read_error(&canon))?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    if is_cancelled() {
        return Ok(ReadFileOutcome::Cancelled);
    }
    let blob = if !truncated
        && (expected_blob.is_some() || reviewable_model::for_path(Path::new(rel)).is_some())
    {
        LoadedBlob::from_bytes(&bytes)
    } else {
        LoadedBlob::Unindexed
    };
    let text = String::from_utf8_lossy(&bytes);
    // Preserve exact identity for local annotations even without a grammar.
    // A display-only blob never qualifies as an indexed symbol source.
    let blob = if matches!(blob, LoadedBlob::Unindexed) && !truncated {
        let id = reviewable_model::blob_id(&bytes, reviewable_model::ObjectHash::Sha256);
        if matches!(text, std::borrow::Cow::Owned(_)) || bytes.contains(&0) {
            LoadedBlob::NonText(id)
        } else {
            LoadedBlob::DisplayOnly(id)
        }
    } else {
        blob
    };
    if expected_blob.is_some_and(|expected| !blob.matches(expected)) {
        return Err(WorktreeError::Changed);
    }
    Ok(ReadFileOutcome::Ready(LoadedFile {
        blob,
        markdown: (!truncated && crate::shell::markdown::supported(rel))
            .then(|| Arc::from(text.as_ref())),
        lines: Arc::from(split_lines(&text)),
        truncated,
    }))
}

fn read_error(path: &Path) -> impl FnOnce(std::io::Error) -> WorktreeError + '_ {
    move |source| WorktreeError::Read {
        path: crate::paths::strip_verbatim_prefix(path)
            .display()
            .to_string(),
        source,
    }
}

/// The Files tab tree rooted at `root`, and whether the node budget cut it short.
pub(crate) fn working_tree(root: &Path) -> (TreeNode, bool) {
    let mut budget = TREE_BUDGET;
    let mut truncated = false;
    let children = read_dir_nodes(root, root, &mut budget, &mut truncated);
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    (
        TreeNode {
            name,
            rel: String::new(),
            is_dir: true,
            children,
        },
        truncated,
    )
}

fn read_dir_nodes(
    root: &Path,
    dir: &Path,
    budget: &mut usize,
    truncated: &mut bool,
) -> Vec<TreeNode> {
    if *budget == 0 {
        *truncated = true;
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for entry in entries {
        if *budget == 0 {
            *truncated = true;
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = rel_slash(root, &entry.path()).unwrap_or_else(|| name.clone());
        if meta.is_dir() {
            if skip_dir(&name) {
                continue;
            }
            *budget = budget.saturating_sub(1);
            let children = read_dir_nodes(root, &entry.path(), budget, truncated);
            nodes.push(TreeNode {
                name,
                rel,
                is_dir: true,
                children,
            });
        } else if meta.is_file() {
            *budget = budget.saturating_sub(1);
            nodes.push(TreeNode {
                name,
                rel,
                is_dir: false,
                children: Vec::new(),
            });
        }
    }
    nodes.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    nodes
}

/// Directories neither the Files tab nor the indexer walk into.
pub(crate) fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | "dist"
            | "build"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".next"
    )
}

/// A relative path with no root, prefix, or `..` component.
pub(crate) fn safe_rel(rel: &str) -> bool {
    let path = Path::new(rel);
    !path.is_absolute()
        && path.components().all(|component| {
            !matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
}

/// `path` relative to `root`, joined with `/` on every platform.
pub(crate) fn rel_slash(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(
        rel.components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn split_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_owned())
        .collect();
    if text.ends_with('\n') && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use crate::test_support::TempDir;

    use super::ReadFileOutcome;
    use super::TreeNode;
    use super::read_worktree_file_cancellable;
    use super::rel_slash;
    use super::safe_rel;
    use super::skip_dir;
    use super::split_lines;
    use super::working_tree;

    fn read_worktree_file(
        root: &std::path::Path,
        rel: &str,
    ) -> Result<ReadFileOutcome, super::WorktreeError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        read_worktree_file_cancellable(root, rel, None, &cancel)
    }

    fn flatten(node: &TreeNode) -> Vec<String> {
        let mut out = Vec::new();
        for child in &node.children {
            out.push(child.rel.clone());
            out.extend(flatten(child));
        }
        out
    }

    #[test]
    fn tree_skips_build_dirs_and_lists_directories_first() {
        let temp = TempDir::with_files(
            "tree",
            &[
                ("src/lib.rs", "fn kept() {}\n"),
                ("target/secret.rs", "fn hidden() {}\n"),
                ("node_modules/pkg/index.js", "exports.x = 1;\n"),
                ("README.md", "hi\n"),
            ],
        );
        let (tree, truncated) = working_tree(&temp);
        assert!(!truncated);
        let rels = flatten(&tree);
        assert!(rels.iter().any(|rel| rel == "src/lib.rs"));
        assert!(
            !rels
                .iter()
                .any(|rel| rel.contains("target") || rel.contains("node_modules"))
        );
        assert!(tree.children[0].is_dir);
        assert!(skip_dir("target"));
        assert!(!skip_dir("src"));
    }

    #[test]
    fn rejects_paths_that_leave_the_root() {
        let temp = TempDir::with_files("outside", &[("a.txt", "one\n")]);
        assert!(!safe_rel("../a.txt"));
        assert!(!safe_rel("/etc/passwd"));
        assert!(safe_rel("src/a.txt"));
        let error = read_worktree_file(&temp, "../a.txt").unwrap_err();
        assert!(error.to_string().contains("outside"));
        let missing = read_worktree_file(&temp, "missing.txt").unwrap_err();
        assert!(missing.to_string().starts_with("Could not read"));
    }

    #[test]
    fn markdown_source_keeps_line_endings_for_preview_copy() {
        let source = "~~~rust\r\nfn main() {}\r\n~~~\n";
        let temp = TempDir::with_files("markdown", &[("a.MD", source)]);
        let ReadFileOutcome::Ready(loaded) = read_worktree_file(&temp, "a.MD").unwrap() else {
            panic!("uncancelled read must return Ready");
        };
        assert_eq!(loaded.markdown.as_deref(), Some(source));
        assert_eq!(loaded.lines.as_ref(), ["~~~rust", "fn main() {}", "~~~"]);
    }

    #[test]
    fn reads_lines_without_carriage_returns() {
        let temp = TempDir::with_files("read", &[("a.txt", "one\r\ntwo\n")]);
        let ReadFileOutcome::Ready(loaded) = read_worktree_file(&temp, "a.txt").unwrap() else {
            panic!("uncancelled read must return Ready");
        };
        assert_eq!(loaded.lines.as_ref(), ["one", "two"]);
        assert!(!loaded.truncated);
        assert_eq!(split_lines(""), [""]);
        assert_eq!(split_lines("a\n\n"), ["a", ""]);
    }

    #[test]
    fn rel_slash_joins_components_with_forward_slashes() {
        let temp = TempDir::new("rel");
        let nested = temp.join("a").join("b.rs");
        assert_eq!(rel_slash(&temp, &nested).as_deref(), Some("a/b.rs"));
        assert_eq!(rel_slash(&temp, &temp), None);
    }

    #[test]
    fn reference_read_rejects_a_changed_file_even_when_the_target_line_is_identical() {
        let temp = TempDir::with_files("read-guard", &[("a.txt", "é\r\nnew\r\n")]);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for hash in [
            reviewable_model::ObjectHash::Sha1,
            reviewable_model::ObjectHash::Sha256,
        ] {
            let old = reviewable_model::blob_id("é\r\nold\r\n".as_bytes(), hash);
            let new = reviewable_model::blob_id("é\r\nnew\r\n".as_bytes(), hash);
            assert!(matches!(
                read_worktree_file_cancellable(&temp, "a.txt", Some(&old), &cancel),
                Err(super::WorktreeError::Changed)
            ));
            assert!(matches!(
                read_worktree_file_cancellable(&temp, "a.txt", Some(&new), &cancel),
                Ok(ReadFileOutcome::Ready(_))
            ));
        }
    }

    #[test]
    fn cancellable_read_stops_immediately_when_cancelled() {
        let temp = TempDir::with_files("read-cancel", &[("a.txt", "one\ntwo\n")]);
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let outcome = super::read_worktree_file_cancellable(&temp, "a.txt", None, &cancel).unwrap();
        assert!(
            matches!(outcome, super::ReadFileOutcome::Cancelled),
            "pre-cancelled read must return Cancelled"
        );
    }
}
