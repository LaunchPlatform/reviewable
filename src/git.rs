//! Local Git state. gitoxide (`gix`) is tried first. The system `git` binary
//! runs only for the call gitoxide could not finish.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::ops::Range;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use gix::bstr::ByteSlice;
use thiserror::Error;

const DIFF_BYTE_CAP: usize = 1_000_000;
const FILE_BYTE_CAP: u64 = 1_000_000;
const TREE_BUDGET: usize = 8_000;
/// Unchanged lines kept around a change. Large enough that the review shows
/// the whole file, with additions and deletions highlighted in place.
pub const FULL_FILE_CONTEXT: u32 = 2_000_000_000;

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
    pub stat: FileStat,
}

/// Added and removed lines for one changed file.
///
/// A rename or a binary file keeps a short marker. Those are not line counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStat {
    Lines { added: u32, removed: u32 },
    Binary,
    Renamed,
    Copied,
    Unknown,
}

/// What the changed-file list draws for a [`FileStat`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileListMark {
    Counts { added: String, removed: String },
    Marker(&'static str),
}

impl FileStat {
    /// `+N` and `−N` (U+2212) for a text diff. Markers stay words.
    pub fn list_mark(self) -> Option<FileListMark> {
        match self {
            Self::Lines { added, removed } => Some(FileListMark::Counts {
                added: format!("+{added}"),
                removed: format!("\u{2212}{removed}"),
            }),
            Self::Binary => Some(FileListMark::Marker("binary")),
            Self::Renamed => Some(FileListMark::Marker("renamed")),
            Self::Copied => Some(FileListMark::Marker("copied")),
            Self::Unknown => None,
        }
    }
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

/// Text produced for one Git call, plus whether the system binary had to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitText {
    pub text: String,
    pub used_binary: bool,
}

/// Try gitoxide, then the system `git` binary if that call returns an error.
fn prefer_gix<T>(
    gix_call: impl FnOnce() -> Result<T, GitError>,
    git_call: impl FnOnce() -> Result<T, GitError>,
) -> Result<GitTextSlot<T>, GitError> {
    match gix_call() {
        Ok(value) => Ok(GitTextSlot {
            value,
            used_binary: false,
        }),
        Err(_) => git_call().map(|value| GitTextSlot {
            value,
            used_binary: true,
        }),
    }
}

