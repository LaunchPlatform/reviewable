//! Local Git state. gitoxide (`gix`) is tried first. The system `git` binary
//! runs only for the call gitoxide could not finish.

mod cli;
mod cli_output;
pub(crate) mod document;
mod oxide;
mod read;
pub(crate) mod review;
mod snapshot;
#[cfg(test)]
mod tests;
mod unified;

use std::path::Path;
use std::path::PathBuf;

use thiserror::Error;

use crate::worktree::TreeNode;
use crate::worktree::safe_rel;
use crate::worktree::working_tree;

pub(crate) use cli::switch_clean;
pub(crate) use read::fetch_remotes;
pub(crate) use read::pull_upstream;
pub(crate) use snapshot::provider_sources;
pub(crate) use snapshot::revision_sources;

/// Unchanged lines kept around a change. Large enough that the review shows
/// the whole file, with additions and deletions highlighted in place.
pub(crate) const FULL_FILE_CONTEXT: u32 = 2_000_000_000;

pub(crate) use unified::full_file_diff;

/// Git's empty tree object id (SHA-1). Used as the virtual base when diffing a root commit.
pub(crate) const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Git's empty tree object id (SHA-256).
pub(crate) const EMPTY_TREE_SHA256: &str =
    "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

pub(crate) fn is_empty_tree(rev: &str) -> bool {
    rev == EMPTY_TREE_SHA1 || rev == EMPTY_TREE_SHA256
}

/// Whether a diff compares against the merge base (`base...review`) or tip-to-tip (`base..review`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffRange {
    TwoDot,
    ThreeDot,
}

/// Whether the active diff compares two branches or two explicit commits.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CompareKind {
    #[default]
    Branches,
    Commits,
}

/// Summary metadata for one commit in a branch's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommitSummary {
    /// Full lowercase hex object id.
    pub(crate) oid: String,
    /// Abbreviated lowercase hex object id.
    pub(crate) short_oid: String,
    /// First line of the commit message, trimmed.
    pub(crate) subject: String,
    /// Author display name.
    pub(crate) author: String,
    /// Commit timestamp in Unix seconds.
    pub(crate) time_secs: i64,
    /// Full lowercase hex object ids of parent commits.
    pub(crate) parents: Vec<String>,
    /// Local branch names pointing directly at this commit, sorted.
    pub(crate) branches: Vec<String>,
}

/// One page of commits reachable from a branch or revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommitPage {
    pub(crate) commits: Vec<CommitSummary>,
    /// Whether more ancestor commits exist beyond the requested limit.
    pub(crate) has_more: bool,
}

#[derive(Debug, Error)]
pub(crate) enum GitError {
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
    /// The caller set the cancel flag. Not a failure of the repository.
    #[error("cancelled")]
    Cancelled,
}

/// Remotes whose branch tips were stored under `refs/remotes/<name>/`.
///
/// Local branches, the index, and the worktree are left unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FetchReport {
    /// Remotes that were fetched, in the order they were contacted.
    pub(crate) remotes: Vec<String>,
    /// Configured names that were not passed to fetch.
    pub(crate) skipped: Vec<String>,
    /// The system `git` binary ran because gitoxide could not finish the fetch.
    pub(crate) used_binary: bool,
    /// Remotes that were contacted and did not update. Earlier names in `remotes` did.
    pub(crate) failed: Vec<String>,
}

impl FetchReport {
    /// One line for the git panel.
    pub(crate) fn summary(&self) -> String {
        let names = if self.remotes.is_empty() {
            "remotes".to_owned()
        } else {
            self.remotes.join(", ")
        };
        let text = if self.used_binary {
            format!("Fetched {names} with git.")
        } else {
            format!("Fetched {names}.")
        };
        let text = if self.skipped.is_empty() {
            text
        } else {
            let count = self.skipped.len();
            let label = if count == 1 { "name" } else { "names" };
            format!("{text} Skipped {count} remote {label} with an unsafe name.")
        };
        if self.failed.is_empty() {
            return text;
        }
        let count = self.failed.len();
        let label = if count == 1 { "remote" } else { "remotes" };
        let mut text = format!("{text} {count} {label} failed.");
        for failure in &self.failed {
            text.push(' ');
            text.push_str(&one_status_line(failure));
        }
        text
    }
}

