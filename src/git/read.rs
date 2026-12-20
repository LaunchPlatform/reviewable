//! Upstream counts and fetch into remote-tracking refs.
//!
//! Fetch writes `refs/remotes/<name>/*` only. It does not update local branches,
//! the index, the worktree, tags, or `FETCH_HEAD`, and it does not prune.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::FetchReport;
use super::GitError;
use super::cli;
use super::oxide;

/// The checked-out branch and the remote-tracking ref a pull would use.
pub(super) enum UpstreamSetup {
    Detached,
    Untracked {
        branch: String,
    },
    /// `branch.<name>.merge` is not a branch this fetch writes.
    Unmapped {
        branch: String,
        upstream: String,
    },
    Ready {
        remote: String,
        full: String,
        display: String,
    },
}

/// Result of a fast-forward pull.
#[derive(Debug)]
pub(crate) struct PullReport {
    /// Sentence for the status bar.
    pub(crate) summary: String,
    /// The checked-out branch moved, so the open repository should reload.
    pub(crate) reload: bool,
}

/// Fetch the upstream remote, then fast-forward the checked-out branch.
///
/// The fetch uses the same remote-tracking refspec as [`fetch_remotes`]. The
/// fast-forward refuses a diverged branch and a dirty worktree, and it does
/// not create a merge commit. `Ok(None)` means `cancel` was set.
pub(crate) fn pull_upstream(
    root: &Path,
    begin_update: impl FnOnce() -> bool,
    cancel: &AtomicBool,
) -> Result<Option<PullReport>, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let setup = match oxide::upstream_setup(root, cancel) {
        Ok(setup) => setup,
        Err(GitError::Cancelled) => return Ok(None),
        Err(_) if cancel.load(Ordering::Relaxed) => return Ok(None),
        Err(_) => {
            super::fallback();
            cli::upstream_setup(root, cancel)
        }?,
    };
    let (remote, full, display) = match setup {
        UpstreamSetup::Detached => {
            return Err(GitError::Message(
                "Detached HEAD has no branch to pull.".to_owned(),
            ));
        }
        UpstreamSetup::Untracked { branch } => {
            return Err(GitError::Message(format!("{branch} has no upstream.")));
        }
        UpstreamSetup::Unmapped { branch, upstream } => {
            return Err(GitError::Message(format!(
                "{branch} · {upstream} cannot be pulled."
            )));
        }
        UpstreamSetup::Ready {
            remote,
            full,
            display,
            ..
        } => (remote, full, display),
    };
    if !safe_remote_name(&remote) {
        return Err(GitError::Message(
            "Refusing to pull a remote name that cannot be passed safely.".to_owned(),
        ));
    }
    match fetch_one(root, &remote, cancel) {
        FetchOne::Cancelled => return Ok(None),
        FetchOne::Failed(message) => return Err(GitError::Message(message)),
        FetchOne::Gitoxide | FetchOne::Binary => {}
    }
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if !begin_update() {
        return Ok(None);
    }
    // Once committed, never interrupt Git or the subsequent HEAD check.
    match cli::fast_forward(root, &full, &AtomicBool::new(false)) {
        Ok(true) => Ok(Some(PullReport {
            summary: format!("Pulled {display}."),
            reload: true,
        })),
        Ok(false) => Ok(Some(PullReport {
            summary: format!("{display} is up to date."),
            reload: false,
        })),
        Err(GitError::Cancelled) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Download branch tips for every configured remote.
///
/// `Ok(None)` means `cancel` was set. The repository's local branches stay as they were.
pub(crate) fn fetch_remotes(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Option<FetchReport>, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let names = match oxide::remote_names(root) {
        Ok(names) => names,
        Err(GitError::Cancelled) => return Ok(None),
        Err(_) if cancel.load(Ordering::Relaxed) => return Ok(None),
        Err(_) => {
            super::fallback();
            cli::remote_names(root, cancel)
        }?,
    };
    let (accepted, skipped) = split_remote_names(names);
    if accepted.is_empty() {
        return Err(GitError::Message(if skipped.is_empty() {
            "This repository has no remotes to fetch.".to_owned()
        } else {
            "Every remote name was refused. Nothing was fetched.".to_owned()
        }));
    }
    let mut remotes = Vec::new();
    let mut failed = Vec::new();
    let mut used_binary = false;
    for name in accepted {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match fetch_one(root, &name, cancel) {
            FetchOne::Gitoxide => remotes.push(name),
            FetchOne::Binary => {
                used_binary = true;
                remotes.push(name);
            }
            FetchOne::Cancelled => return Ok(None),
            FetchOne::Failed(message) => failed.push(format!("{name}: {message}")),
        }
    }
    if remotes.is_empty() {
        let detail = if failed.is_empty() {
            "Nothing was fetched.".to_owned()
        } else {
            failed.join(" ")
        };
        return Err(GitError::Message(detail));
    }
    Ok(Some(FetchReport {
        remotes,
        skipped,
        used_binary,
        failed,
    }))
}

enum FetchOne {
    Gitoxide,
    Binary,
    Cancelled,
    Failed(String),
}

fn fetch_one(root: &Path, name: &str, cancel: &AtomicBool) -> FetchOne {
    match oxide::fetch_remote(root, name, cancel) {
        Ok(()) => FetchOne::Gitoxide,
        Err(GitError::Cancelled) => FetchOne::Cancelled,
        Err(_) if cancel.load(Ordering::Relaxed) => FetchOne::Cancelled,
        Err(_) => {
            super::fallback();
            match cli::fetch_remote(root, name, cancel) {
                Ok(()) => FetchOne::Binary,
                Err(GitError::Cancelled) => FetchOne::Cancelled,
                Err(_) if cancel.load(Ordering::Relaxed) => FetchOne::Cancelled,
                Err(err) => FetchOne::Failed(err.to_string()),
            }
        }
    }
}

/// Names git will not treat as a flag or a refspec metacharacter.
pub(super) fn safe_remote_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !std::path::Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lock"))
        && !name.contains("..")
        && !name.contains("//")
        && bytes.iter().all(|byte| {
            matches!(
                byte,
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' | b'/'
            )
        })
}