struct GitTextSlot<T> {
    value: T,
    used_binary: bool,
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
    let root = prefer_gix(|| gix_toplevel(start), || toplevel(start))?.value;
    let branches = prefer_gix(|| gix_branches(&root), || list_branches(&root))?.value;
    if branches.is_empty() {
        return Err(GitError::Message(
            "This repository has no local branches yet.".to_owned(),
        ));
    }
    let default_branch = prefer_gix(
        || gix_default_branch(&root, &branches),
        || Ok(detect_default(&root, &branches)),
    )?
    .value;
    let review_branch =
        match prefer_gix(|| gix_current_branch(&root), || Ok(current_branch(&root)))?.value {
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
    let listed = prefer_gix(
        || gix_name_status(root, base, review),
        || git_name_status(root, base, review),
    )?;
    let three_dot = listed.value.0;
    let files = listed.value.1;
    let note = if three_dot {
        format!("Changes on {review} since the merge base with {base}.")
    } else {
        format!(
            "No merge base between {base} and {review}. Showing the tip-to-tip diff. Pick another base if this cut is wrong."
        )
    };
    Ok(Compare {
        files,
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
) -> Result<GitText, GitError> {
    file_diff_with_context(root, base, review, path, three_dot, FULL_FILE_CONTEXT)
}

/// Unified diff of one file. `context` is how many unchanged lines stay around
/// each change. [`FULL_FILE_CONTEXT`] keeps the whole file.
pub fn file_diff_with_context(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    three_dot: bool,
    context: u32,
) -> Result<GitText, GitError> {
    check_rev_name(base)?;
    check_rev_name(review)?;
    if !safe_rel(path) {
        return Err(GitError::Message(
            "Refusing to diff a path outside the repository.".to_owned(),
        ));
    }
    let loaded = prefer_gix(
        || gix_file_diff(root, base, review, path, three_dot, context),
        || git_file_diff(root, base, review, path, three_dot, context),
    )?;
    Ok(GitText {
        text: loaded.value,
        used_binary: loaded.used_binary,
    })
}

/// Blob text for highlighting. `None` when the path is missing, binary, or
/// larger than the index cap, so the view stays plain text.
pub fn show_blob(root: &Path, rev: &str, path: &str) -> Option<String> {
    if check_rev_name(rev).is_err() || !safe_rel(path) {
        return None;
    }
    prefer_gix(
        || gix_blob_text(root, rev, path),
        || git_blob_text(root, rev, path),
    )
    .ok()?
    .value
}

pub fn merge_base_commit(root: &Path, base: &str, review: &str) -> Option<String> {
    if check_rev_name(base).is_err() || check_rev_name(review).is_err() {
        return None;
    }
    prefer_gix(
        || gix_merge_base(root, base, review),
        || git_merge_base(root, base, review),
    )
    .ok()?
    .value
}

/// One context hunk of identical lines, so both split panes show the file.
pub fn identical_unified(text: &str) -> String {
    let lines = diff_lines(text);
    if lines.is_empty() {
        return String::new();
    }
    let count = lines.len();
    let mut out = format!("@@ -1,{count} +1,{count} @@\n");
    for line in lines {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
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

/// Full lowercase commit id for `rev`, or `None` when it does not resolve.
pub fn commit_id(root: &Path, rev: &str) -> Option<String> {
    if check_rev_name(rev).is_err() {
        return None;
    }
    let repo = gix_open(root).ok()?;
    let id = repo.rev_parse_single(bstr(rev)).ok()?.detach();
    let object = repo.find_object(id).ok()?;
    let commit = object.peel_to_commit().ok()?;
    Some(commit.id.to_hex().to_string())
}

/// SHA-1 for a repository this build of gitoxide can open.
///
/// A config line `objectformat = sha256` selects SHA-256. The hash is the
/// cache key, so the two formats never share an archive.
pub fn object_hash(root: &Path) -> Option<reviewable_model::ObjectHash> {
    if gix_open(root).is_err() {
        return None;
    }
    let config = fs::read_to_string(root.join(".git/config")).unwrap_or_default();
    let sha256 = config.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        key.trim() == "objectformat" && value.trim() == "sha256"
    });
    Some(if sha256 {
        reviewable_model::ObjectHash::Sha256
    } else {
        reviewable_model::ObjectHash::Sha1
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
    fallback_default(branches)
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
                stat: FileStat::Unknown,
            });
        } else if index < parts.len() {
            let path = String::from_utf8_lossy(parts[index]).into_owned();
            index += 1;
            files.push(ChangedFile {
                status,
                path,
                old_path: None,
                stat: FileStat::Unknown,
            });
        }
    }
    files
}

struct NumstatRow {
    path: String,
    kind: NumKind,
}

#[derive(Clone, Copy)]
enum NumKind {
    Lines { added: u32, removed: u32 },
    Binary,
}

fn with_numstat(mut files: Vec<ChangedFile>, numstat: &[u8]) -> Vec<ChangedFile> {
    let rows = parse_numstat(numstat);
    let by_path: HashMap<&str, &NumstatRow> =
        rows.iter().map(|row| (row.path.as_str(), row)).collect();
    for file in &mut files {
        let row = by_path.get(file.path.as_str()).copied();
        file.stat = file_stat(&file.status, row);
    }
    files
}

fn file_stat(status: &str, row: Option<&NumstatRow>) -> FileStat {
    match status.chars().next().unwrap_or('?') {
        'R' => FileStat::Renamed,
        'C' => FileStat::Copied,
        _ => match row.map(|row| row.kind) {
            Some(NumKind::Binary) => FileStat::Binary,
            Some(NumKind::Lines { added, removed }) => FileStat::Lines { added, removed },
            None => FileStat::Unknown,
        },
    }
}

fn parse_numstat(bytes: &[u8]) -> Vec<NumstatRow> {
    if bytes.contains(&0) {
        parse_numstat_z(bytes)
    } else {
        parse_numstat_lines(bytes)
    }
}

fn parse_numstat_lines(bytes: &[u8]) -> Vec<NumstatRow> {
    let text = String::from_utf8_lossy(bytes);
    let mut rows = Vec::new();
    for line in text.lines() {
        if let Some(row) = numstat_record(line) {
            rows.push(row);
        }
    }
    rows
}

fn parse_numstat_z(bytes: &[u8]) -> Vec<NumstatRow> {
    let mut rows = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (record, next) = split_nul(rest);
        rest = next;
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record);
        let mut parts = text.splitn(3, '\t');
        let Some(added) = parts.next() else {
            continue;
        };
        let Some(removed) = parts.next() else {
            continue;
        };
        let path = parts.next().unwrap_or("");
        let Some(kind) = num_kind(added, removed) else {
            continue;
        };
        if path.is_empty() {
            let (_old, next) = split_nul(rest);
            rest = next;
            let (new_path, next) = split_nul(rest);
            rest = next;
            if new_path.is_empty() {
                continue;
            }
            rows.push(NumstatRow {
                path: String::from_utf8_lossy(new_path).into_owned(),
                kind,
            });
        } else {
            rows.push(NumstatRow {
                path: path.to_owned(),
                kind,
            });
        }
    }
    rows
}

fn numstat_record(line: &str) -> Option<NumstatRow> {
    if line.is_empty() {
        return None;
    }
    let mut parts = line.splitn(3, '\t');
    let added = parts.next()?;
    let removed = parts.next()?;
    let path = parts.next().unwrap_or("").to_owned();
    if path.is_empty() {
        return None;
    }
    Some(NumstatRow {
        path,
        kind: num_kind(added, removed)?,
    })
}

fn num_kind(added: &str, removed: &str) -> Option<NumKind> {
    if added == "-" || removed == "-" {
        return Some(NumKind::Binary);
    }
    Some(NumKind::Lines {
        added: added.parse().ok()?,
        removed: removed.parse().ok()?,
    })
}

