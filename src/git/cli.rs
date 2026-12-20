//! System Git for explicit sync actions. Read-only CLI implementations are test oracles only.

#[cfg(test)]
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

#[cfg(test)]
use reviewable_model::ObjectHash;

#[cfg(test)]
use super::ChangedFile;
#[cfg(test)]
use super::CommitPage;
#[cfg(test)]
use super::CommitSummary;
#[cfg(test)]
use super::DiffRange;
#[cfg(test)]
use super::EMPTY_TREE_SHA1;
#[cfg(test)]
use super::EMPTY_TREE_SHA256;
use super::GitError;
#[cfg(test)]
use super::cli_output::parse_name_status_z;
#[cfg(test)]
use super::cli_output::with_numstat;
#[cfg(test)]
use super::commit_subject;
#[cfg(test)]
use super::fallback_default;
#[cfg(test)]
use super::is_empty_tree;
use super::read::configured_label;
use super::read::tracking_refspec;
use super::read::tracking_tip;
#[cfg(test)]
use super::short_oid;
#[cfg(test)]
use super::unified::cap_diff;
#[cfg(test)]
use super::unified::identical_unified;

// Once an explicit checkout switch starts, let Git finish the mutation.
fn run(root: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .map_err(|err| GitError::Spawn(err.to_string()))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let code = output
        .status
        .code()
        .map_or_else(|| "signal".to_owned(), |code| code.to_string());
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(GitError::Failed {
        args: args.join(" "),
        code,
        stderr,
    })
}

#[cfg(test)]
pub(super) fn toplevel(path: &Path) -> Result<PathBuf, GitError> {
    let bytes = match run(path, &["rev-parse", "--show-toplevel"]) {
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
    // canonicalize on Windows is `\\?\C:\...`. The window shows a normal path.
    Ok(crate::paths::strip_verbatim_prefix(
        &root.canonicalize().unwrap_or(root),
    ))
}

#[cfg(test)]
pub(super) fn branches(root: &Path) -> Result<Vec<String>, GitError> {
    Ok(catalog(root)?.names)
}

#[cfg(test)]
pub(super) fn catalog(root: &Path) -> Result<super::BranchCatalog, GitError> {
    let hosts = remote_hosts(root);
    let (local, remote) = local_and_remote(root)?;
    let remote = remote
        .into_iter()
        .map(|short| {
            let host = super::host_for_remote_branch(&short, &hosts).to_owned();
            (short, host)
        })
        .collect();
    Ok(super::assemble_catalog(local, remote))
}

#[cfg(test)]
fn remote_hosts(root: &Path) -> Vec<(String, String)> {
    let Ok(bytes) = run(root, &["remote", "-v"]) else {
        return Vec::new();
    };
    let mut fetch = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let name = name.trim();
        let rest = rest.trim();
        let Some((url, kind)) = rest.rsplit_once(' ') else {
            continue;
        };
        // The icon follows the fetch URL. A push-only remote has no fetch host.
        if name.is_empty() || kind != "(fetch)" {
            continue;
        }
        if fetch.iter().any(|(known, _)| known == name) {
            continue;
        }
        fetch.push((name.to_owned(), super::url_host(url.trim())));
    }
    fetch
}

#[cfg(test)]
fn local_and_remote(root: &Path) -> Result<(Vec<String>, Vec<String>), GitError> {
    let remotes = configured_remotes(root);
    let bytes = run(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let full = line.trim();
        let Some(name) = super::branch_from_ref(full, &remotes) else {
            continue;
        };
        if full.starts_with("refs/heads/") {
            local.push(name.to_owned());
        } else {
            remote.push(name.to_owned());
        }
    }
    Ok((local, remote))
}

