//! gitoxide (`gix`) reads. Each call opens the repository and returns a
//! [`GitError`] that lets the caller fall back to the `git` binary.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use gix::bstr::ByteSlice;
use reviewable_model::ObjectHash;

use super::ChangedFile;
use super::CommitPage;
use super::CommitSummary;
use super::DiffRange;
use super::FileStat;
use super::GitError;
use super::commit_subject;
use super::fallback_default;
use super::is_empty_tree;
use super::read::configured_label;
use super::read::tracking_refspec;
use super::read::tracking_tip;
use super::short_oid;
use super::unified::diff_sides;

fn gix_err(err: impl std::fmt::Display) -> GitError {
    GitError::Message(err.to_string())
}

fn remote_label(remote: &gix::Remote<'_>) -> Option<String> {
    let name = remote.name()?;
    std::str::from_utf8(name.as_ref()).ok().map(str::to_owned)
}

fn bstr(text: &str) -> &gix::bstr::BStr {
    text.as_bytes().as_bstr()
}

fn open(start: &Path) -> Result<gix::Repository, GitError> {
    // Keep both ownership levels independent of user and system config.
    gix::discover_opts(
        start,
        gix::discover::upwards::Options::default(),
        gix::open::Options::isolated(),
    )
    .map_err(gix_err)
}