fn split_nul(bytes: &[u8]) -> (&[u8], &[u8]) {
    match bytes.iter().position(|byte| *byte == 0) {
        Some(index) => (&bytes[..index], &bytes[index + 1..]),
        None => (bytes, &[]),
    }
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

fn gix_err(err: impl std::fmt::Display) -> GitError {
    GitError::Message(err.to_string())
}

fn bstr(text: &str) -> &gix::bstr::BStr {
    text.as_bytes().as_bstr()
}

fn gix_open(start: &Path) -> Result<gix::Repository, GitError> {
    // discover opens the work tree. It does not honor GIT_DIR, matching the
    // binary path which strips that variable.
    gix::discover(start).map_err(gix_err)
}

fn gix_toplevel(start: &Path) -> Result<PathBuf, GitError> {
    let repo = gix_open(start).map_err(|err| {
        GitError::Message(format!(
            "{} is not a Git repository. {err}",
            start.display()
        ))
    })?;
    let Some(workdir) = repo.workdir() else {
        return Err(GitError::Message(format!(
            "{} is not a Git repository.",
            start.display()
        )));
    };
    let root = workdir.to_path_buf();
    Ok(root.canonicalize().unwrap_or(root))
}

fn gix_branches(root: &Path) -> Result<Vec<String>, GitError> {
    let repo = gix_open(root)?;
    let references = repo.references().map_err(gix_err)?;
    let iter = references.local_branches().map_err(gix_err)?;
    let mut branches = Vec::new();
    for reference in iter {
        let reference = reference.map_err(gix_err)?;
        let short = reference.name().shorten().to_string();
        if !short.is_empty() {
            branches.push(short);
        }
    }
    branches.sort();
    Ok(branches)
}

fn gix_default_branch(root: &Path, branches: &[String]) -> Result<String, GitError> {
    let repo = gix_open(root)?;
    if let Ok(reference) = repo.find_reference("refs/remotes/origin/HEAD")
        && let gix::refs::TargetRef::Symbolic(name) = reference.target()
    {
        let short = name.shorten().to_string();
        let leaf = short.rsplit('/').next().unwrap_or(short.as_str());
        if branches.iter().any(|branch| branch == leaf) {
            return Ok(leaf.to_owned());
        }
    }
    Ok(fallback_default(branches))
}

fn gix_current_branch(root: &Path) -> Result<Option<String>, GitError> {
    let repo = gix_open(root)?;
    let name = repo.head_name().map_err(gix_err)?;
    Ok(name
        .map(|full| full.shorten().to_string())
        .filter(|name| !name.is_empty()))
}

fn gix_merge_base(root: &Path, base: &str, review: &str) -> Result<Option<String>, GitError> {
    let repo = gix_open(root)?;
    let one = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
    let two = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    match repo.merge_base(one, two) {
        Ok(id) => Ok(Some(id.to_string())),
        Err(gix::repository::merge_base::Error::NotFound { .. }) => Ok(None),
        Err(err) => Err(gix_err(err)),
    }
}

fn git_merge_base(root: &Path, base: &str, review: &str) -> Result<Option<String>, GitError> {
    match run_git(root, &["merge-base", base, review]) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).trim().to_owned();
            if text.len() >= 7 && text.chars().all(|ch| ch.is_ascii_hexdigit()) {
                Ok(Some(text))
            } else {
                Ok(None)
            }
        }
        Err(GitError::Spawn(err)) => Err(GitError::Spawn(err)),
        Err(_) => Ok(None),
    }
}

fn gix_name_status(
    root: &Path,
    base: &str,
    review: &str,
) -> Result<(bool, Vec<ChangedFile>), GitError> {
    let repo = gix_open(root)?;
    let base_id = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
    let review_id = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    let (three_dot, old_id) = match repo.merge_base(base_id, review_id) {
        Ok(id) => (true, id.detach()),
        Err(gix::repository::merge_base::Error::NotFound { .. }) => (false, base_id),
        Err(err) => return Err(gix_err(err)),
    };
    let old_tree = repo
        .find_commit(old_id)
        .map_err(gix_err)?
        .tree()
        .map_err(gix_err)?;
    let new_tree = repo
        .find_commit(review_id)
        .map_err(gix_err)?
        .tree()
        .map_err(gix_err)?;
    let changes = repo
        .diff_tree_to_tree(
            Some(&old_tree),
            Some(&new_tree),
            Some(gix::diff::Options::default().with_rewrites(Some(gix::diff::Rewrites::default()))),
        )
        .map_err(gix_err)?;
    let mut files = Vec::new();
    for change in changes {
        if let Some(file) = changed_file(&repo, change)? {
            files.push(file);
        }
    }
    Ok((three_dot, files))
}