/// Fetch refspec whose destination is only the remote-tracking namespace.
pub(super) fn tracking_refspec(remote: &str) -> String {
    format!("+refs/heads/*:refs/remotes/{remote}/*")
}

/// The remote-tracking ref [`tracking_refspec`] writes for `branch.<name>.merge`.
pub(super) struct TrackingTip {
    /// Full ref, such as `refs/remotes/origin/main`.
    pub(super) full: String,
    /// Short name for the git panel, such as `origin/main`.
    pub(super) display: String,
}

/// Map `branch.<name>.remote` and `branch.<name>.merge` onto the ref fetch writes.
///
/// This does not consult `remote.<name>.fetch`. A refspec that points at
/// `refs/heads/` must not make a pull fast-forward a different local branch.
/// `None` means `merge` is not a branch tip we store under `refs/remotes/`.
pub(super) fn tracking_tip(remote: &str, merge: &str) -> Option<TrackingTip> {
    let short = merge.strip_prefix("refs/heads/")?;
    if !safe_remote_name(remote) || !safe_ref_piece(short) {
        return None;
    }
    Some(TrackingTip {
        full: format!("refs/remotes/{remote}/{short}"),
        display: format!("{remote}/{short}"),
    })
}

/// A configured merge ref that is safe to show when it is not a branch tip.
pub(super) fn configured_label(merge: &str) -> String {
    let merge = merge.trim();
    if merge.is_empty() || merge.starts_with('-') || merge.chars().any(char::is_control) {
        "upstream".to_owned()
    } else {
        merge.to_owned()
    }
}

/// A branch name that can sit under `refs/remotes/<remote>/` and be passed to `git merge`.
///
/// `+`, `@`, and non-ASCII are real branch characters. `^`, `~`, `:`, and `..` are
/// revision syntax, so a name that contains them is not the ref fetch wrote.
fn safe_ref_piece(name: &str) -> bool {
    if name.is_empty()
        || name == "@"
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.starts_with('-')
        || name.contains("..")
        || name.contains("//")
        || name.contains("@{")
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
    {
        return false;
    }
    name.split('/')
        .all(|piece| !piece.is_empty() && !piece.ends_with('.') && !component_ends_with_lock(piece))
}

fn component_ends_with_lock(piece: &str) -> bool {
    piece.eq_ignore_ascii_case(".lock")
        || std::path::Path::new(piece)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lock"))
}

pub(super) fn split_remote_names(
    names: impl IntoIterator<Item = String>,
) -> (Vec<String>, Vec<String>) {
    let mut accepted = Vec::new();
    let mut skipped = Vec::new();
    for name in names {
        if safe_remote_name(&name) {
            accepted.push(name);
        } else {
            skipped.push(name);
        }
    }
    (accepted, skipped)
}
