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

/// Temporary diagnostic. Neither action creates a saved model or accepts code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Check {
    /// Negotiate the local protocol only.
    Protocol,
    /// Start a fresh sign-in and check available usage.
    Account,
}

/// Run on a dedicated worker after the user confirms a trusted installation.
/// Returns a display-safe status without account identifiers or login links.
///
/// # Errors
/// Rejects unsupported paths, invalid protocol responses and account failures.
pub fn check(
    agent: Agent,
    path: &Path,
    repository: &Path,
    action: Check,
    cancel: &AtomicBool,
) -> Result<String, &'static str> {
    use crate::{Session, codex::Codex, grok, worker::Process};
    let name = binary(agent);
    if !system_entry(path) || path.file_name().is_none_or(|file| file != name) {
        return Err("Choose a trusted system installation.");
    }
    let process = Process::launch(agent, path, repository, cancel)?;
    let open = |url: &str| {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        webbrowser::open(url).map_err(|_| "Could not open the sign-in page.")
    };
    match agent {
        Agent::Codex => {
            let mut client = Codex::probe(process, cancel)?;
            if action == Check::Protocol {
                return Ok(format!(
                    "Codex App Server {} responded.",
                    crate::codex::VERSION
                ));
            }
            client.login(cancel, open)?;
            let capabilities = client.discover(cancel)?;
            let percent = client.used_percent().ok_or("Codex did not report usage.")?;
            Ok(format!(
                "ChatGPT reported {} models and {percent}% primary usage.",
                capabilities.models.len()
            ))
        }
        Agent::GrokBuild if action == Check::Protocol => {
            grok::probe(process, cancel)?;
            Ok("Grok Build responded over ACP v1.".into())
        }
        Agent::GrokBuild => {
            let used = grok::check_account(process, cancel, open)?;
            Ok(format!(
                "Grok reported {used:.1}% of included credits used."
            ))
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
            let result = check(
                Agent::Codex,
                Path::new(path),
                Path::new("/"),
                Check::Account,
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