fn changed_file(
    repo: &gix::Repository,
    change: gix::object::tree::diff::ChangeDetached,
) -> Result<Option<ChangedFile>, GitError> {
    use gix::object::tree::diff::ChangeDetached;
    match change {
        ChangeDetached::Addition {
            location,
            entry_mode,
            id,
            ..
        } => {
            if entry_mode.is_tree() {
                return Ok(None);
            }
            let stat = match try_blob(repo, id)? {
                Some(bytes) => lines_or_binary(b"", &bytes),
                None => FileStat::Unknown,
            };
            Ok(Some(ChangedFile {
                status: "A".to_owned(),
                path: location.to_string(),
                old_path: None,
                stat,
            }))
        }
        ChangeDetached::Deletion {
            location,
            entry_mode,
            id,
            ..
        } => {
            if entry_mode.is_tree() {
                return Ok(None);
            }
            let stat = match try_blob(repo, id)? {
                Some(bytes) => lines_or_binary(&bytes, b""),
                None => FileStat::Unknown,
            };
            Ok(Some(ChangedFile {
                status: "D".to_owned(),
                path: location.to_string(),
                old_path: None,
                stat,
            }))
        }
        ChangeDetached::Modification {
            location,
            entry_mode,
            previous_id,
            id,
            ..
        } => {
            if entry_mode.is_tree() {
                return Ok(None);
            }
            let stat = match (try_blob(repo, previous_id)?, try_blob(repo, id)?) {
                (Some(old), Some(new)) => lines_or_binary(&old, &new),
                _ => FileStat::Unknown,
            };
            Ok(Some(ChangedFile {
                status: "M".to_owned(),
                path: location.to_string(),
                old_path: None,
                stat,
            }))
        }
        ChangeDetached::Rewrite {
            source_location,
            location,
            entry_mode,
            copy,
            ..
        } => {
            if entry_mode.is_tree() {
                return Ok(None);
            }
            Ok(Some(ChangedFile {
                status: if copy { "C".to_owned() } else { "R".to_owned() },
                path: location.to_string(),
                old_path: Some(source_location.to_string()),
                stat: if copy {
                    FileStat::Copied
                } else {
                    FileStat::Renamed
                },
            }))
        }
    }
}

fn try_blob(repo: &gix::Repository, id: gix::ObjectId) -> Result<Option<Vec<u8>>, GitError> {
    let object = repo.find_object(id).map_err(gix_err)?;
    Ok(match object.try_into_blob() {
        Ok(blob) => Some(blob.data.clone()),
        Err(_) => None,
    })
}

fn lines_or_binary(old: &[u8], new: &[u8]) -> FileStat {
    if old.contains(&0) || new.contains(&0) {
        return FileStat::Binary;
    }
    let (added, removed) = count_line_delta(old, new);
    FileStat::Lines { added, removed }
}

fn count_line_delta(old: &[u8], new: &[u8]) -> (u32, u32) {
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    if old == new {
        return (0, 0);
    }
    let input = gix::diff::blob::intern::InternedInput::new(old.as_ref(), new.as_ref());
    let changes = gix::diff::blob::diff(
        gix::diff::blob::Algorithm::Histogram,
        &input,
        ChangeList {
            changes: Vec::new(),
        },
    );
    let mut added = 0u32;
    let mut removed = 0u32;
    for (old_range, new_range) in changes {
        removed = removed.saturating_add(old_range.end.saturating_sub(old_range.start));
        added = added.saturating_add(new_range.end.saturating_sub(new_range.start));
    }
    (added, removed)
}

fn git_name_status(
    root: &Path,
    base: &str,
    review: &str,
) -> Result<(bool, Vec<ChangedFile>), GitError> {
    let three_dot = merge_base_exists(root, base, review);
    let spec = if three_dot {
        format!("{base}...{review}")
    } else {
        format!("{base}..{review}")
    };
    let status_bytes = run_git(
        root,
        &[
            "diff",
            "-z",
            "--name-status",
            "--find-renames",
            spec.as_str(),
        ],
    )?;
    let numstat_bytes = run_git(
        root,
        &["diff", "-z", "--numstat", "--find-renames", spec.as_str()],
    )?;
    Ok((
        three_dot,
        with_numstat(parse_name_status_z(&status_bytes), &numstat_bytes),
    ))
}

fn gix_file_diff(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    three_dot: bool,
    context: u32,
) -> Result<String, GitError> {
    let repo = gix_open(root)?;
    let base_id = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
    let review_id = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    let old_rev = if three_dot {
        match repo.merge_base(base_id, review_id) {
            Ok(id) => id.to_string(),
            Err(gix::repository::merge_base::Error::NotFound { .. }) => base.to_owned(),
            Err(err) => return Err(gix_err(err)),
        }
    } else {
        base.to_owned()
    };
    let old_bytes = gix_blob_bytes(&repo, &old_rev, path)?;
    let new_bytes = gix_blob_bytes(&repo, review, path)?;
    // A missing path is `Ok(None)`. Both sides missing is a failed read, not
    // an empty file. `prefer_gix` then runs the git binary.
    if old_bytes.is_none() && new_bytes.is_none() {
        return Err(GitError::Message(
            "gitoxide could not read either side of this file".to_owned(),
        ));
    }
    diff_sides(old_bytes.as_deref(), new_bytes.as_deref(), context)
}