/// Collapse a git error onto one status-bar line and keep it short.
fn one_status_line(text: &str) -> String {
    const MAX: usize = 180;
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX {
        return flat;
    }
    let mut cut: String = flat.chars().take(MAX).collect();
    cut.push('…');
    cut
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ChangedFile {
    /// Navigation stops in this file, including context-only renames.
    pub(crate) hunk_count: usize,
    pub(crate) status: String,
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
    pub(crate) stat: FileStat,
}

/// Added and removed lines for one changed file.
///
/// A rename or a binary file keeps a short marker. Those are not line counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum FileStat {
    Lines { added: u32, removed: u32 },
    Binary,
    Renamed,
    Copied,
    Unknown,
}

/// What the changed-file list draws for a [`FileStat`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileListMark {
    Counts { added: String, removed: String },
    Marker(&'static str),
}

impl FileStat {
    /// `+N` and `−N` (U+2212) for a text diff. Markers stay words.
    pub(crate) fn list_mark(self) -> Option<FileListMark> {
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

/// A remote-tracking branch and the host of that remote's fetch URL.
///
/// `name` matches an entry in the branch list and on a commit. `host` is empty
/// when the remote has no fetch URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteTip {
    pub(crate) name: String,
    pub(crate) host: String,
}

/// Local and remote-tracking branch names, plus the remote host for each tip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BranchCatalog {
    pub(super) names: Vec<String>,
    pub(super) remote_tips: Vec<RemoteTip>,
}

#[derive(Clone, Debug)]
pub(crate) struct Repo {
    pub(crate) root: PathBuf,
    pub(crate) branches: Vec<String>,
    /// Remote-tracking names from `branches`, with the fetch host of each remote.
    pub(crate) remote_tips: Vec<RemoteTip>,
    pub(crate) checked_out_branch: Option<String>,
    pub(crate) default_branch: String,
    pub(crate) review_branch: String,
    pub(crate) tree: TreeNode,
    pub(crate) tree_truncated: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Compare {
    pub(crate) files: Vec<ChangedFile>,
    pub(crate) three_dot: bool,
    pub(crate) note: String,
}

/// Text produced for one Git call, plus whether the system binary had to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitText {
    pub(crate) text: String,
    pub(crate) used_binary: bool,
}

/// Try gitoxide, then the system `git` binary if that call returns an error.
fn prefer_gix<T>(
    native: impl FnOnce() -> Result<T, GitError>,
    binary: impl FnOnce() -> Result<T, GitError>,
) -> Result<GitTextSlot<T>, GitError> {
    match native().inspect_err(|_| fallback()) {
        Ok(value) => Ok(GitTextSlot {
            value,
            used_binary: false,
        }),
        Err(_) => binary()
            .inspect_err(|_| {
                crate::diagnostics::event(crate::diagnostics::Level::Warn, "git", "cli_failed");
            })
            .map(|value| GitTextSlot {
                value,
                used_binary: true,
            }),
    }
}

fn fallback() {
    crate::diagnostics::event(
        crate::diagnostics::Level::Warn,
        "git",
        "gitoxide_failed_using_cli",
    );
}

struct GitTextSlot<T> {
    value: T,
    used_binary: bool,
}

pub(crate) fn branch_catalog(root: &Path) -> Result<BranchCatalog, GitError> {
    Ok(prefer_gix(|| oxide::catalog(root), || cli::catalog(root))?.value)
}

pub(crate) fn toplevel(start: &Path) -> Result<PathBuf, GitError> {
    Ok(prefer_gix(|| oxide::toplevel(start), || cli::toplevel(start))?.value)
}

pub(crate) fn open_repo(path: &Path) -> Result<Repo, GitError> {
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
    let catalog = branch_catalog(&root)?;
    let branches = catalog.names;
    let remote_tips = catalog.remote_tips;
    if branches.is_empty() {
        return Err(GitError::Message(
            "This repository has no branches yet.".to_owned(),
        ));
    }
    let default_branch = prefer_gix(
        || oxide::default_branch(&root, &branches),
        || Ok(cli::default_branch(&root, &branches)),
    )?
    .value;
    let checked_out_branch = prefer_gix(
        || oxide::current_branch(&root),
        || Ok(cli::current_branch(&root)),
    )?
    .value;
    let review_branch = match &checked_out_branch {
        Some(name) if branches.iter().any(|branch| branch == name) => name.clone(),
        _ => default_branch.clone(),
    };
    let (tree, tree_truncated) = working_tree(&root);
    Ok(Repo {
        root,
        branches,
        remote_tips,
        checked_out_branch,
        default_branch,
        review_branch,
        tree,
        tree_truncated,
    })
}

