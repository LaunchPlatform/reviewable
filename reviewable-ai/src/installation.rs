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
            .chain(profiles())
            .chain(std::env::split_paths(&path)),
        cancel,
    )
}

fn profiles() -> impl Iterator<Item = PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::home_dir() {
        dirs.push(home.join(".nix-profile/bin"));
        dirs.push(home.join(".local/state/nix/profiles/profile/bin"));
    }
    if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
        dirs.push(PathBuf::from(state).join("nix/profiles/profile/bin"));
    }
    if let Some(user) = std::env::var_os("USER").filter(|u| Path::new(u).file_name() == Some(u)) {
        dirs.push(Path::new("/etc/profiles/per-user").join(&user).join("bin"));
        dirs.push(
            Path::new("/nix/var/nix/profiles/per-user")
                .join(user)
                .join("profile/bin"),
        );
    }
    dirs.into_iter().filter(|p| p.is_absolute())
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

fn system_entry(path: &Path) -> bool {
    SYSTEM
        .iter()
        .any(|dir| path.parent() == Some(Path::new(dir)))
}

fn standard(
    agent: Agent,
    path: &Path,
    target: &Path,
    mut profiles: impl Iterator<Item = PathBuf>,
) -> bool {
    path.file_name().is_some_and(|file| file == binary(agent))
        && (system_entry(path)
            || (profiles.any(|dir| path.parent() == Some(dir.as_path()))
                && target.starts_with("/nix/store")
                && target.ends_with(Path::new("bin").join(binary(agent)))))
}

/// One window's choice of an executable. Approval never applies to another
/// provider, a retargeted symlink or a replacement file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    agent: Agent,
    entry: PathBuf,
    target: PathBuf,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    approved: bool,
}

impl Installation {
    /// Inspect a candidate on a worker without executing it.
    ///
    /// # Errors
    /// Rejects unsafe permissions, checkout paths and non-executable files.
    pub fn inspect(agent: Agent, entry: PathBuf, repository: &Path) -> Result<Self, &'static str> {
        let root = repository
            .canonicalize()
            .map_err(|_| "Open a checkout first.")?;
        if !entry.is_absolute() || !executable(&entry) {
            return Err("Enter an absolute path to an executable file.");
        }
        let target = crate::worker::resolve(&entry, &root).map_err(
            |_| "Choose a CLI outside the checkout with secure file and directory permissions.",
        )?;
        if [&entry, &target]
            .iter()
            .any(|p| p.to_str().is_none_or(|s| s.chars().any(char::is_control)))
        {
            return Err("Choose a readable CLI path without control characters.");
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            let meta = target
                .metadata()
                .map_err(|_| "Check the installation again.")?;
            (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
        };
        let approved = standard(agent, &entry, &target, profiles());
        Ok(Self {
            agent,
            entry,
            target,
            #[cfg(unix)]
            identity,
            approved,
        })
    }

    /// Original absolute path.
    #[must_use]
    pub fn entry(&self) -> &Path {
        &self.entry
    }
    /// Resolved file to display before approval.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }
    /// Whether this installation can proceed to a protocol check.
    #[must_use]
    pub fn approved(&self) -> bool {
        self.approved
    }
    /// Record an explicit approval of this inspected file for the current window.
    pub fn approve(&mut self) {
        self.approved = true;
    }

    pub(crate) fn launch(
        &self,
        repository: &Path,
        cancel: &AtomicBool,
    ) -> Result<crate::worker::Process, &'static str> {
        if !self.approved {
            return Err("Approve this CLI before running it.");
        }
        crate::worker::Process::launch_checked(
            self.agent,
            &self.target,
            repository,
            cancel,
            |binary| {
                let mut current = Self::inspect(self.agent, self.entry.clone(), repository)?;
                current.approve();
                if binary != self.target || &current != self {
                    return Err("CLI changed. Check the installation again.");
                }
                Ok(())
            },
        )
    }
}

/// Start an isolated browser login for this app window.
///
/// # Errors
/// Rejects unsupported entry points, accounts, billing or model lists.
pub fn sign_in(
    installation: &Installation,
    repository: &Path,
    cancel: &AtomicBool,
) -> Result<crate::connection::Connection, &'static str> {
    let process = installation.launch(repository, cancel)?;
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
    installation: &Installation,
    repository: &Path,
    cancel: &AtomicBool,
) -> Result<String, &'static str> {
    let process = installation.launch(repository, cancel)?;
    match installation.agent {
        Agent::Codex => {
            let client = crate::codex::Codex::probe(process, cancel)?;
            Ok(match client.version() {
                Some(version) => format!("Codex App Server {version} responded."),
                None => "Codex App Server responded.".to_owned(),
            })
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
            assert!(!standard(
                Agent::Codex,
                Path::new(path),
                Path::new("/nix/store/pkg/bin/codex"),
                profiles()
            ));
        }
    }

    #[test]
    fn only_recognized_profiles_with_matching_store_targets_skip_approval() {
        let dir = Path::new("/home/demo/.nix-profile/bin");
        for agent in [Agent::Codex, Agent::GrokBuild] {
            let entry = dir.join(binary(agent));
            let store = Path::new("/nix/store/hash-cli/bin").join(binary(agent));
            let known = || std::iter::once(dir.to_owned());
            assert!(standard(agent, &entry, &store, known()));
            assert!(!standard(agent, &entry, &store, std::iter::empty()));
            assert!(!standard(
                agent,
                &entry,
                Path::new("/tmp/bin/codex"),
                known()
            ));
            assert!(!standard(
                agent,
                &entry,
                Path::new("/nix/store/hash/bin/other"),
                known()
            ));
        }
    }

    #[test]
    fn external_hard_links_to_checkout_programs_cannot_be_approved() {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let file = repo.join("cli");
        std::fs::write(&file, "#!/bin/sh\nexit 0").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = dir.path().join("custom");
        std::fs::hard_link(&file, &link).unwrap();
        for agent in [Agent::Codex, Agent::GrokBuild] {
            assert!(Installation::inspect(agent, link.clone(), &repo).is_err());
        }
    }

    #[test]
    fn approval_does_not_follow_replaced_files_or_symlinks_or_cross_checkout_boundaries() {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let target = dir.path().join("tool");
        let link = dir.path().join("custom");
        let replacement = dir.path().join("replacement");
        for path in [&target, &replacement] {
            std::fs::write(path, "#!/bin/sh\nexit 0").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        symlink(&target, &link).unwrap();
        let inspect = || Installation::inspect(Agent::Codex, link.clone(), &repo);
        let cancel = AtomicBool::new(false);
        let mut cli = inspect().unwrap();
        assert_eq!(cli.target(), target.canonicalize().unwrap());
        assert_eq!(
            probe(&cli, &repo, &cancel),
            Err("Approve this CLI before running it.")
        );
        cli.approve();
        assert!(cli.launch(dir.path(), &cancel).is_err());
        let changed = Err("CLI changed. Check the installation again.");
        std::fs::remove_file(&link).unwrap();
        symlink(&replacement, &link).unwrap();
        assert_eq!(probe(&cli, &repo, &cancel), changed);
        let mut cli = inspect().unwrap();
        cli.approve();
        std::fs::rename(&target, &replacement).unwrap();
        assert_eq!(probe(&cli, &repo, &cancel), changed);
        std::fs::rename(&replacement, repo.join("tool")).unwrap();
        symlink(repo.join("tool"), &replacement).unwrap();
        assert!(inspect().is_err());
        assert!(cli.launch(&repo, &cancel).is_err());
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