fn git_file_diff(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    three_dot: bool,
    context: u32,
) -> Result<String, GitError> {
    let spec = if three_dot {
        format!("{base}...{review}")
    } else {
        format!("{base}..{review}")
    };
    let unified = format!("--unified={context}");
    let bytes = run_git(
        root,
        &[
            "diff",
            "--no-color",
            unified.as_str(),
            spec.as_str(),
            "--",
            path,
        ],
    )?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if !text.trim().is_empty() {
        return Ok(cap_diff(text));
    }
    let old_rev = if three_dot {
        git_merge_base(root, base, review)?.unwrap_or_else(|| base.to_owned())
    } else {
        base.to_owned()
    };
    let new_text = git_show_raw(root, review, path).unwrap_or_default();
    let old_text = git_show_raw(root, &old_rev, path).unwrap_or_default();
    if new_text == old_text && !new_text.is_empty() && !new_text.contains('\0') {
        return Ok(identical_unified(&new_text));
    }
    Ok(cap_diff(text))
}

fn gix_blob_bytes(
    repo: &gix::Repository,
    rev: &str,
    path: &str,
) -> Result<Option<Vec<u8>>, GitError> {
    let spec = format!("{rev}:{path}");
    let id = match repo.rev_parse_single(bstr(&spec)) {
        Ok(id) => id,
        Err(_) => return Ok(None),
    };
    let object = repo.find_object(id).map_err(gix_err)?;
    match object.try_into_blob() {
        Ok(blob) => Ok(Some(blob.data.clone())),
        Err(_) => Ok(None),
    }
}

fn gix_blob_text(root: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    let repo = gix_open(root)?;
    repo.rev_parse_single(bstr(rev)).map_err(gix_err)?;
    let bytes = gix_blob_bytes(&repo, rev, path)?;
    Ok(bytes.and_then(blob_text))
}

fn git_blob_text(root: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    match git_show_raw(root, rev, path) {
        Some(text) => Ok(blob_text(text.into_bytes())),
        None => match run_git(root, &["rev-parse", "--verify", rev]) {
            Err(GitError::Spawn(err)) => Err(GitError::Spawn(err)),
            _ => Ok(None),
        },
    }
}

fn git_show_raw(root: &Path, rev: &str, path: &str) -> Option<String> {
    let spec = format!("{rev}:{path}");
    let bytes = run_git(root, &["show", "--no-color", "--format=", spec.as_str()]).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn blob_text(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() as u64 > crate::symbols::MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    let mut text = String::from_utf8(bytes).ok()?;
    if text.contains('\r') {
        text.retain(|ch| ch != '\r');
    }
    Some(text)
}

fn diff_sides(old: Option<&[u8]>, new: Option<&[u8]>, context: u32) -> Result<String, GitError> {
    let old = old.unwrap_or(b"");
    let new = new.unwrap_or(b"");
    if old.contains(&0) || new.contains(&0) {
        return Ok("Binary files differ\n".to_owned());
    }
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    if old == new {
        return Ok(identical_unified(&new));
    }
    let input = gix::diff::blob::intern::InternedInput::new(old.as_ref(), new.as_ref());
    let changes = gix::diff::blob::diff(
        gix::diff::blob::Algorithm::Histogram,
        &input,
        ChangeList {
            changes: Vec::new(),
        },
    );
    let before = side_lines(&input, true);
    let after = side_lines(&input, false);
    let text = cap_diff(emit_unified(&before, &after, &changes, context));
    // An empty body is a failed gitoxide diff, not "no changes". The caller
    // falls back to the git binary instead of painting a blank pane.
    if unified_has_text_line(&text) {
        Ok(text)
    } else {
        Err(GitError::Message(
            "gitoxide returned an empty diff for a changed file".to_owned(),
        ))
    }
}

fn unified_has_text_line(text: &str) -> bool {
    text.lines()
        .any(|line| matches!(line.chars().next(), Some('+' | '-' | ' ')))
}

struct ChangeList {
    changes: Vec<(Range<u32>, Range<u32>)>,
}

impl gix::diff::blob::Sink for ChangeList {
    type Out = Vec<(Range<u32>, Range<u32>)>;

    fn process_change(&mut self, before: Range<u32>, after: Range<u32>) {
        self.changes.push((before, after));
    }

    fn finish(self) -> Self::Out {
        self.changes
    }
}

fn side_lines<'a>(
    input: &'a gix::diff::blob::intern::InternedInput<&str>,
    before: bool,
) -> Vec<&'a str> {
    let tokens = if before { &input.before } else { &input.after };
    tokens.iter().map(|token| input.interner[*token]).collect()
}

/// A change belongs in this hunk. An empty side is an insertion or deletion
/// point, and it still counts when it sits on `hi`: a new file (both ends at
/// 0) or lines added at the end of the old file.
fn change_in_hunk(
    old: &Range<u32>,
    new: &Range<u32>,
    old_lo: u32,
    old_hi: u32,
    new_lo: u32,
    new_hi: u32,
) -> bool {
    side_in_hunk(old, old_lo, old_hi) && side_in_hunk(new, new_lo, new_hi)
}

fn side_in_hunk(span: &Range<u32>, lo: u32, hi: u32) -> bool {
    if span.is_empty() {
        span.start >= lo && span.start <= hi
    } else {
        span.start < hi && span.end > lo
    }
}

