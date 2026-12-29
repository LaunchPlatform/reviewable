//! Passive CLI discovery. Only explicit user actions may launch a program.
use crate::Agent;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const SYSTEM: &[&str] = &[
    "/run/current-system/sw/bin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
    "/usr/bin",
];

/// Find a CLI without executing it or reading its configuration.
/// A PATH match is informational only and conveys no authority to run it.
#[must_use]
pub fn locate(agent: Agent, cancel: &AtomicBool) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find(
        agent,
        SYSTEM
            .iter()
            .map(PathBuf::from)
            .chain(std::env::split_paths(&path)),
        cancel,
    )
}

fn binary(agent: Agent) -> &'static str {
    match agent {
        Agent::Codex => "codex",
        Agent::GrokBuild => "grok",
    }
}

fn find(agent: Agent, dirs: impl Iterator<Item = PathBuf>, cancel: &AtomicBool) -> Option<PathBuf> {
    let name = binary(agent);
    for dir in dirs.filter(|dir| dir.is_absolute()).take(128) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let candidate = dir.join(name);
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Whether the path is a standard installation entry point. The worker must
/// still resolve symlinks and check permissions and checkout boundaries.
#[must_use]
pub fn system_entry(path: &Path) -> bool {
    SYSTEM
        .iter()
        .any(|dir| path.parent() == Some(Path::new(dir)))
}

fn launch(
    agent: Agent,
    path: &Path,
    repository: &Path,
    cancel: &AtomicBool,
) -> Result<crate::worker::Process, &'static str> {
    if !system_entry(path) || path.file_name().is_none_or(|file| file != binary(agent)) {
        return Err("Choose a trusted system installation.");
    }
    crate::worker::Process::launch(agent, path, repository, cancel)
}

/// Start an isolated browser login for this app window.
///
/// # Errors
/// Rejects unsupported entry points, accounts, billing or model lists.
pub fn sign_in(
    agent: Agent,
    path: &Path,
    repository: &Path,
    cancel: &AtomicBool,
) -> Result<crate::connection::Connection, &'static str> {
    let process = launch(agent, path, repository, cancel)?;
    crate::connection::Connection::start(process, cancel, |url| {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        webbrowser::open(url).map_err(|_| "Could not open the sign-in page.")
    })
}

/// Negotiate the local protocol and drop the process without logging in.
///
/// # Errors
/// Rejects unsupported entry points and malformed handshakes.
pub fn probe(
    agent: Agent,
    path: &Path,
    repository: &Path,
    cancel: &AtomicBool,
) -> Result<String, &'static str> {
    let process = launch(agent, path, repository, cancel)?;
    match agent {
        Agent::Codex => {
            crate::codex::Codex::probe(process, cancel)?;
            Ok(format!(
                "Codex App Server {} responded.",
                crate::codex::VERSION
            ))
        }
        Agent::GrokBuild => {
            crate::grok::probe(process, cancel)?;
            Ok("Grok Build responded over ACP v1.".into())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn arbitrary_paths_and_mismatched_names_cannot_trigger_login() {
        for path in ["/tmp/codex", "/usr/bin/grok", "/usr/bin/../bin/codex"] {
            let result = probe(
                Agent::Codex,
                Path::new(path),
                Path::new("/"),
                &AtomicBool::new(false),
            );
            assert_eq!(result, Err("Choose a trusted system installation."));
        }
    }

    #[test]
    fn nix_profile_links_are_discovered_without_running_them() {
        let temp = tempfile::tempdir().expect("profile");
        let profile = temp.path().join("bin");
        std::fs::create_dir(&profile).expect("bin");
        let file = temp.path().join("package");
        std::fs::write(&file, "fixture").expect("package");
        let cancel = AtomicBool::new(false);
        for (agent, name) in [(Agent::Codex, "codex"), (Agent::GrokBuild, "grok")] {
            let entry = profile.join(name);
            symlink(&file, &entry).expect("profile link");
            let search = || {
                find(
                    agent,
                    [PathBuf::from("."), profile.clone()].into_iter(),
                    &cancel,
                )
            };
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("mode");
            assert_eq!(search(), None);
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).expect("mode");
            assert_eq!(search(), Some(entry.clone()));
            assert!(!system_entry(&entry));
            assert!(system_entry(
                &Path::new("/run/current-system/sw/bin").join(name)
            ));
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(search(), None);
            cancel.store(false, Ordering::Relaxed);
        }
    }
}