pub(super) fn toplevel(start: &Path) -> Result<PathBuf, GitError> {
    let repo = open(start).map_err(|err| {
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
    // canonicalize on Windows is `\\?\C:\...`. The window shows a normal path.
    Ok(crate::paths::strip_verbatim_prefix(
        &root.canonicalize().unwrap_or(root),
    ))
}

#[cfg(test)]
pub(super) fn branches(root: &Path) -> Result<Vec<String>, GitError> {
    Ok(catalog(root)?.names)
}

pub(super) fn catalog(root: &Path) -> Result<super::BranchCatalog, GitError> {
    let repo = open(root)?;
    let hosts = remote_hosts(&repo);
    let (local, remote) = local_and_remote(&repo)?;
    let remote = remote
        .into_iter()
        .map(|short| {
            let host = super::host_for_remote_branch(&short, &hosts).to_owned();
            (short, host)
        })
        .collect();
    Ok(super::assemble_catalog(local, remote))
}

fn remote_hosts(repo: &gix::Repository) -> Vec<(String, String)> {
    let mut hosts = Vec::new();
    for name in repo.remote_names() {
        let name = name.to_string();
        if name.is_empty() {
            continue;
        }
        let host = repo
            .try_find_remote(bstr(&name))
            .and_then(Result::ok)
            .and_then(|remote| {
                remote
                    .url(gix::remote::Direction::Fetch)
                    .and_then(gix::Url::host)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        hosts.push((name, host));
    }
    hosts
}

fn local_and_remote(repo: &gix::Repository) -> Result<(Vec<String>, Vec<String>), GitError> {
    let remotes = configured_remotes(repo);
    let references = repo.references().map_err(gix_err)?;
    let mut local = Vec::new();
    // Finish one iterator before the next. Each holds the packed-refs buffer.
    append_branch_names(
        &mut local,
        references.local_branches().map_err(gix_err)?,
        &[],
    )?;
    let mut remote = Vec::new();
    append_branch_names(
        &mut remote,
        references.remote_branches().map_err(gix_err)?,
        &remotes,
    )?;
    Ok((local, remote))
}

fn configured_remotes(repo: &gix::Repository) -> Vec<String> {
    repo.remote_names()
        .into_iter()
        .map(|name| name.to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

fn append_branch_names<'repo, I, E>(
    branches: &mut Vec<String>,
    iter: I,
    remotes: &[String],
) -> Result<(), GitError>
where
    I: IntoIterator<Item = Result<gix::Reference<'repo>, E>>,
    E: std::fmt::Display,
{
    for reference in iter {
        let reference = reference.map_err(gix_err)?;
        if let Some(name) = listed_branch_name(&reference, remotes) {
            branches.push(name);
        }
    }
    Ok(())
}

fn listed_branch_name(reference: &gix::Reference<'_>, remotes: &[String]) -> Option<String> {
    let full = std::str::from_utf8(reference.name().as_bstr()).ok()?;
    super::branch_from_ref(full, remotes).map(ToOwned::to_owned)
}

pub(super) fn default_branch(root: &Path, branches: &[String]) -> Result<String, GitError> {
    let repo = open(root)?;
    if let Ok(reference) = repo.find_reference("refs/remotes/origin/HEAD")
        && let gix::refs::TargetRef::Symbolic(name) = reference.target()
    {
        let short = name.shorten().to_string();
        if let Some(chosen) = super::preferred_default(branches, &short) {
            return Ok(chosen);
        }
    }
    let (local, _) = local_and_remote(&repo)?;
    Ok(fallback_default(&local, branches))
}

pub(super) fn current_branch(root: &Path) -> Result<Option<String>, GitError> {
    let repo = open(root)?;
    let name = repo.head_name().map_err(gix_err)?;
    Ok(name
        .map(|full| full.shorten().to_string())
        .filter(|name| !name.is_empty()))
}

pub(super) fn merge_base(
    root: &Path,
    base: &str,
    review: &str,
) -> Result<Option<String>, GitError> {
    let repo = open(root)?;
    let one = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
    let two = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    match repo.merge_base(one, two) {
        Ok(Some(id)) => Ok(Some(id.to_string())),
        Ok(None) => Ok(None),
        Err(err) => Err(gix_err(err)),
    }
}

pub(super) fn name_status(
    root: &Path,
    base: &str,
    review: &str,
    range: DiffRange,
) -> Result<(bool, Vec<ChangedFile>), GitError> {
    name_status_with(root, base, review, range, None)
}

pub(super) fn name_status_with(
    root: &Path,
    base: &str,
    review: &str,
    range: DiffRange,
    cancel: Option<&AtomicBool>,
) -> Result<(bool, Vec<ChangedFile>), GitError> {
    // Tree comparisons can consult diff drivers for rename detection.
    // Deny trusted configuration here while keeping remote metadata
    // available for catalog and explicit synchronization operations.
    let repo = gix::discover_opts(
        root,
        gix::discover::upwards::Options::default(),
        gix::open::Options::isolated().filter_config_section(|_| false),
    )
    .map_err(gix_err)?;

    let review_id = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    let new_tree = repo
        .find_commit(review_id)
        .map_err(gix_err)?
        .tree()
        .map_err(gix_err)?;
    let (three_dot, old_tree) = if range == DiffRange::TwoDot && is_empty_tree(base) {
        (false, None)
    } else {
        let base_id = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
        let (three_dot, old_id) = match range {
            DiffRange::ThreeDot => match repo.merge_base(base_id, review_id) {
                Ok(Some(id)) => (true, id.detach()),
                Ok(None) => (false, base_id),
                Err(err) => return Err(gix_err(err)),
            },
            DiffRange::TwoDot => (false, base_id),
        };
        let tree = repo
            .find_commit(old_id)
            .map_err(gix_err)?
            .tree()
            .map_err(gix_err)?;
        (three_dot, Some(tree))
    };
    let changes = repo
        .diff_tree_to_tree(
            old_tree.as_ref(),
            Some(&new_tree),
            Some(gix::diff::Options::default().with_rewrites(Some(gix::diff::Rewrites::default()))),
        )
        .map_err(gix_err)?;
    let mut files = Vec::new();
    for change in changes {
        if cancel.is_some_and(is_cancelled) {
            return Err(GitError::Cancelled);
        }
        if let Some(file) = changed_file(&repo, change, cancel.map(|_| super::document::LIMIT))? {
            files.push(file);
        }
    }
    Ok((three_dot, files))
}

fn changed_file(
    repo: &gix::Repository,
    change: gix::object::tree::diff::ChangeDetached,
    limit: Option<u64>,
) -> Result<Option<ChangedFile>, GitError> {
    use gix::object::tree::diff::ChangeDetached;
    let read = |id| try_blob(repo, id, limit);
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
            let (stat, hunk_count) = match read(id)? {
                Some(bytes) => lines_or_binary(b"", &bytes),
                None => (FileStat::Unknown, 0),
            };
            Ok(Some(ChangedFile {
                hunk_count,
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
            let (stat, hunk_count) = match read(id)? {
                Some(bytes) => lines_or_binary(&bytes, b""),
                None => (FileStat::Unknown, 0),
            };
            Ok(Some(ChangedFile {
                hunk_count,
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
            let (stat, hunk_count) = match (read(previous_id)?, read(id)?) {
                (Some(old), Some(new)) => lines_or_binary(&old, &new),
                _ => (FileStat::Unknown, 0),
            };
            Ok(Some(ChangedFile {
                hunk_count,
                status: "M".to_owned(),
                path: location.to_string(),
                old_path: None,
                stat,
            }))
        }
        ChangeDetached::Rewrite {
            source_location,
            source_id,
            id,
            location,
            entry_mode,
            copy,
            ..
        } => {
            if entry_mode.is_tree() {
                return Ok(None);
            }
            let hunk_count = match (read(source_id)?, read(id)?) {
                (Some(old), Some(new)) => lines_or_binary(&old, &new).1,
                _ => 0,
            };
            Ok(Some(ChangedFile {
                hunk_count,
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

fn try_blob(
    repo: &gix::Repository,
    id: gix::ObjectId,
    limit: Option<u64>,
) -> Result<Option<Vec<u8>>, GitError> {
    if let Some(max) = limit
        && repo.find_header(id).map_err(gix_err)?.size() > max
    {
        return Ok(None);
    }
    let object = repo.find_object(id).map_err(gix_err)?;
    Ok(match object.try_into_blob() {
        Ok(mut blob) => Some(std::mem::take(&mut blob.data)),
        Err(_) => None,
    })
}

pub(super) fn lines_or_binary(old: &[u8], new: &[u8]) -> (FileStat, usize) {
    if old.contains(&0) || new.contains(&0) {
        return (FileStat::Binary, 0);
    }
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    if old == new {
        // diff_sides emits one context-only section for identical nonempty text.
        return (
            FileStat::Lines {
                added: 0,
                removed: 0,
            },
            usize::from(!old.is_empty()),
        );
    }
    let input = gix::diff::blob::InternedInput::new(old.as_ref(), new.as_ref());
    let diff = gix::diff::blob::Diff::compute(gix::diff::blob::Algorithm::Histogram, &input);
    (
        FileStat::Lines {
            added: diff.count_additions(),
            removed: diff.count_removals(),
        },
        diff.hunks().count(),
    )
}

pub(super) fn file_diff(
    root: &Path,
    base: &str,
    review: &str,
    paths: super::DiffPaths<'_>,
    range: DiffRange,
    context: u32,
) -> Result<String, GitError> {
    let repo = open(root)?;
    let review_id = repo
        .rev_parse_single(bstr(review))
        .map_err(gix_err)?
        .detach();
    let old_bytes = if range == DiffRange::TwoDot && is_empty_tree(base) {
        None
    } else {
        let base_id = repo.rev_parse_single(bstr(base)).map_err(gix_err)?.detach();
        let old_rev = match range {
            DiffRange::ThreeDot => match repo.merge_base(base_id, review_id) {
                Ok(Some(id)) => id.to_string(),
                Ok(None) => base.to_owned(),
                Err(err) => return Err(gix_err(err)),
            },
            DiffRange::TwoDot => base.to_owned(),
        };
        blob_bytes(&repo, &old_rev, paths.before)?
    };
    let new_bytes = blob_bytes(&repo, review, paths.current)?;
    // A missing path is `Ok(None)`. Both sides missing is a failed read, not
    // an empty file. `prefer_gix` then runs the git binary.
    if (old_bytes.is_none() && new_bytes.is_none())
        || (paths.before != paths.current && (old_bytes.is_none() || new_bytes.is_none()))
    {
        return Err(GitError::Message("Could not read this file.".to_owned()));
    }
    diff_sides(old_bytes.as_deref(), new_bytes.as_deref(), context)
}

fn blob_bytes(repo: &gix::Repository, rev: &str, path: &str) -> Result<Option<Vec<u8>>, GitError> {
    let spec = format!("{rev}:{path}");
    let Ok(id) = repo.rev_parse_single(bstr(&spec)) else {
        return Ok(None);
    };
    let object = repo.find_object(id).map_err(gix_err)?;
    match object.try_into_blob() {
        Ok(blob) => Ok(Some(blob.data.clone())),
        Err(_) => Ok(None),
    }
}

pub(super) fn blob_text(root: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    let repo = open(root)?;
    let Ok(id) = repo.rev_parse_single(bstr(&format!("{rev}:{path}"))) else {
        repo.rev_parse_single(bstr(rev)).map_err(gix_err)?;
        return Ok(None);
    };
    if repo.find_header(id).map_err(gix_err)?.size() > crate::git::document::LIMIT {
        return Ok(None);
    }
    let mut blob = repo.find_blob(id).map_err(gix_err)?;
    Ok(super::raw_indexable_text(std::mem::take(&mut blob.data)))
}

pub(super) fn revision_file(
    root: &Path,
    rev: &str,
    names: &[&str],
    skip_dir: fn(&str) -> bool,
    cancel: &AtomicBool,
) -> Result<usize, GitError> {
    let mut best = names.len();
    visit_revision_files(root, rev, skip_dir, cancel, |path, _| {
        let file = path.rsplit('/').next().unwrap_or(path);
        if let Some(rank) = names[..best].iter().position(|&name| name == file) {
            best = rank;
        }
        best != 0
    })?;
    Ok(best)
}

pub(super) fn visit_revision_files(
    root: &Path,
    rev: &str,
    skip_dir: fn(&str) -> bool,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&str, gix::ObjectId) -> bool,
) -> Result<gix::Repository, GitError> {
    let repo = open(root)?;
    let id = repo.rev_parse_single(bstr(rev)).map_err(gix_err)?.detach();
    let tree_id = repo
        .find_object(id)
        .map_err(gix_err)?
        .peel_to_commit()
        .map_err(gix_err)?
        .tree_id()
        .map_err(gix_err)?
        .detach();
    let mut stack = vec![(String::new(), tree_id)];
    'walk: while let Some((prefix, id)) = stack.pop() {
        if is_cancelled(cancel) {
            return Err(GitError::Cancelled);
        }
        let tree = repo.find_tree(id).map_err(gix_err)?;
        for entry in tree.iter() {
            if is_cancelled(cancel) {
                return Err(GitError::Cancelled);
            }
            let entry = entry.map_err(gix_err)?;
            let Ok(name) = std::str::from_utf8(entry.inner.filename) else {
                continue;
            };
            if entry.inner.mode.is_tree() && !skip_dir(name) {
                stack.push((format!("{prefix}{name}/"), entry.object_id()));
            } else if entry.inner.mode.is_blob()
                && !visit(&format!("{prefix}{name}"), entry.object_id())
            {
                break 'walk;
            }
        }
    }
    Ok(repo)
}

pub(super) fn commit_id(root: &Path, rev: &str) -> Option<String> {
    let repo = open(root).ok()?;
    let id = repo.rev_parse_single(bstr(rev)).ok()?.detach();
    let commit = repo.find_object(id).ok()?.peel_to_commit().ok()?;
    Some(commit.id.to_hex().to_string())
}

pub(super) fn object_hash(root: &Path) -> Result<ObjectHash, GitError> {
    let repo = open(root)?;
    let sha256 = repo
        .config_snapshot()
        .string("extensions.objectFormat")
        .is_some_and(|format| format.eq_ignore_ascii_case(b"sha256"));
    Ok(if sha256 {
        ObjectHash::Sha256
    } else {
        ObjectHash::Sha1
    })
}

#[cfg(test)]
pub(super) fn commits(root: &Path, rev: &str, limit: usize) -> Result<CommitPage, GitError> {
    let mut repo = open(root)?;
    repo.object_cache_size_if_unset(4 * 1024 * 1024);
    let tip = repo
        .rev_parse_single(bstr(rev))
        .map_err(gix_err)?
        .object()
        .map_err(gix_err)?
        .peel_to_commit()
        .map_err(gix_err)?
        .id;
    let branch_heads = commit_branch_names(&repo)?;
    let mut walk = repo
        .rev_walk([tip])
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ))
        .all()
        .map_err(gix_err)?;
    let mut pending = None;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match next_walk_page(&mut walk, &branch_heads, &mut pending, limit, &cancel)? {
        WalkPage::Ready(page) => Ok(page),
        WalkPage::Cancelled => Ok(CommitPage {
            commits: Vec::new(),
            has_more: false,
        }),
    }
}

enum WalkPage {
    Ready(CommitPage),
    Cancelled,
}

fn is_cancelled(cancel: &std::sync::atomic::AtomicBool) -> bool {
    cancel.load(std::sync::atomic::Ordering::Relaxed)
}

/// Keeps a single `gix` revision walker alive across pages so subsequent pages
/// advance in `O(page_size)` without re-walking from HEAD.
///
/// Returns `Err` only if opening or reading the first page fails (before
/// anything is sent on `page_tx`), allowing the caller to fall back to `git`.
pub(super) fn stream_commits(
    root: &Path,
    rev: &str,
    initial_limit: usize,
    req_rx: &std::sync::mpsc::Receiver<usize>,
    page_tx: &std::sync::mpsc::Sender<Result<CommitPage, GitError>>,
    cancel: &std::sync::atomic::AtomicBool,
    on_page: &(impl Fn() + ?Sized),
) -> Result<(), GitError> {
    if is_cancelled(cancel) {
        return Ok(());
    }
    let mut repo = open(root)?;
    repo.object_cache_size_if_unset(4 * 1024 * 1024);
    let tip = repo
        .rev_parse_single(bstr(rev))
        .map_err(gix_err)?
        .object()
        .map_err(gix_err)?
        .peel_to_commit()
        .map_err(gix_err)?
        .id;
    if is_cancelled(cancel) {
        return Ok(());
    }
    let branch_heads = commit_branch_names(&repo)?;
    let mut walk = repo
        .rev_walk([tip])
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ))
        .all()
        .map_err(gix_err)?;
    let mut pending = None;
    let first = match next_walk_page(
        &mut walk,
        &branch_heads,
        &mut pending,
        initial_limit,
        cancel,
    )? {
        WalkPage::Ready(page) => page,
        WalkPage::Cancelled => return Ok(()),
    };
    if is_cancelled(cancel) {
        return Ok(());
    }
    let more = first.has_more;
    let sent = page_tx.send(Ok(first)).is_ok();
    on_page();
    if !sent || !more {
        return Ok(());
    }
    while let Ok(limit) = req_rx.recv() {
        if is_cancelled(cancel) {
            break;
        }
        let next = match next_walk_page(&mut walk, &branch_heads, &mut pending, limit, cancel) {
            Ok(WalkPage::Ready(page)) => Ok(page),
            Ok(WalkPage::Cancelled) => break,
            Err(err) => Err(err),
        };
        if is_cancelled(cancel) {
            break;
        }
        let more = next.as_ref().is_ok_and(|page| page.has_more);
        let sent = page_tx.send(next).is_ok();
        on_page();
        if !sent || !more {
            break;
        }
    }
    Ok(())
}

fn next_walk_page(
    walk: &mut gix::revision::Walk<'_>,
    branch_heads: &HashMap<gix::ObjectId, Vec<String>>,
    pending: &mut Option<CommitSummary>,
    limit: usize,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<WalkPage, GitError> {
    let mut commits = Vec::with_capacity(limit.min(256));
    if limit > 0
        && let Some(first) = pending.take()
    {
        commits.push(first);
    }
    while commits.len() < limit {
        if is_cancelled(cancel) {
            return Ok(WalkPage::Cancelled);
        }
        let Some(entry) = walk.next() else {
            return Ok(WalkPage::Ready(CommitPage {
                commits,
                has_more: false,
            }));
        };
        let info = entry.map_err(gix_err)?;
        commits.push(decode_walk_entry(&info, branch_heads)?);
    }
    if is_cancelled(cancel) {
        return Ok(WalkPage::Cancelled);
    }
    if pending.is_none()
        && let Some(entry) = walk.next()
    {
        let info = entry.map_err(gix_err)?;
        *pending = Some(decode_walk_entry(&info, branch_heads)?);
    }
    Ok(WalkPage::Ready(CommitPage {
        commits,
        has_more: pending.is_some(),
    }))
}

fn decode_walk_entry(
    info: &gix::revision::walk::Info<'_>,
    branch_heads: &HashMap<gix::ObjectId, Vec<String>>,
) -> Result<CommitSummary, GitError> {
    let commit = info.object().map_err(gix_err)?;
    let decoded = commit.decode().map_err(gix_err)?;
    let oid = info.id.to_hex().to_string();
    let short = short_oid(&oid).to_owned();
    let subject = commit_subject(&decoded.message.to_str_lossy());
    let author = decoded
        .author()
        .map(|sig| sig.name.to_str_lossy().trim().to_owned())
        .unwrap_or_default();
    let time_secs = info
        .commit_time
        .or_else(|| {
            decoded
                .committer()
                .ok()
                .and_then(|sig| sig.time().ok())
                .map(|time| time.seconds)
        })
        .unwrap_or(0);
    let parents = info
        .parent_ids
        .iter()
        .map(|id| id.to_hex().to_string())
        .collect();
    let branches = branch_heads.get(&info.id).cloned().unwrap_or_default();
    Ok(CommitSummary {
        oid,
        short_oid: short,
        subject,
        author,
        time_secs,
        parents,
        branches,
    })
}

pub(super) fn remote_names(root: &Path) -> Result<Vec<String>, GitError> {
    let repo = open(root)?;
    repo.remote_names()
        .into_iter()
        .map(|name| {
            std::str::from_utf8(name.as_ref())
                .map(str::to_owned)
                .map_err(|_| GitError::Message("A remote name is not UTF-8.".to_owned()))
        })
        .collect()
}

pub(super) fn fetch_remote(root: &Path, name: &str, cancel: &AtomicBool) -> Result<(), GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    let mut repo = open(root)?;
    // Reflog updates need a committer. A missing `user.name` must not turn a
    // local fetch into a failure; the fallback stays in memory.
    repo.committer_or_set_generic_fallback().map_err(gix_err)?;
    let mut remote = repo
        .find_remote(name)
        .map_err(gix_err)?
        .with_fetch_tags(gix::remote::fetch::Tags::None);
    let spec = tracking_refspec(name);
    remote
        .replace_refspecs([spec.as_str()], gix::remote::Direction::Fetch)
        .map_err(gix_err)?;
    let prepare = remote
        .connect(gix::remote::Direction::Fetch)
        .map_err(gix_err)?
        .prepare_fetch(
            gix::progress::Discard,
            gix::remote::ref_map::Options::default(),
        )
        .map_err(gix_err)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    prepare
        .receive(gix::progress::Discard, cancel)
        .map_err(|err| {
            if cancel.load(Ordering::Relaxed) {
                GitError::Cancelled
            } else {
                gix_err(err)
            }
        })?;
    Ok(())
}

pub(super) fn upstream_setup(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<super::read::UpstreamSetup, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    let repo = open(root)?;
    let Some(full) = repo.head_name().map_err(gix_err)? else {
        return Ok(super::read::UpstreamSetup::Detached);
    };
    let branch = full.shorten().to_string();
    if branch.is_empty() {
        return Ok(super::read::UpstreamSetup::Detached);
    }
    let merge = match repo.branch_remote_ref_name(full.as_ref(), gix::remote::Direction::Fetch) {
        None => return Ok(super::read::UpstreamSetup::Untracked { branch }),
        Some(Ok(name)) => name.to_string(),
        Some(Err(err)) => return Err(gix_err(err)),
    };
    let remote_name = match repo.branch_remote(bstr(&branch), gix::remote::Direction::Fetch) {
        None => return Ok(super::read::UpstreamSetup::Untracked { branch }),
        Some(Ok(remote)) => match remote_label(&remote) {
            Some(name) => name,
            None => return Ok(super::read::UpstreamSetup::Untracked { branch }),
        },
        Some(Err(err)) => return Err(gix_err(err)),
    };
    let Some(tip) = tracking_tip(&remote_name, &merge) else {
        return Ok(super::read::UpstreamSetup::Unmapped {
            branch,
            upstream: configured_label(&merge),
        });
    };
    Ok(super::read::UpstreamSetup::Ready {
        remote: remote_name,
        full: tip.full,
        display: tip.display,
    })
}

fn commit_branch_names(
    repo: &gix::Repository,
) -> Result<HashMap<gix::ObjectId, Vec<String>>, GitError> {
    let remotes = configured_remotes(repo);
    let references = repo.references().map_err(gix_err)?;
    let mut by_oid: HashMap<gix::ObjectId, Vec<String>> = HashMap::new();
    record_branch_heads(
        &mut by_oid,
        references.local_branches().map_err(gix_err)?,
        &[],
    )?;
    let local_names: Vec<String> = by_oid.values().flatten().cloned().collect();
    let mut remote_at: HashMap<gix::ObjectId, Vec<String>> = HashMap::new();
    record_branch_heads(
        &mut remote_at,
        references.remote_branches().map_err(gix_err)?,
        &remotes,
    )?;
    for (oid, names) in remote_at {
        let entry = by_oid.entry(oid).or_default();
        for name in names {
            entry.push(super::remote_display_name(&name, &local_names));
        }
    }
    for names in by_oid.values_mut() {
        names.sort();
        names.dedup();
    }
    Ok(by_oid)
}

fn record_branch_heads<'repo, I, E>(
    by_oid: &mut HashMap<gix::ObjectId, Vec<String>>,
    iter: I,
    remotes: &[String],
) -> Result<(), GitError>
where
    I: IntoIterator<Item = Result<gix::Reference<'repo>, E>>,
    E: std::fmt::Display,
{
    for reference in iter {
        let mut reference = reference.map_err(gix_err)?;
        let Some(short) = listed_branch_name(&reference, remotes) else {
            continue;
        };
        if let Ok(id) = reference.peel_to_id() {
            by_oid.entry(id.detach()).or_default().push(short);
        }
    }
    Ok(())
}