fn emit_unified(
    before: &[&str],
    after: &[&str],
    changes: &[(Range<u32>, Range<u32>)],
    context: u32,
) -> String {
    if changes.is_empty() {
        return identical_unified(&after.join("\n"));
    }
    let mut hunks: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (old, new) in changes {
        let old_lo = old.start.saturating_sub(context);
        let new_lo = new.start.saturating_sub(context);
        let old_hi = old.end.saturating_add(context).min(before.len() as u32);
        let new_hi = new.end.saturating_add(context).min(after.len() as u32);
        if let Some(last) = hunks.last_mut()
            && old_lo <= last.1
            && new_lo <= last.3
        {
            last.1 = last.1.max(old_hi);
            last.3 = last.3.max(new_hi);
        } else {
            hunks.push((old_lo, old_hi, new_lo, new_hi));
        }
    }
    let mut out = String::new();
    for (old_lo, old_hi, new_lo, new_hi) in hunks {
        let mut body = String::new();
        let mut old_count = 0u32;
        let mut new_count = 0u32;
        let mut old_cursor = old_lo;
        for (old, new) in changes
            .iter()
            .filter(|(old, new)| change_in_hunk(old, new, old_lo, old_hi, new_lo, new_hi))
        {
            let ctx_end = old.start.max(old_lo);
            let ctx_len = ctx_end.saturating_sub(old_cursor);
            for offset in 0..ctx_len {
                push_diff_line(&mut body, ' ', before, old_cursor + offset);
            }
            old_count += ctx_len;
            new_count += ctx_len;
            for index in old.start..old.end {
                push_diff_line(&mut body, '-', before, index);
                old_count += 1;
            }
            for index in new.start..new.end {
                push_diff_line(&mut body, '+', after, index);
                new_count += 1;
            }
            old_cursor = old.end;
        }
        let tail = old_hi.saturating_sub(old_cursor);
        for offset in 0..tail {
            push_diff_line(&mut body, ' ', before, old_cursor + offset);
        }
        old_count += tail;
        new_count += tail;
        let old_start = if old_count == 0 { 0 } else { old_lo + 1 };
        let new_start = if new_count == 0 { 0 } else { new_lo + 1 };
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        out.push_str(&body);
    }
    out
}

fn push_diff_line(out: &mut String, prefix: char, lines: &[&str], index: u32) {
    out.push(prefix);
    if let Some(line) = lines.get(index as usize) {
        out.push_str(line);
    }
    out.push('\n');
}

fn diff_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            let mut end = index;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(&text[start..end]);
            start = index + 1;
        }
        index += 1;
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn cap_diff(mut text: String) -> String {
    if text.len() <= DIFF_BYTE_CAP {
        return text;
    }
    let mut end = DIFF_BYTE_CAP;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(newline) = text[..end].rfind('\n') {
        end = newline;
    }
    text.truncate(end);
    text.push_str("\n\n[diff truncated]\n");
    text
}

