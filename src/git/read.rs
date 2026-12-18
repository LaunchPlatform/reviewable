//! Upstream counts and fetch into remote-tracking refs.
//!
//! Fetch writes `refs/remotes/<name>/*` only. It does not update local branches,
//! the index, the worktree, tags, or any remote.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::FetchReport;
use super::GitError;
use super::UpstreamReading;
use super::cli;
use super::oxide;

/// Stop an ahead/behind walk after this many commits and report [`super::CommitDistance::AtLeast`].
pub(super) const UPSTREAM_COUNT_CAP: u32 = 10_000;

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
    match oxide::fetch(root, cancel) {
        Ok(fetched) => Ok(Some(FetchReport {
            remotes: fetched.remotes,
            skipped: fetched.skipped,
            used_binary: false,
        })),
        Err(GitError::Cancelled) => Ok(None),
        Err(_) if cancel.load(Ordering::Relaxed) => Ok(None),
        Err(_) => match cli::fetch(root, cancel) {
            Ok(fetched) => Ok(Some(FetchReport {
                remotes: fetched.remotes,
                skipped: fetched.skipped,
                used_binary: true,
            })),
            Err(GitError::Cancelled) => Ok(None),
            Err(_) if cancel.load(Ordering::Relaxed) => Ok(None),
            Err(err) => Err(err),
        },
    }
}

/// Read the checked-out branch against its remote-tracking ref.
///
/// `Ok(None)` means `cancel` was set. This does not contact a remote.
pub(crate) fn read_upstream(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Option<UpstreamReading>, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    match oxide::upstream(root, cancel) {
        Ok(reading) => Ok(Some(reading)),
        Err(GitError::Cancelled) => Ok(None),
        Err(_) if cancel.load(Ordering::Relaxed) => Ok(None),
        Err(_) => match cli::upstream(root, cancel) {
            Ok(reading) => Ok(Some(reading)),
            Err(GitError::Cancelled) => Ok(None),
            Err(_) if cancel.load(Ordering::Relaxed) => Ok(None),
            Err(err) => Err(err),
        },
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

pub(super) struct RemoteFetch {
    pub(super) remotes: Vec<String>,
    pub(super) skipped: Vec<String>,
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