/// Sums text line additions and deletions across all changed files in a comparison.
pub(crate) fn sum_file_stats(files: &[ChangedFile]) -> FileStat {
    let mut added = 0u32;
    let mut removed = 0u32;
    let mut saw_lines = false;
    let mut saw_binary = false;
    for file in files {
        match file.stat {
            FileStat::Lines {
                added: file_added,
                removed: file_removed,
            } => {
                added = added.saturating_add(file_added);
                removed = removed.saturating_add(file_removed);
                saw_lines = true;
            }
            FileStat::Binary => saw_binary = true,
            FileStat::Renamed | FileStat::Copied | FileStat::Unknown => {}
        }
    }
    if saw_lines || files.is_empty() {
        FileStat::Lines { added, removed }
    } else if saw_binary {
        FileStat::Binary
    } else {
        FileStat::Lines {
            added: 0,
            removed: 0,
        }
    }
}

/// Total line additions and deletions for `branch` relative to `base`.
pub(crate) fn branch_diff_stat(root: &Path, base: &str, branch: &str) -> FileStat {
    match compare(root, base, branch) {
        Ok(compared) => sum_file_stats(&compared.files),
        Err(_) => FileStat::Unknown,
    }
}

pub(crate) fn compare(root: &Path, base: &str, review: &str) -> Result<Compare, GitError> {
    compare_branches(root, base, review, base, review)
}

/// Read the pinned revisions while keeping the selected branch names in the UI.
pub(crate) fn compare_branches(
    root: &Path,
    base: &str,
    review: &str,
    base_label: &str,
    review_label: &str,
) -> Result<Compare, GitError> {
    check_rev_name(base)?;
    check_rev_name(review)?;
    if base_label == review_label {
        return Ok(Compare {
            files: Vec::new(),
            three_dot: true,
            note: format!(
                "Review branch and base are both {base_label}, so there is no branch diff."
            ),
        });
    }
    let listed = prefer_gix(
        || oxide::name_status(root, base, review, DiffRange::ThreeDot),
        || cli::name_status(root, base, review, DiffRange::ThreeDot),
    )?;
    let three_dot = listed.value.0;
    let files = listed.value.1;
    let note = if three_dot {
        format!("Changes on {review_label} since the merge base with {base_label}.")
    } else {
        format!(
            "No merge base between {base_label} and {review_label}. Showing the tip-to-tip diff. Pick another base if this cut is wrong."
        )
    };
    Ok(Compare {
        files,
        three_dot,
        note,
    })
}

/// Direct tree-to-tree diff (`base..review`) between two commits.
pub(crate) fn compare_commits(root: &Path, base: &str, review: &str) -> Result<Compare, GitError> {
    check_rev_name(base)?;
    check_rev_name(review)?;
    let short_base = short_oid(base);
    let short_review = short_oid(review);
    if base == review {
        return Ok(Compare {
            files: Vec::new(),
            three_dot: false,
            note: format!("Both selected commits are {short_base}, so there is no diff."),
        });
    }
    let listed = prefer_gix(
        || oxide::name_status(root, base, review, DiffRange::TwoDot),
        || cli::name_status(root, base, review, DiffRange::TwoDot),
    )?;
    let files = listed.value.1;
    let note = if is_empty_tree(base) {
        format!("Changes in root commit {short_review}.")
    } else {
        format!("Changes from {short_base} to {short_review}.")
    };
    Ok(Compare {
        files,
        three_dot: false,
        note,
    })
}