fn fallback_default(branches: &[String]) -> String {
    for candidate in ["master", "main", "trunk"] {
        if branches.iter().any(|branch| branch == candidate) {
            return candidate.to_owned();
        }
    }
    branches
        .first()
        .cloned()
        .unwrap_or_else(|| "main".to_owned())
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

    use super::FileListMark;
    use super::FileStat;
    use super::compare;
    use super::file_stat;
    use super::open_repo;
    use super::parse_name_status_z;
    use super::parse_numstat;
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
    fn branch_list_with_master_and_main_selects_master() {
        let branches = vec!["main".to_owned(), "master".to_owned()];
        assert_eq!(super::fallback_default(&branches), "master");
    }

    #[test]
    fn feature_branch_lists_the_changed_file() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/lib.rs"), "fn kept() {}\n").unwrap();
        fs::write(temp.0.join("notes.txt"), "same\nfn kept() {}\n").unwrap();
        git(&temp.0, &["add", "src/lib.rs", "notes.txt"]);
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
        let lib = compared
            .files
            .iter()
            .find(|file| file.path == "src/lib.rs")
            .unwrap();
        assert_eq!(
            lib.stat,
            FileStat::Lines {
                added: 1,
                removed: 0
            }
        );
        let diff = super::file_diff(&repo.root, "main", "feature", "src/lib.rs", true).unwrap();
        assert!(diff.text.contains("fn added()"), "{}", diff.text);
        assert!(!diff.used_binary);
        let same = super::file_diff(&repo.root, "main", "feature", "notes.txt", true).unwrap();
        assert!(!same.used_binary);
        let parsed = crate::diff::parse_unified(&same.text);
        assert!(parsed.rows.iter().any(|row| {
            row.left_text.as_deref() == Some("fn kept() {}")
                && row.right_text.as_deref() == Some("fn kept() {}")
        }));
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

    #[test]
    fn numstat_12_3_becomes_plus_12_and_minus_3() {
        let rows = parse_numstat(b"12\t3\tsrc/git.rs");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "src/git.rs");
        assert_eq!(
            file_stat("M", Some(&rows[0])).list_mark(),
            Some(FileListMark::Counts {
                added: "+12".to_owned(),
                removed: "\u{2212}3".to_owned(),
            })
        );

        let binary = parse_numstat(b"-\t-\tassets/logo.png\n");
        assert_eq!(
            file_stat("M", Some(&binary[0])).list_mark(),
            Some(FileListMark::Marker("binary"))
        );
        let dirty_rename = parse_numstat(b"4\t1\told.rs");
        assert_eq!(
            file_stat("R090", Some(&dirty_rename[0])).list_mark(),
            Some(FileListMark::Marker("renamed"))
        );
        assert_eq!(
            file_stat("C100", None).list_mark(),
            Some(FileListMark::Marker("copied"))
        );
    }

    #[test]
    fn git_numstat_counts_text_and_marks_rename_and_binary() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/git.rs"), "a\nb\nc\n").unwrap();
        fs::write(temp.0.join("old.rs"), "same\n").unwrap();
        fs::write(temp.0.join("pic.bin"), [0, 1, 2]).unwrap();
        git(&temp.0, &["add", "."]);
        git(&temp.0, &["commit", "-m", "base"]);
        git(&temp.0, &["switch", "-c", "feature"]);
        let rewritten: String = (0..12).map(|index| format!("n{index}\n")).collect();
        fs::write(temp.0.join("src/git.rs"), rewritten).unwrap();
        git(&temp.0, &["mv", "old.rs", "new.rs"]);
        fs::write(temp.0.join("pic.bin"), [0, 255]).unwrap();
        git(&temp.0, &["add", "."]);
        git(&temp.0, &["commit", "-m", "change"]);

        let compared = compare(&temp.0, "main", "feature").unwrap();
        let text = compared
            .files
            .iter()
            .find(|file| file.path == "src/git.rs")
            .unwrap();
        assert_eq!(
            text.stat.list_mark(),
            Some(FileListMark::Counts {
                added: "+12".to_owned(),
                removed: "\u{2212}3".to_owned(),
            })
        );
        let renamed = compared
            .files
            .iter()
            .find(|file| file.path == "new.rs")
            .unwrap();
        assert_eq!(
            renamed.stat.list_mark(),
            Some(FileListMark::Marker("renamed"))
        );
        let binary = compared
            .files
            .iter()
            .find(|file| file.path == "pic.bin")
            .unwrap();
        assert_eq!(binary.stat, FileStat::Binary);
        assert_eq!(
            binary.stat.list_mark(),
            Some(FileListMark::Marker("binary"))
        );
    }

    #[test]
    fn a_nul_in_the_middle_of_a_buffer_is_binary() {
        let mut text = b"pub fn render() {\n".to_vec();
        text.extend_from_slice(b"    let notice = \"Binary files a/a.png and b/a.png differ\";\n");
        text.extend_from_slice(b"    let patch = \"GIT binary patch\";\n");
        for n in 0..600 {
            text.extend(format!("    let line_{n} = {n};\n").into_bytes());
        }
        text.extend_from_slice(b"}\n");
        let mut changed = text.clone();
        changed.extend_from_slice(b"pub fn extra() {}\n");
        assert!(matches!(
            super::lines_or_binary(&text, &changed),
            FileStat::Lines { added: 1, .. }
        ));
        let diff =
            super::diff_sides(Some(&text), Some(&changed), super::FULL_FILE_CONTEXT).unwrap();
        let parsed = crate::diff::parse_unified(&diff);
        assert!(!parsed.binary);
        assert!(crate::diff::empty_diff_message(&parsed).is_none());
        assert!(
            parsed
                .lines
                .iter()
                .any(|line| line.text.contains("Binary files "))
        );

        let mut nulled = text.clone();
        nulled.insert(text.len() / 2, 0);
        assert!(matches!(
            super::lines_or_binary(&text, &nulled),
            FileStat::Binary
        ));
        let binary =
            super::diff_sides(Some(&text), Some(&nulled), super::FULL_FILE_CONTEXT).unwrap();
        let parsed = crate::diff::parse_unified(&binary);
        assert!(parsed.binary);
        assert!(parsed.lines.is_empty());
    }

    #[test]
    fn gitoxide_is_attempted_before_the_binary() {
        let order = std::cell::RefCell::new(Vec::new());
        let failed = super::prefer_gix(
            || {
                order.borrow_mut().push("gix");
                Err::<&str, _>(super::GitError::Message("gitoxide failed".to_owned()))
            },
            || {
                order.borrow_mut().push("git");
                Ok("from-git")
            },
        )
        .unwrap();
        assert_eq!(order.borrow().as_slice(), ["gix", "git"]);
        assert!(failed.used_binary);
        assert_eq!(failed.value, "from-git");

        order.borrow_mut().clear();
        let native = super::prefer_gix(
            || {
                order.borrow_mut().push("gix");
                Ok::<_, super::GitError>("from-gix")
            },
            || {
                order.borrow_mut().push("git");
                Ok("from-git")
            },
        )
        .unwrap();
        assert_eq!(order.borrow().as_slice(), ["gix"]);
        assert!(!native.used_binary);
        assert_eq!(native.value, "from-gix");
    }

    #[test]
    fn added_file_numstat_3296_is_not_an_empty_diff() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::create_dir_all(temp.0.join("src")).unwrap();
        fs::write(temp.0.join("src/kept.rs"), "fn kept() {}\n").unwrap();
        git(&temp.0, &["add", "src/kept.rs"]);
        git(&temp.0, &["commit", "-m", "base"]);
        git(&temp.0, &["switch", "-c", "feature"]);
        let mut body = String::new();
        for n in 1..=3296 {
            body.push_str(&format!("fn line_{n}() {{}}\n"));
        }
        fs::write(temp.0.join("src/ui.rs"), &body).unwrap();
        git(&temp.0, &["add", "src/ui.rs"]);
        git(&temp.0, &["commit", "-m", "add ui"]);

        let compared = compare(&temp.0, "main", "feature").unwrap();
        let file = compared
            .files
            .iter()
            .find(|file| file.path == "src/ui.rs")
            .unwrap();
        match file.stat.list_mark() {
            Some(FileListMark::Counts { added, removed }) => {
                assert_eq!(added, "+3296");
                assert_eq!(removed, "\u{2212}0");
            }
            other => panic!("expected +3296 line counts, got {other:?}"),
        }
        let diff = super::file_diff(&temp.0, "main", "feature", "src/ui.rs", true).unwrap();
        let parsed = crate::diff::parse_unified(&diff.text);
        let added_lines = parsed
            .lines
            .iter()
            .filter(|line| line.kind == crate::diff::LineKind::Added && !line.text.is_empty())
            .count();
        assert!(
            crate::diff::empty_diff_message(&parsed).is_none(),
            "empty message {:?} used_binary {} added_lines {added_lines} head {}",
            crate::diff::empty_diff_message(&parsed),
            diff.used_binary,
            diff.text.chars().take(160).collect::<String>()
        );
        assert_eq!(added_lines, 3296, "used_binary {}", diff.used_binary);
        assert!(
            !diff.used_binary,
            "gitoxide should emit the added lines itself"
        );
        assert!(
            parsed
                .lines
                .iter()
                .any(|line| line.text.contains("fn line_1()"))
        );
        assert!(
            parsed
                .lines
                .iter()
                .any(|line| line.text.contains("fn line_3296()"))
        );
    }

    #[test]
    fn whole_file_keeps_unchanged_lines_around_a_change() {
        let temp = temp_git();
        init_repo(&temp.0);
        let mut before = String::new();
        for n in 1..=40 {
            before.push_str(&format!("line {n}\n"));
        }
        fs::write(temp.0.join("notes.txt"), &before).unwrap();
        git(&temp.0, &["add", "notes.txt"]);
        git(&temp.0, &["commit", "-m", "base"]);
        git(&temp.0, &["switch", "-c", "feature"]);
        let after = before.replacen("line 20\n", "line 20 changed\n", 1);
        fs::write(temp.0.join("notes.txt"), &after).unwrap();
        git(&temp.0, &["add", "notes.txt"]);
        git(&temp.0, &["commit", "-m", "edit"]);

        let diff = super::file_diff(&temp.0, "main", "feature", "notes.txt", true).unwrap();
        let parsed = crate::diff::parse_unified(&diff.text);
        assert!(
            parsed.lines.iter().any(|line| {
                line.kind == crate::diff::LineKind::Context && line.text == "line 1"
            })
        );
        assert!(
            parsed.lines.iter().any(|line| {
                line.kind == crate::diff::LineKind::Context && line.text == "line 40"
            })
        );
        assert!(parsed.lines.iter().any(|line| {
            line.kind == crate::diff::LineKind::Added && line.text == "line 20 changed"
        }));
        assert!(
            parsed.lines.iter().any(|line| {
                line.kind == crate::diff::LineKind::Removed && line.text == "line 20"
            })
        );
        assert!(crate::diff::empty_diff_message(&parsed).is_none());
    }

    #[test]
    fn lines_inserted_at_the_start_stay_in_the_diff() {
        let temp = temp_git();
        init_repo(&temp.0);
        fs::write(temp.0.join("notes.txt"), "keep\nstay\n").unwrap();
        git(&temp.0, &["add", "notes.txt"]);
        git(&temp.0, &["commit", "-m", "base"]);
        git(&temp.0, &["switch", "-c", "feature"]);
        fs::write(temp.0.join("notes.txt"), "added\nkeep\nstay\n").unwrap();
        git(&temp.0, &["add", "notes.txt"]);
        git(&temp.0, &["commit", "-m", "insert"]);

        let diff = super::file_diff(&temp.0, "main", "feature", "notes.txt", true).unwrap();
        let parsed = crate::diff::parse_unified(&diff.text);
        assert!(
            parsed
                .lines
                .iter()
                .any(|line| { line.kind == crate::diff::LineKind::Added && line.text == "added" })
        );
        assert!(
            parsed
                .lines
                .iter()
                .any(|line| { line.kind == crate::diff::LineKind::Context && line.text == "keep" })
        );
        assert!(crate::diff::empty_diff_message(&parsed).is_none());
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