#[cfg(test)]
fn configured_remotes(root: &Path) -> Vec<String> {
    let Ok(bytes) = run(root, &["remote"]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(test)]
pub(super) fn default_branch(root: &Path, branches: &[String]) -> String {
    if let Ok(bytes) = run(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) {
        let name = String::from_utf8_lossy(&bytes);
        if let Some(chosen) = super::preferred_default(branches, &name) {
            return chosen;
        }
    }
    let local = local_and_remote(root)
        .map(|(local, _)| local)
        .unwrap_or_default();
    fallback_default(&local, branches)
}

#[cfg(test)]
pub(super) fn current_branch(root: &Path) -> Option<String> {
    let bytes = run(root, &["branch", "--show-current"]).ok()?;
    let name = String::from_utf8_lossy(&bytes).trim().to_owned();
    if name.is_empty() { None } else { Some(name) }
}

#[cfg(test)]
fn merge_base_exists(root: &Path, base: &str, review: &str) -> bool {
    run(root, &["merge-base", base, review]).is_ok()
}

#[cfg(test)]
pub(super) fn merge_base(
    root: &Path,
    base: &str,
    review: &str,
) -> Result<Option<String>, GitError> {
    match run(root, &["merge-base", base, review]) {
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

#[cfg(test)]
fn empty_tree_for(root: &Path) -> &'static str {
    match object_hash(root) {
        Ok(ObjectHash::Sha256) => EMPTY_TREE_SHA256,
        _ => EMPTY_TREE_SHA1,
    }
}

#[cfg(test)]
pub(super) fn name_status(
    root: &Path,
    base: &str,
    review: &str,
    range: DiffRange,
) -> Result<(bool, Vec<ChangedFile>), GitError> {
    let resolved_base = if range == DiffRange::TwoDot && is_empty_tree(base) {
        empty_tree_for(root)
    } else {
        base
    };
    let three_dot = match range {
        DiffRange::ThreeDot => merge_base_exists(root, resolved_base, review),
        DiffRange::TwoDot => false,
    };
    let spec = if three_dot {
        format!("{resolved_base}...{review}")
    } else {
        format!("{resolved_base}..{review}")
    };
    let status_bytes = run(
        root,
        &[
            "diff",
            "-z",
            "--name-status",
            "--find-renames",
            spec.as_str(),
        ],
    )?;
    let numstat_bytes = run(
        root,
        &["diff", "-z", "--numstat", "--find-renames", spec.as_str()],
    )?;
    let mut files = with_numstat(parse_name_status_z(&status_bytes), &numstat_bytes);
    // With no context, each @@ section represents one navigation stop.
    // Use the same ordering and rename detection as the name-status list.
    let patch = run(
        root,
        &[
            "diff",
            "--no-color",
            "--no-textconv",
            "--no-ext-diff",
            "--find-renames",
            "--unified=0",
            "--inter-hunk-context=0",
            spec.as_str(),
        ],
    )?;
    let mut iter = files.iter_mut();
    let mut current = None;
    for line in patch.split(|&b| b == b'\n') {
        if line.starts_with(b"diff --git ") {
            current = iter.next();
        } else if let Some(file) = current.as_deref_mut() {
            if line.starts_with(b"@@ ") {
                file.hunk_count += 1;
            } else if line == b"similarity index 100%" || line.starts_with(b"old mode ") {
                // The viewer shows an unchanged text file as one context section.
                file.hunk_count = 1;
            } else if line.starts_with(b"index ") {
                file.hunk_count = 0;
            }
        }
    }
    Ok((three_dot, files))
}

#[cfg(test)]
pub(super) fn file_diff(
    root: &Path,
    base: &str,
    review: &str,
    paths: super::DiffPaths<'_>,
    range: DiffRange,
    context: u32,
) -> Result<String, GitError> {
    let resolved_base = if range == DiffRange::TwoDot && is_empty_tree(base) {
        empty_tree_for(root)
    } else {
        base
    };
    let path = paths.current;
    if paths.before != path {
        // Pathspec filtering can hide one half of a rename. Read both blobs
        // explicitly, even for a pure rename with no text changes.
        let old_rev = match range {
            DiffRange::ThreeDot => merge_base(root, resolved_base, review)?.ok_or_else(|| {
                GitError::Message("Missing merge base for renamed file.".to_owned())
            })?,
            DiffRange::TwoDot => resolved_base.to_owned(),
        };
        let old = run(
            root,
            &["cat-file", "blob", &format!("{old_rev}:{}", paths.before)],
        )?;
        let new = run(root, &["cat-file", "blob", &format!("{review}:{path}")])?;
        return super::unified::diff_sides(Some(&old), Some(&new), context);
    }
    let spec = match range {
        DiffRange::ThreeDot => format!("{resolved_base}...{review}"),
        DiffRange::TwoDot => format!("{resolved_base}..{review}"),
    };
    let unified = format!("--unified={context}");
    let bytes = run(
        root,
        &[
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-textconv",
            "--no-ext-diff",
            unified.as_str(),
            spec.as_str(),
            "--",
            path,
        ],
    )?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // A mode-only change has a nonempty header but no hunk. Display
    // context only after verifying that the pinned blobs are identical.
    if text.lines().any(|line| {
        line.starts_with("@@ ") || line.starts_with("Binary files ") || line == "GIT binary patch"
    }) {
        return Ok(cap_diff(text));
    }
    let old_rev = match range {
        DiffRange::ThreeDot => {
            merge_base(root, resolved_base, review)?.unwrap_or_else(|| resolved_base.to_owned())
        }
        DiffRange::TwoDot => resolved_base.to_owned(),
    };
    if !is_empty_tree(&old_rev)
        && let Ok(old) = run(root, &["cat-file", "blob", &format!("{old_rev}:{path}")])
        && !old.contains(&0)
        && let Ok(new) = run(root, &["cat-file", "blob", &format!("{review}:{path}")])
        && old == new
    {
        return Ok(identical_unified(&String::from_utf8_lossy(&new)));
    }
    Ok(cap_diff(text))
}

#[cfg(test)]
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

#[cfg(test)]
pub(super) fn visit_revision_files(
    root: &Path,
    rev: &str,
    skip_dir: fn(&str) -> bool,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&str, u64) -> bool,
) -> Result<(), GitError> {
    let bytes = run_cancellable(root, &["ls-tree", "-r", "-l", "-z", rev], cancel)?;
    for record in bytes.split(|byte| *byte == 0) {
        if cancel.load(Ordering::Relaxed) {
            return Err(GitError::Cancelled);
        }
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        let Ok(header) = std::str::from_utf8(&record[..tab]) else {
            continue;
        };
        let mut fields = header.split_ascii_whitespace();
        if !matches!(fields.next(), Some("100644" | "100755")) {
            continue;
        }
        let Some(size) = fields.next_back().and_then(|size| size.parse::<u64>().ok()) else {
            return Err(GitError::Message(
                "Could not determine Git blob size".to_owned(),
            ));
        };
        let Ok(path) = std::str::from_utf8(&record[tab + 1..]) else {
            continue;
        };
        let mut parts = path.split('/');
        parts.next_back();
        if parts.all(|dir| !skip_dir(dir)) && !visit(path, size) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn blob_text(root: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    let spec = format!("{rev}:{path}");
    let Ok(size) = run(root, &["cat-file", "-s", &spec]) else {
        run(root, &["rev-parse", "--verify", rev])?;
        return Ok(None);
    };
    if String::from_utf8_lossy(&size)
        .trim()
        .parse::<u64>()
        .unwrap_or(u64::MAX)
        > crate::git::document::LIMIT
    {
        return Ok(None);
    }
    Ok(super::raw_indexable_text(run(
        root,
        &["cat-file", "blob", &spec],
    )?))
}

#[cfg(test)]
pub(super) fn object_hash(root: &Path) -> Result<ObjectHash, GitError> {
    let bytes = run(root, &["rev-parse", "--show-object-format"])?;
    match String::from_utf8_lossy(&bytes).trim() {
        "sha1" => Ok(ObjectHash::Sha1),
        "sha256" => Ok(ObjectHash::Sha256),
        other => Err(GitError::Message(format!(
            "unknown object format {other:?}"
        ))),
    }
}

#[cfg(test)]
pub(super) fn commits(root: &Path, rev: &str, limit: usize) -> Result<CommitPage, GitError> {
    let branch_heads = commit_branch_names(root)?;
    commits_page(root, rev, 0, limit, &branch_heads)
}

#[cfg(test)]
pub(super) fn stream_commits(
    root: &Path,
    rev: &str,
    initial_limit: usize,
    req_rx: &std::sync::mpsc::Receiver<usize>,
    page_tx: &std::sync::mpsc::Sender<Result<CommitPage, GitError>>,
    cancel: &std::sync::atomic::AtomicBool,
    on_page: &(impl Fn() + ?Sized),
) {
    let is_cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
    if is_cancelled() {
        return;
    }
    let branch_heads = match commit_branch_names(root) {
        Ok(heads) => heads,
        Err(err) => {
            if !is_cancelled() {
                let _ = page_tx.send(Err(err));
                on_page();
            }
            return;
        }
    };
    if is_cancelled() {
        return;
    }
    let mut offset = 0usize;
    let first = commits_page(root, rev, offset, initial_limit, &branch_heads);
    if is_cancelled() {
        return;
    }
    let more = match &first {
        Ok(page) => {
            offset = offset.saturating_add(page.commits.len());
            page.has_more
        }
        Err(_) => false,
    };
    let sent = page_tx.send(first).is_ok();
    on_page();
    if !sent || !more {
        return;
    }
    while let Ok(limit) = req_rx.recv() {
        if is_cancelled() {
            break;
        }
        let next = commits_page(root, rev, offset, limit, &branch_heads);
        if is_cancelled() {
            break;
        }
        let more = match &next {
            Ok(page) => {
                offset = offset.saturating_add(page.commits.len());
                page.has_more
            }
            Err(_) => false,
        };
        let sent = page_tx.send(next).is_ok();
        on_page();
        if !sent || !more {
            break;
        }
    }
}

#[cfg(test)]
fn commits_page(
    root: &Path,
    rev: &str,
    skip: usize,
    limit: usize,
    branch_heads: &HashMap<String, Vec<String>>,
) -> Result<CommitPage, GitError> {
    let skip_arg = format!("--skip={skip}");
    let max_count = format!("--max-count={}", limit.saturating_add(1));
    let bytes = run(
        root,
        &[
            "log",
            "--date-order",
            skip_arg.as_str(),
            max_count.as_str(),
            "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1e",
            rev,
            "--",
        ],
    )?;
    let text = String::from_utf8_lossy(&bytes);
    let mut commits = Vec::with_capacity(limit.min(256));
    let mut has_more = false;
    for record in text.split('\x1e') {
        let record = record.trim_matches(['\n', '\r']);
        if record.is_empty() {
            continue;
        }
        if commits.len() >= limit {
            has_more = true;
            break;
        }
        let mut fields = record.splitn(5, '\x1f');
        let Some(oid) = fields.next().map(str::trim).filter(|oid| !oid.is_empty()) else {
            continue;
        };
        let parents_raw = fields.next().unwrap_or("");
        let author = fields.next().unwrap_or("").trim().to_owned();
        let time_secs = fields
            .next()
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .unwrap_or(0);
        let subject = commit_subject(fields.next().unwrap_or(""));
        let parents = parents_raw
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect();
        let branches = branch_heads.get(oid).cloned().unwrap_or_default();
        commits.push(CommitSummary {
            oid: oid.to_owned(),
            short_oid: short_oid(oid).to_owned(),
            subject,
            author,
            time_secs,
            parents,
            branches,
        });
    }
    Ok(CommitPage { commits, has_more })
}

#[cfg(test)]
fn commit_branch_names(root: &Path) -> Result<HashMap<String, Vec<String>>, GitError> {
    let remotes = configured_remotes(root);
    let bytes = run(
        root,
        &[
            "for-each-ref",
            "--format=%(objectname)\t%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut by_oid: HashMap<String, Vec<String>> = HashMap::new();
    let mut remote_at: HashMap<String, Vec<String>> = HashMap::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        let Some((oid, full)) = line.split_once('\t') else {
            continue;
        };
        let oid = oid.trim();
        let full = full.trim();
        let Some(name) = super::branch_from_ref(full, &remotes) else {
            continue;
        };
        if oid.is_empty() {
            continue;
        }
        if full.starts_with("refs/heads/") {
            by_oid
                .entry(oid.to_owned())
                .or_default()
                .push(name.to_owned());
        } else {
            remote_at
                .entry(oid.to_owned())
                .or_default()
                .push(name.to_owned());
        }
    }
    let local_names: Vec<String> = by_oid.values().flatten().cloned().collect();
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

pub(super) fn remote_names(root: &Path, cancel: &AtomicBool) -> Result<Vec<String>, GitError> {
    let bytes = run_cancellable(root, &["remote"], cancel)?;
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

pub(super) fn fetch_remote(root: &Path, name: &str, cancel: &AtomicBool) -> Result<(), GitError> {
    // Fetch the URL, not the remote name. A configured
    // `remote.<name>.fetch` can map into `refs/heads/`, and `git fetch <name>`
    // still honors that mapping. The explicit destination below is the only
    // refspec this command applies. `--no-prune` keeps a stale remote-tracking
    // ref when `fetch.prune` is set.
    let url = remote_fetch_url(root, name, cancel)?;
    let spec = tracking_refspec(name);
    run_cancellable(
        root,
        &[
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--end-of-options",
            url.as_str(),
            spec.as_str(),
        ],
        cancel,
    )
    .map_err(|err| redact_fetch_args(err, name))?;
    Ok(())
}

pub(super) fn upstream_setup(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<super::read::UpstreamSetup, GitError> {
    let branch_bytes = run_cancellable(root, &["branch", "--show-current"], cancel)?;
    let Some(branch) = display_ref(&String::from_utf8_lossy(&branch_bytes)) else {
        return Ok(super::read::UpstreamSetup::Detached);
    };
    // The key is one argument after `--`, so `feature+wip` is a config lookup, not a flag.
    let remote_key = format!("branch.{branch}.remote");
    let merge_key = format!("branch.{branch}.merge");
    let Some(remote) = config_value(root, &remote_key, cancel)? else {
        return Ok(super::read::UpstreamSetup::Untracked { branch });
    };
    let Some(merge) = config_value(root, &merge_key, cancel)? else {
        return Ok(super::read::UpstreamSetup::Untracked { branch });
    };
    let Some(tip) = tracking_tip(&remote, &merge) else {
        return Ok(super::read::UpstreamSetup::Unmapped {
            branch,
            upstream: configured_label(&merge),
        });
    };
    Ok(super::read::UpstreamSetup::Ready {
        remote,
        full: tip.full,
        display: tip.display,
    })
}

/// Fast-forward `HEAD` to `tracking`. This build of gitoxide cannot update the worktree.
///
/// `Ok(true)` means the branch moved. `Ok(false)` means it was already at `tracking`.
pub(super) fn fast_forward(
    root: &Path,
    tracking: &str,
    cancel: &AtomicBool,
) -> Result<bool, GitError> {
    let before = rev_parse(root, "HEAD", cancel)?;
    run_cancellable(
        root,
        &[
            "merge",
            "--ff-only",
            "--no-edit",
            "--end-of-options",
            tracking,
        ],
        cancel,
    )?;
    let after = rev_parse(root, "HEAD", cancel)?;
    Ok(before != after)
}

fn rev_parse(root: &Path, spec: &str, cancel: &AtomicBool) -> Result<String, GitError> {
    let bytes = run_cancellable(
        root,
        &["rev-parse", "--verify", "--end-of-options", spec],
        cancel,
    )?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

fn config_value(root: &Path, key: &str, cancel: &AtomicBool) -> Result<Option<String>, GitError> {
    match run_cancellable(root, &["config", "--get", "--", key], cancel) {
        Ok(bytes) => Ok(display_ref(&String::from_utf8_lossy(&bytes))),
        Err(GitError::Cancelled) => Err(GitError::Cancelled),
        Err(GitError::Failed { code, .. }) if code == "1" => Ok(None),
        Err(err) => Err(err),
    }
}

fn remote_fetch_url(root: &Path, name: &str, cancel: &AtomicBool) -> Result<String, GitError> {
    let bytes = run_cancellable(root, &["remote", "get-url", name], cancel)?;
    let url = String::from_utf8_lossy(&bytes).trim().to_owned();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_control) {
        return Err(GitError::Message(format!(
            "Refusing to fetch {name}: its URL cannot be passed safely."
        )));
    }
    Ok(url)
}

fn redact_fetch_args(err: GitError, remote: &str) -> GitError {
    match err {
        GitError::Failed { code, stderr, .. } => GitError::Failed {
            args: format!("fetch {remote}"),
            code,
            stderr,
        },
        other => other,
    }
}

fn display_ref(text: &str) -> Option<String> {
    let name = text.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        None
    } else {
        Some(name.to_owned())
    }
}

/// Run `git` and kill it when `cancel` is set. Stdout and stderr are drained so a
/// chatty fetch cannot fill the pipe and stall.
pub(super) fn run_cancellable(
    root: &Path,
    args: &[&str],
    cancel: &AtomicBool,
) -> Result<Vec<u8>, GitError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Cancelled);
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GCM_INTERACTIVE", "Never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| GitError::Spawn(err.to_string()))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_thread = thread::spawn(move || drain_pipe(stdout, PipeCap::Complete));
    let stderr_thread = thread::spawn(move || drain_pipe(stderr, PipeCap::Prefix));
    // Local blob lookups usually finish in a few milliseconds. Avoid
    // charging the network operation polling delay for every fallback read.
    let interval = if args.first() == Some(&"cat-file") {
        2
    } else {
        30
    };
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            return Err(GitError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(interval)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(GitError::Spawn(err.to_string()));
            }
        }
    };
    let output = match stdout_thread.join() {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(err)) => return Err(GitError::Message(err)),
        Err(_) => Vec::new(),
    };
    let err_text = match stderr_thread.join() {
        Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).trim().to_owned(),
        _ => String::new(),
    };
    if status.success() {
        return Ok(output);
    }
    let code = status
        .code()
        .map_or_else(|| "signal".to_owned(), |code| code.to_string());
    Err(GitError::Failed {
        args: args.join(" "),
        code,
        stderr: err_text,
    })
}