/// Incremental background commit history stream for one revision.
///
/// Holds a single `gix` revision walker across pages so subsequent pages run in
/// `O(page_size)` without re-walking from HEAD. Falls back to `git log` when
/// `gix` cannot open the repository. Dropping the stream cooperatively cancels
/// its worker thread.
pub(crate) struct CommitStream {
    req_tx: std::sync::mpsc::Sender<usize>,
    page_rx: std::sync::mpsc::Receiver<Result<CommitPage, GitError>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for CommitStream {
    fn drop(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl CommitStream {
    /// Starts a background commit stream for `rev` without blocking the caller.
    ///
    /// Page 1 (up to `initial_limit` commits) arrives asynchronously through
    /// [`Self::try_recv`], and `on_page` is invoked after each page or error is
    /// queued so the UI can request a repaint.
    pub(crate) fn open(
        root: &Path,
        rev: &str,
        initial_limit: usize,
        on_page: impl Fn() + Send + 'static,
    ) -> Result<Self, GitError> {
        check_rev_name(rev)?;
        let (req_tx, req_rx) = std::sync::mpsc::channel();
        let (page_tx, page_rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let root_owned = root.to_path_buf();
        let rev_owned = rev.to_owned();
        std::thread::Builder::new()
            .name("reviewable-commits".to_owned())
            .spawn(move || {
                if oxide::stream_commits(
                    &root_owned,
                    &rev_owned,
                    initial_limit,
                    &req_rx,
                    &page_tx,
                    &worker_cancel,
                    &on_page,
                )
                .is_err()
                    && !worker_cancel.load(std::sync::atomic::Ordering::Relaxed)
                {
                    fallback();
                    cli::stream_commits(
                        &root_owned,
                        &rev_owned,
                        initial_limit,
                        &req_rx,
                        &page_tx,
                        &worker_cancel,
                        &on_page,
                    );
                }
                drop(page_tx);
                on_page();
            })
            .map_err(|err| GitError::Message(format!("Could not start commit reader: {err}")))?;
        Ok(Self {
            req_tx,
            page_rx,
            cancel,
        })
    }

    /// Opens a commit stream and blocks until page 1 arrives or `cancel` is set.
    ///
    /// For background worker threads only; never call on the UI thread.
    /// Returns `Ok(None)` when `cancel` fires before page 1 completes.
    pub(crate) fn open_blocking(
        root: &Path,
        rev: &str,
        initial_limit: usize,
        cancel: &std::sync::atomic::AtomicBool,
        on_page: impl Fn() + Send + 'static,
    ) -> Result<Option<(CommitPage, Option<Self>)>, GitError> {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(None);
        }
        let stream = Self::open(root, rev, initial_limit, on_page)?;
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                stream.cancel();
                return Ok(None);
            }
            match stream
                .page_rx
                .recv_timeout(std::time::Duration::from_millis(20))
            {
                Ok(Ok(first)) => {
                    let kept = first.has_more.then_some(stream);
                    return Ok(Some((first, kept)));
                }
                Ok(Err(err)) => return Err(err),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Ok(None);
                    }
                    return Err(GitError::Message(
                        "Commit reader stopped before returning history.".to_owned(),
                    ));
                }
            }
        }
    }

    /// Signal the background commit walker to stop cooperatively.
    pub(crate) fn cancel(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn cancel_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        std::sync::Arc::clone(&self.cancel)
    }

    /// Ask the worker thread for the next `limit` commits.
    pub(crate) fn request_more(&self, limit: usize) -> bool {
        self.req_tx.send(limit).is_ok()
    }

    /// Poll for an arriving page without blocking the UI thread.
    pub(crate) fn try_recv(
        &self,
    ) -> Result<Result<CommitPage, GitError>, std::sync::mpsc::TryRecvError> {
        self.page_rx.try_recv()
    }
}

/// Up to `limit` commits reachable from `rev`, newest commit time first.
#[cfg(test)]
pub(crate) fn commits(root: &Path, rev: &str, limit: usize) -> Result<CommitPage, GitError> {
    check_rev_name(rev)?;
    Ok(prefer_gix(
        || oxide::commits(root, rev, limit),
        || cli::commits(root, rev, limit),
    )?
    .value)
}

/// First 7 characters of a commit id, or the whole string when shorter.
pub(crate) fn short_oid(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn commit_subject(message: &str) -> String {
    message
        .lines()
        .next()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

/// For a rename or copy the left and right blobs have different paths.
#[derive(Clone, Copy)]
pub(crate) struct DiffPaths<'a> {
    pub(crate) before: &'a str,
    pub(crate) current: &'a str,
}

impl ChangedFile {
    pub(crate) fn diff_paths(&self) -> DiffPaths<'_> {
        DiffPaths {
            before: self.old_path.as_deref().unwrap_or(&self.path),
            current: &self.path,
        }
    }
}

#[cfg(test)]
pub(crate) fn file_diff(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    range: DiffRange,
) -> Result<GitText, GitError> {
    file_diff_with_context(
        root,
        base,
        review,
        DiffPaths {
            before: path,
            current: path,
        },
        range,
        FULL_FILE_CONTEXT,
    )
}

