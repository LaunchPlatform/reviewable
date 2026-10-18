//! Local Git state via the system `git` binary.

use std::fs;
use std::io::Read;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use thiserror::Error;

const DIFF_BYTE_CAP: usize = 1_000_000;
const FILE_BYTE_CAP: u64 = 1_000_000;
const TREE_BUDGET: usize = 8_000;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("could not run git ({0}). Install Git and make sure it is on PATH.")]
    Spawn(String),
    #[error("git {args} failed ({code}): {stderr}")]
    Failed {
        args: String,
        code: String,
        stderr: String,
    },
    #[error("{0}")]
    Message(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: String,
    pub path: String,
    pub old_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub name: String,
    pub rel: String,
    pub is_dir: bool,
    pub children: Vec<TreeNode>,
}

#[derive(Clone, Debug)]
pub struct Repo {
    pub root: PathBuf,
    pub branches: Vec<String>,
    pub default_branch: String,
    pub review_branch: String,
    pub tree: TreeNode,
    pub tree_truncated: bool,
}

#[derive(Clone, Debug)]
pub struct Compare {
    pub files: Vec<ChangedFile>,
    pub three_dot: bool,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct LoadedFile {
    pub lines: Vec<String>,
    pub truncated: bool,
}

pub fn open_repo(path: &Path) -> Result<Repo, GitError> {
    let start = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if !start.exists() {
        return Err(GitError::Message(format!(
            "Path does not exist: {}",
            start.display()
        )));
    }
    let root = toplevel(start)?;
    let branches = list_branches(&root)?;
    if branches.is_empty() {
        return Err(GitError::Message(
            "This repository has no local branches yet.".to_owned(),
        ));
    }
    let default_branch = detect_default(&root, &branches);
    let review_branch = match current_branch(&root) {
        Some(name) if branches.iter().any(|branch| branch == &name) => name,
        _ => default_branch.clone(),
    };
    let (tree, tree_truncated) = working_tree(&root);
    Ok(Repo {
        root,
        branches,
        default_branch,
        review_branch,
        tree,
        tree_truncated,
    })
}

pub fn compare(root: &Path, base: &str, review: &str) -> Result<Compare, GitError> {
    check_rev_name(base)?;
    check_rev_name(review)?;
    if base == review {
        return Ok(Compare {
            files: Vec::new(),
            three_dot: true,
            note: format!("Review branch and base are both {base}, so there is no branch diff."),
        });
    }
    let three_dot = merge_base_exists(root, base, review);
    let spec = if three_dot {
        format!("{base}...{review}")
    } else {
        format!("{base}..{review}")
    };
    let bytes = run_git(
        root,
        &[
            "diff",
            "-z",
            "--name-status",
            "--find-renames",
            spec.as_str(),
        ],
    )?;
    let note = if three_dot {
        format!("Changes on {review} since the merge base with {base}.")
    } else {
        format!(
            "No merge base between {base} and {review}. Showing the tip-to-tip diff. Pick another base if this cut is wrong."
        )
    };
    Ok(Compare {
        files: parse_name_status_z(&bytes),
        three_dot,
        note,
    })
}

pub fn file_diff(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    three_dot: bool,
) -> Result<String, GitError> {
    check_rev_name(base)?;
    check_rev_name(review)?;
    if !safe_rel(path) {
        return Err(GitError::Message(
            "Refusing to diff a path outside the repository.".to_owned(),
        ));
    }
    let spec = if three_dot {
        format!("{base}...{review}")
    } else {
        format!("{base}..{review}")
    };
    let bytes = run_git(
        root,
        &[
            "diff",
            "--no-color",
            "--unified=3",
            spec.as_str(),
            "--",
            path,
        ],
    )?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if text.len() > DIFF_BYTE_CAP {
        let mut end = DIFF_BYTE_CAP;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        if let Some(newline) = text[..end].rfind('\n') {
            end = newline;
        }
        text.truncate(end);
        text.push_str("\n\n[diff truncated]\n");
    }
    Ok(text)
}

/// Blob text for highlighting. `None` when the path is missing, binary, or
/// larger than the index cap, so the view stays plain text.
pub fn show_blob(root: &Path, rev: &str, path: &str) -> Option<String> {
    if check_rev_name(rev).is_err() || !safe_rel(path) {
        return None;
    }
    let spec = format!("{rev}:{path}");
    let bytes = run_git(root, &["show", "--no-color", "--format=", spec.as_str()]).ok()?;
    if bytes.len() as u64 > crate::symbols::MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    let mut text = String::from_utf8(bytes).ok()?;
    if text.contains('\r') {
        text.retain(|ch| ch != '\r');
    }
    Some(text)
}

pub fn merge_base_commit(root: &Path, base: &str, review: &str) -> Option<String> {
    if check_rev_name(base).is_err() || check_rev_name(review).is_err() {
        return None;
    }
    let bytes = run_git(root, &["merge-base", base, review]).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let text = text.trim();
    if text.len() >= 7 && text.chars().all(|ch| ch.is_ascii_hexdigit()) {
        Some(text.to_owned())
    } else {
        None
    }
}

pub fn read_worktree_file(root: &Path, rel: &str) -> Result<LoadedFile, GitError> {
    if !safe_rel(rel) {
        return Err(GitError::Message(
            "Path is outside the repository.".to_owned(),
        ));
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let path = root.join(rel);
    let canon = path
        .canonicalize()
        .map_err(|err| GitError::Message(format!("Could not read {}: {err}", path.display())))?;
    if !canon.starts_with(&root) {
        return Err(GitError::Message(
            "Path is outside the repository.".to_owned(),
        ));
    }
    let meta = fs::metadata(&canon)
        .map_err(|err| GitError::Message(format!("Could not read {}: {err}", canon.display())))?;
    let truncated = meta.len() > FILE_BYTE_CAP;
    let mut file = fs::File::open(&canon)
        .map_err(|err| GitError::Message(format!("Could not read {}: {err}", canon.display())))?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(FILE_BYTE_CAP)
        .read_to_end(&mut bytes)
        .map_err(|err| GitError::Message(format!("Could not read {}: {err}", canon.display())))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(LoadedFile {
        lines: split_lines(&text),
        truncated,
    })
}

pub fn skip_dir(name: &str) -> bool {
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

fn working_tree(root: &Path) -> (TreeNode, bool) {
    let mut budget = TREE_BUDGET;
    let mut truncated = false;
    let children = read_dir_nodes(root, root, &mut budget, &mut truncated);
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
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
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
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

fn list_branches(root: &Path) -> Result<Vec<String>, GitError> {
    let bytes = run_git(
        root,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )?;
    let mut branches: Vec<String> = String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    branches.sort();
    Ok(branches)
}

fn detect_default(root: &Path, branches: &[String]) -> String {
    if let Ok(bytes) = run_git(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) {
        let name = String::from_utf8_lossy(&bytes).trim().to_owned();
        let short = name.rsplit('/').next().unwrap_or(name.as_str());
        if branches.iter().any(|branch| branch == short) {
            return short.to_owned();
        }
    }
    for candidate in ["main", "master", "trunk"] {
        if branches.iter().any(|branch| branch == candidate) {
            return candidate.to_owned();
        }
    }
    branches
        .first()
        .cloned()
        .unwrap_or_else(|| "main".to_owned())
}

fn current_branch(root: &Path) -> Option<String> {
    let bytes = run_git(root, &["branch", "--show-current"]).ok()?;
    let name = String::from_utf8_lossy(&bytes).trim().to_owned();
    if name.is_empty() { None } else { Some(name) }
}

fn merge_base_exists(root: &Path, base: &str, review: &str) -> bool {
    run_git(root, &["merge-base", base, review]).is_ok()
}

fn toplevel(path: &Path) -> Result<PathBuf, GitError> {
    let bytes = match run_git(path, &["rev-parse", "--show-toplevel"]) {
        Ok(bytes) => bytes,
        Err(err) => {
            return Err(GitError::Message(format!(
                "{} is not a Git repository. {err}",
                path.display()
            )));
        }
    };
    let text = String::from_utf8_lossy(&bytes).trim().to_owned();
    if text.is_empty() {
        return Err(GitError::Message(format!(
            "{} is not a Git repository.",
            path.display()
        )));
    }
    let root = PathBuf::from(text);
    Ok(root.canonicalize().unwrap_or(root))
}

fn run_git(root: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|err| GitError::Spawn(err.to_string()))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let code = output
        .status
        .code()
        .map(|code| code.to_string())
        .unwrap_or_else(|| "signal".to_owned());
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(GitError::Failed {
        args: args.join(" "),
        code,
        stderr,
    })
}

fn parse_name_status_z(bytes: &[u8]) -> Vec<ChangedFile> {
    let parts: Vec<&[u8]> = bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect();
    let mut files = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        let status = String::from_utf8_lossy(parts[index]).into_owned();
        index += 1;
        let code = status.chars().next().unwrap_or('?');
        if code == 'R' || code == 'C' {
            if index + 1 >= parts.len() {
                break;
            }
            let old_path = String::from_utf8_lossy(parts[index]).into_owned();
            let path = String::from_utf8_lossy(parts[index + 1]).into_owned();
            index += 2;
            files.push(ChangedFile {
                status,
                path,
                old_path: Some(old_path),
            });
        } else if index < parts.len() {
            let path = String::from_utf8_lossy(parts[index]).into_owned();
            index += 1;
            files.push(ChangedFile {
                status,
                path,
                old_path: None,
            });
        }
    }
    files
}

fn check_rev_name(name: &str) -> Result<(), GitError> {
    if name.is_empty()
        || name.starts_with('-')
        || name.contains("..")
        || name.contains([' ', '\t', '\n'])
    {
        return Err(GitError::Message(format!(
            "Branch name {name:?} cannot be used as a diff revision."
        )));
    }
    Ok(())
}

pub fn safe_rel(rel: &str) -> bool {
    let path = Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    for component in path.components() {
        if matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return false;
        }
    }
    true
}

fn rel_slash(root: &Path, path: &Path) -> Option<String> {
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
    if (text.ends_with('\n') || text.ends_with("\r\n"))
        && lines.last().is_some_and(String::is_empty)
    {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::SystemTime;

    use super::compare;
    use super::open_repo;
    use super::parse_name_status_z;
    use super::read_worktree_file;
    use super::skip_dir;

    struct TempGit(PathBuf);

    impl Drop for TempGit {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_git() -> TempGit {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-git-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        TempGit(dir)
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &std::path::Path) {
        git(dir, &["init", "-b", "main"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
    }

    #[test]
    fn feature_branch_lists_the_changed_file() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/lib.rs"), "fn kept() {}\n").unwrap();
        git(&temp.0, &["add", "src/lib.rs"]);
        git(&temp.0, &["commit", "-m", "base"]);
        git(&temp.0, &["switch", "-c", "feature"]);
        fs::write(
            temp.0.join("src/lib.rs"),
            "fn kept() {}\nfn added() { kept(); }\n",
        )
        .unwrap();
        git(&temp.0, &["add", "src/lib.rs"]);
        git(&temp.0, &["commit", "-m", "add fn"]);

        let repo = open_repo(&temp.0).unwrap();
        assert_eq!(repo.default_branch, "main");
        assert_eq!(repo.review_branch, "feature");
        let compared = compare(&repo.root, "main", "feature").unwrap();
        assert!(compared.three_dot);
        assert!(compared.files.iter().any(|file| file.path == "src/lib.rs"));
        let diff = super::file_diff(&repo.root, "main", "feature", "src/lib.rs", true).unwrap();
        assert!(diff.contains("fn added()"));
        let blob = super::show_blob(&repo.root, "feature", "src/lib.rs").unwrap();
        assert!(blob.contains("fn added()"));
        assert!(super::merge_base_commit(&repo.root, "main", "feature").is_some());
        assert!(super::show_blob(&repo.root, "feature", "missing.rs").is_none());
    }

    #[test]
    fn unrelated_histories_fall_back_to_tip_diff() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::write(temp.0.join("a.txt"), "one\n").unwrap();
        git(&temp.0, &["add", "a.txt"]);
        git(&temp.0, &["commit", "-m", "main"]);
        git(&temp.0, &["checkout", "--orphan", "side"]);
        git(&temp.0, &["read-tree", "--empty"]);
        let _ = fs::remove_file(temp.0.join("a.txt"));
        fs::write(temp.0.join("b.txt"), "two\n").unwrap();
        git(&temp.0, &["add", "b.txt"]);
        git(&temp.0, &["commit", "-m", "side"]);

        let compared = compare(&temp.0, "main", "side").unwrap();
        assert!(!compared.three_dot);
        assert!(compared.files.iter().any(|file| file.path == "b.txt"));
    }

    #[test]
    fn rejects_paths_outside_the_worktree() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::write(temp.0.join("a.txt"), "one\n").unwrap();
        git(&temp.0, &["add", "a.txt"]);
        git(&temp.0, &["commit", "-m", "base"]);
        let error = read_worktree_file(&temp.0, "../a.txt").unwrap_err();
        assert!(error.to_string().contains("outside"));
        assert!(open_repo(&temp.0.join("missing")).is_err());
    }

    #[test]
    fn tree_skips_build_dirs_and_name_status_renames() {
        let temp = temp_git();
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::create_dir_all(temp.0.join("target")).unwrap();
        fs::create_dir_all(temp.0.join("node_modules/pkg")).unwrap();
        fs::write(temp.0.join("src/lib.rs"), "fn kept() {}\n").unwrap();
        fs::write(temp.0.join("target/secret.rs"), "fn hidden() {}\n").unwrap();
        fs::write(temp.0.join("node_modules/pkg/index.js"), "exports.x = 1;\n").unwrap();
        let (tree, _) = super::working_tree(&temp.0);
        let rels = flatten(&tree);
        assert!(rels.iter().any(|rel| rel == "src/lib.rs"));
        assert!(
            !rels
                .iter()
                .any(|rel| rel.contains("target") || rel.contains("node_modules"))
        );
        assert!(skip_dir("target"));

        let files = parse_name_status_z(b"M\0src/lib.rs\0R100\0old.rs\0new.rs\0");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(files[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[1].path, "new.rs");
    }

    fn flatten(node: &super::TreeNode) -> Vec<String> {
        let mut rels = Vec::new();
        if !node.rel.is_empty() && !node.is_dir {
            rels.push(node.rel.clone());
        }
        for child in &node.children {
            rels.extend(flatten(child));
        }
        rels
    }
}
