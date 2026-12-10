//! The system `git` binary. It runs only for a call gitoxide could not finish.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use reviewable_model::ObjectHash;

use super::ChangedFile;
use super::DiffRange;
use super::GitError;
use super::cli_output::parse_name_status_z;
use super::cli_output::with_numstat;
use super::fallback_default;
use super::indexable_text;
use super::unified::cap_diff;
use super::unified::identical_unified;

fn run(root: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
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
        .map_or_else(|| "signal".to_owned(), |code| code.to_string());
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(GitError::Failed {
        args: args.join(" "),
        code,
        stderr,
    })
}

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
    Ok(root.canonicalize().unwrap_or(root))
}

pub(super) fn branches(root: &Path) -> Result<Vec<String>, GitError> {
    let bytes = run(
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

pub(super) fn default_branch(root: &Path, branches: &[String]) -> String {
    if let Ok(bytes) = run(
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

pub(super) fn current_branch(root: &Path) -> Option<String> {
    let bytes = run(root, &["branch", "--show-current"]).ok()?;
    let name = String::from_utf8_lossy(&bytes).trim().to_owned();
    if name.is_empty() { None } else { Some(name) }
}

fn merge_base_exists(root: &Path, base: &str, review: &str) -> bool {
    run(root, &["merge-base", base, review]).is_ok()
}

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

pub(super) fn name_status(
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
    Ok((
        three_dot,
        with_numstat(parse_name_status_z(&status_bytes), &numstat_bytes),
    ))
}

pub(super) fn file_diff(
    root: &Path,
    base: &str,
    review: &str,
    path: &str,
    range: DiffRange,
    context: u32,
) -> Result<String, GitError> {
    let spec = match range {
        DiffRange::ThreeDot => format!("{base}...{review}"),
        DiffRange::TwoDot => format!("{base}..{review}"),
    };
    let unified = format!("--unified={context}");
    let bytes = run(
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
    let old_rev = match range {
        DiffRange::ThreeDot => merge_base(root, base, review)?.unwrap_or_else(|| base.to_owned()),
        DiffRange::TwoDot => base.to_owned(),
    };
    let new_text = show_raw(root, review, path).unwrap_or_default();
    let old_text = show_raw(root, &old_rev, path).unwrap_or_default();
    if new_text == old_text && !new_text.is_empty() && !new_text.contains('\0') {
        return Ok(identical_unified(&new_text));
    }
    Ok(cap_diff(text))
}

pub(super) fn blob_text(root: &Path, rev: &str, path: &str) -> Result<Option<String>, GitError> {
    match show_raw(root, rev, path) {
        Some(text) => Ok(indexable_text(text.into_bytes())),
        None => match run(root, &["rev-parse", "--verify", rev]) {
            Err(GitError::Spawn(err)) => Err(GitError::Spawn(err)),
            _ => Ok(None),
        },
    }
}

fn show_raw(root: &Path, rev: &str, path: &str) -> Option<String> {
    let spec = format!("{rev}:{path}");
    let bytes = run(root, &["show", "--no-color", "--format=", spec.as_str()]).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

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