/// Unified diff of one file. `context` is how many unchanged lines stay around
/// each change. [`FULL_FILE_CONTEXT`] keeps the whole file.
pub(crate) fn file_diff_with_context(
    root: &Path,
    base: &str,
    review: &str,
    paths: DiffPaths<'_>,
    range: DiffRange,
    context: u32,
) -> Result<GitText, GitError> {
    let _scope = crate::diagnostics::scope("git", "file_diff");
    check_rev_name(base)?;
    check_rev_name(review)?;
    if !safe_rel(paths.before) || !safe_rel(paths.current) {
        return Err(GitError::Message(
            "Refusing to diff a path outside the repository.".to_owned(),
        ));
    }
    let loaded = prefer_gix(
        || oxide::file_diff(root, base, review, paths, range, context),
        || cli::file_diff(root, base, review, paths, range, context),
    )?;
    Ok(GitText {
        text: loaded.value,
        used_binary: loaded.used_binary,
    })
}

/// Blob text for highlighting. `None` when the path is missing, binary, or
/// larger than the index cap, so the view stays plain text.
pub(crate) fn show_blob(root: &Path, rev: &str, path: &str) -> Option<String> {
    if check_rev_name(rev).is_err() || !safe_rel(path) {
        return None;
    }
    prefer_gix(
        || oxide::blob_text(root, rev, path),
        || cli::blob_text(root, rev, path),
    )
    .ok()?
    .value
}

pub(crate) fn merge_base_commit(root: &Path, base: &str, review: &str) -> Option<String> {
    if check_rev_name(base).is_err() || check_rev_name(review).is_err() {
        return None;
    }
    prefer_gix(
        || oxide::merge_base(root, base, review),
        || cli::merge_base(root, base, review),
    )
    .ok()?
    .value
}

/// Full lowercase commit id for `rev`, or `None` when it does not resolve.
pub(crate) fn commit_id(root: &Path, rev: &str) -> Option<String> {
    check_rev_name(rev).ok()?;
    oxide::commit_id(root, rev).or_else(|| {
        fallback();
        cli::commit_id(root, rev)
    })
}

/// Find the highest-priority regular file in a revision, in order of `names`.
pub(crate) fn revision_file<'a>(
    root: &Path,
    rev: &str,
    names: &[&'a str],
    skip_dir: fn(&str) -> bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<&'a str> {
    if check_rev_name(rev).is_err()
        || is_empty_tree(rev)
        || cancel.load(std::sync::atomic::Ordering::Relaxed)
    {
        return None;
    }
    let found = prefer_gix(
        || oxide::revision_file(root, rev, names, skip_dir, cancel),
        || cli::revision_file(root, rev, names, skip_dir, cancel),
    )
    .ok()?;
    names.get(found.value).copied()
}