/// How much of a pipe is the command's result.
#[derive(Clone, Copy)]
enum PipeCap {
    /// Stdout is parsed (`git remote`, `rev-parse`, `config`). A cut list would skip remotes.
    Complete,
    /// Stderr is only an error message. Extra bytes are drained so the pipe cannot fill.
    Prefix,
}

fn drain_pipe(pipe: Option<impl Read>, cap: PipeCap) -> Result<Vec<u8>, String> {
    let Some(mut pipe) = pipe else {
        return Ok(Vec::new());
    };
    let limit = match cap {
        PipeCap::Complete => 8 * 1024 * 1024,
        PipeCap::Prefix => 8 * 1024,
    };
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(buf),
            Ok(read) => match cap {
                PipeCap::Complete => {
                    if buf.len().saturating_add(read) > limit {
                        return Err(format!("git output exceeded {limit} bytes."));
                    }
                    buf.extend_from_slice(&chunk[..read]);
                }
                PipeCap::Prefix => {
                    if buf.len() < limit {
                        let room = limit - buf.len();
                        buf.extend_from_slice(&chunk[..read.min(room)]);
                    }
                }
            },
            Err(err) => return Err(err.to_string()),
        }
    }
}

// gitoxide cannot switch an existing checkout with Git's worktree protections.
pub(crate) fn switch_clean(
    root: &Path,
    source: &str,
    head: &str,
    default: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let status = run_cancellable(
        root,
        &[
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ],
        cancel,
    )
    .map_err(|_| "Could not check for local changes. Switch manually and retry local cleanup.")?;
    let status = String::from_utf8_lossy(&status);
    if !status
        .lines()
        .any(|line| line.strip_prefix("# branch.head ") == Some(source))
        || !status
            .lines()
            .any(|line| line.strip_prefix("# branch.oid ") == Some(head))
    {
        return Err(
            "The checkout changed. Check the current branch and retry local cleanup.".into(),
        );
    }
    if status.lines().any(|line| !line.starts_with("# ")) {
        return Err(
            "Local changes prevent switching. Commit or stash your changes and retry.".into(),
        );
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Branch switch cancelled.".into());
    }
    run(
        root,
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "switch",
            "--no-guess",
            "--no-overwrite-ignore",
            "--no-recurse-submodules",
            "--",
            default,
        ],
    )
    .map(|_| ())
    .map_err(|err| format!("Could not switch to {default}. {err}"))
}