/// Object hash of the repository at `root`, or `None` when it is not a repository.
///
/// `extensions.objectFormat = sha256` selects SHA-256. The hash is part of the
/// cache key, so the two formats never share an archive. This gitoxide build
/// only opens SHA-1 repositories, so a SHA-256 one is read by the binary.
pub(crate) fn object_hash(root: &Path) -> Option<reviewable_model::ObjectHash> {
    prefer_gix(|| oxide::object_hash(root), || cli::object_hash(root))
        .ok()
        .map(|found| found.value)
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

/// Text of a blob small enough to index, without carriage returns.
///
/// A binary blob, a blob over the cap, or invalid UTF-8 is `None`.
fn raw_indexable_text(bytes: Vec<u8>) -> Option<String> {
    if u64::try_from(bytes.len()).map_or(true, |len| len > crate::git::document::LIMIT)
        || bytes.contains(&0)
    {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Short name of a branch ref that belongs in the review list.
///
/// Local branches stay `feature`. Remote-tracking branches keep the remote,
/// as in `origin/feature` or `upstream/feature`. `refs/remotes/<remote>/HEAD`
/// is that remote's default pointer, so it is not its own branch. `remotes`
/// are the configured remote names, which may themselves contain slashes.
fn branch_from_ref<'a>(full: &'a str, remotes: &[String]) -> Option<&'a str> {
    if let Some(name) = full.strip_prefix("refs/heads/") {
        return (!name.is_empty()).then_some(name);
    }
    let name = full.strip_prefix("refs/remotes/")?;
    if name.is_empty() || is_remote_head(name, remotes) {
        return None;
    }
    Some(name)
}

/// `origin/HEAD` names the remote's default branch. A branch such as
/// `origin/feature/HEAD` is a real branch and stays. A remote whose name
/// contains a slash (`foo/bar`) keeps its pointer at `foo/bar/HEAD`.
fn is_remote_head(short: &str, remotes: &[String]) -> bool {
    remotes
        .iter()
        .any(|remote| short.strip_prefix(remote.as_str()) == Some("/HEAD"))
        || matches!(short.split_once('/'), Some((_, "HEAD")))
}

/// Host of a Git fetch or push URL. An empty string means the URL has no host.
pub(super) fn url_host(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let parsed = gix::Url::from_bytes(gix::bstr::ByteSlice::as_bstr(trimmed.as_bytes()));
    parsed
        .ok()
        .and_then(|url| url.host().map(str::to_owned))
        .unwrap_or_default()
}

/// Fetch host for a remote-tracking short name such as `origin/feature`.
///
/// The longest configured remote name wins, so `foo/bar/main` belongs to the
/// remote `foo/bar` rather than `foo`.
pub(super) fn host_for_remote_branch<'a>(short: &str, hosts: &'a [(String, String)]) -> &'a str {
    hosts
        .iter()
        .filter(|(name, _)| {
            short
                .strip_prefix(name.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|(name, _)| name.len())
        .map_or("", |(_, host)| host.as_str())
}

/// Names plus the remote host for each remote-tracking branch.
///
/// `remote` entries are `(short name, fetch host)`. The short name is
/// `origin/feature` before a same-named local branch renames the remote ref.
pub(super) fn assemble_catalog(local: Vec<String>, remote: Vec<(String, String)>) -> BranchCatalog {
    let mut tips = Vec::with_capacity(remote.len());
    let mut shorts = Vec::with_capacity(remote.len());
    for (short, host) in remote {
        tips.push(RemoteTip {
            name: remote_display_name(&short, &local),
            host,
        });
        shorts.push(short);
    }
    let names = merge_branch_names(local, &shorts);
    tips.sort_by(|left, right| left.name.cmp(&right.name));
    tips.dedup_by(|left, right| left.name == right.name);
    BranchCatalog {
        names,
        remote_tips: tips,
    }
}

/// One sorted list of local branches and remote-tracking branches.
///
/// A local branch and a remote-tracking branch can share a short name
/// (`origin/topic`). Rev-parse resolves that name to the local ref, so the
/// remote ref is listed as `refs/remotes/origin/topic`.
fn merge_branch_names(local: Vec<String>, remote: &[String]) -> Vec<String> {
    let mut names: Vec<String> = remote
        .iter()
        .map(|name| remote_display_name(name, &local))
        .collect();
    names.extend(local);
    names.sort();
    names.dedup();
    names
}

fn remote_display_name(short: &str, local: &[String]) -> String {
    if local.iter().any(|name| name == short) {
        format!("refs/remotes/{short}")
    } else {
        short.to_owned()
    }
}

/// Branch to treat as the default given the name `origin/HEAD` points at.
///
/// `origin/release/1.0` prefers the local branch `release/1.0`, then the
/// remote-tracking branch `origin/release/1.0`. The last path segment is not
/// a branch name.
fn preferred_default(branches: &[String], origin_head: &str) -> Option<String> {
    let origin_head = origin_head.trim();
    if origin_head.is_empty() {
        return None;
    }
    let remote_branch = origin_head
        .strip_prefix("refs/remotes/")
        .or_else(|| origin_head.strip_prefix("remotes/"))
        .unwrap_or(origin_head);
    let local = remote_branch
        .strip_prefix("origin/")
        .unwrap_or(remote_branch);
    if branches.iter().any(|branch| branch == local) {
        return Some(local.to_owned());
    }
    if local != remote_branch && branches.iter().any(|branch| branch == remote_branch) {
        return Some(remote_branch.to_owned());
    }
    None
}

/// Default branch when `origin/HEAD` is missing.
///
/// `local` is the local branch names. A fetched `origin/main` does not replace
/// a local branch such as `develop`. Remote names are used only when the
/// repository has no local branch.
fn fallback_default(local: &[String], branches: &[String]) -> String {
    for candidate in ["master", "main", "trunk"] {
        if local.iter().any(|branch| branch == candidate) {
            return candidate.to_owned();
        }
    }
    if let Some(branch) = local.iter().min() {
        return branch.clone();
    }
    for candidate in ["origin/master", "origin/main", "origin/trunk"] {
        if branches.iter().any(|branch| branch == candidate) {
            return candidate.to_owned();
        }
    }
    branches
        .iter()
        .min()
        .cloned()
        .unwrap_or_else(|| "main".to_owned())
}
