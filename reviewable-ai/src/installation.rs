//! Passive CLI discovery. Only approved programs may run.
use crate::{CliProvider, platform};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

mod checkout;
pub use checkout::Checkout;
mod preferences;
pub(crate) use preferences::login::Login;
pub use preferences::login::SavedLogin;
pub use preferences::{discover, forget, remember};

/// Whether this target supports isolated CLI provider sessions.
pub const SUPPORTED: bool = cfg!(any(unix, windows));

/// Desktop applications may inherit a minimal PATH. These are search hints
/// only. Every candidate goes through the same inspection and approval.
fn fallback_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::home_dir();
    if let Some(home) = &home {
        dirs.extend([".local/bin", "bin", ".cargo/bin"].map(|p| home.join(p)));
    }
    platform::extend_fallback_dirs(&mut dirs, home.as_deref());
    dirs
}

fn binary(provider: CliProvider) -> &'static str {
    match provider {
        CliProvider::Codex => "codex",
        CliProvider::GrokBuild => "grok",
    }
}

fn find(
    provider: CliProvider,
    repository: &Checkout,
    path: &std::ffi::OsStr,
    fallback: Vec<PathBuf>,
    cancel: &AtomicBool,
) -> Result<Installation, &'static str> {
    let search = std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .take(128)
        .chain(fallback);
    let mut reason = "CLI not found. Enter a custom path or see the installation guide.";
    for dir in search.flat_map(|dir| platform::search_dirs(provider, dir)) {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let entry = dir
            .join(binary(provider))
            .with_extension(std::env::consts::EXE_EXTENSION);
        if platform::executable(&entry) {
            match Installation::inspect(provider, entry, repository) {
                Ok(cli) => return Ok(cli),
                Err(error) => reason = error,
            }
        }
    }
    Err(reason)
}

/// One window's choice of an executable. Approval never applies to another
/// provider, a retargeted symlink or a replacement file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    provider: CliProvider,
    entry: PathBuf,
    target: PathBuf,
    identity: platform::Identity,
    approved: bool,
}

impl Installation {
    /// Inspect a candidate on a worker without executing it.
    ///
    /// # Errors
    /// Rejects unsafe permissions, checkout paths and non-executable files.
    pub fn inspect(
        provider: CliProvider,
        entry: PathBuf,
        repository: &Checkout,
    ) -> Result<Self, &'static str> {
        if !entry.is_absolute() || !platform::executable(&entry) {
            return Err("Enter an absolute path to an executable file.");
        }
        let target = crate::worker::resolve(&entry, repository).map_err(
            |_| "Choose a CLI outside the checkout with secure file and directory permissions.",
        )?;
        if [&entry, &target]
            .iter()
            .any(|p| p.to_str().is_none_or(|s| s.chars().any(char::is_control)))
        {
            return Err("Choose a readable CLI path without control characters.");
        }
        let identity = platform::identity(&target).map_err(|_| "Check the installation again.")?;
        Ok(Self {
            provider,
            entry,
            target,
            identity,
            approved: false,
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
        repository: &Checkout,
        cancel: &AtomicBool,
    ) -> Result<crate::worker::Process, &'static str> {
        self.launch_with_auth(repository, cancel, None)
    }

    fn launch_with_auth(
        &self,
        repository: &Checkout,
        cancel: &AtomicBool,
        auth: Option<&str>,
    ) -> Result<crate::worker::Process, &'static str> {
        if !self.approved {
            return Err("Approve this CLI before running it.");
        }
        crate::worker::Process::launch_checked(
            self.provider,
            &self.entry,
            repository,
            cancel,
            auth,
            |binary| {
                let mut current = Self::inspect(self.provider, self.entry.clone(), repository)?;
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
    repository: &Checkout,
    cancel: &AtomicBool,
) -> Result<crate::connection::Connection, &'static str> {
    browser_login(installation, repository, cancel, None)
}

/// Sign in with a remembered Codex executable. Keep a window-only connection
/// if this login cannot be saved.
///
/// # Errors
/// Rejects failed launches, browser login and unverified accounts.
pub fn sign_in_remembered(
    installation: &Installation,
    repository: &Checkout,
    cancel: &AtomicBool,
) -> Result<crate::connection::Connection, &'static str> {
    browser_login(
        installation,
        repository,
        cancel,
        Login::new(installation, repository),
    )
}

fn browser_login(
    installation: &Installation,
    repository: &Checkout,
    cancel: &AtomicBool,
    login: Option<Login>,
) -> Result<crate::connection::Connection, &'static str> {
    let process = installation.launch(repository, cancel)?;
    crate::connection::Connection::start(process, cancel, login, |url| {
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
    repository: &Checkout,
    cancel: &AtomicBool,
) -> Result<String, &'static str> {
    let process = installation.launch(repository, cancel)?;
    match installation.provider {
        CliProvider::Codex => {
            let client = crate::codex::Codex::probe(process, cancel)?;
            Ok(match client.version() {
                Some(version) => format!("Codex App Server {version} responded."),
                None => "Codex App Server responded.".to_owned(),
            })
        }
        CliProvider::GrokBuild => {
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
    fn unopened_worktree_cannot_supply_a_cli_or_an_intermediate_link() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let repo = dir.path().join("unopened");
        let active = dir.path().join("active");
        std::fs::create_dir(&repo).unwrap();
        std::fs::create_dir(&active).unwrap();
        std::fs::write(repo.join(".git"), "gitdir: elsewhere").unwrap();
        let vendor = dir.path().join("vendor");
        std::fs::write(&vendor, "#!/bin/sh\nexit 1").unwrap();
        std::fs::set_permissions(&vendor, std::fs::Permissions::from_mode(0o700)).unwrap();
        let local = repo.join("local");
        std::fs::copy(&vendor, &local).unwrap();
        let alias = dir.path().join("alias");
        symlink(&vendor, repo.join("out")).unwrap();
        symlink(repo.join("out"), &alias).unwrap();
        for provider in [CliProvider::Codex, CliProvider::GrokBuild] {
            for path in [&local, &alias] {
                assert!(
                    Installation::inspect(
                        provider,
                        path.clone(),
                        &Checkout::from(active.as_path())
                    )
                    .is_err()
                );
            }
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
        for provider in [CliProvider::Codex, CliProvider::GrokBuild] {
            assert!(
                Installation::inspect(provider, link.clone(), &Checkout::from(repo.as_path()))
                    .is_err()
            );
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
        let checkout = Checkout::from(repo.as_path());
        let inspect = || {
            Installation::inspect(
                CliProvider::Codex,
                link.clone(),
                &Checkout::from(repo.as_path()),
            )
        };
        let cancel = AtomicBool::new(false);
        let mut cli = inspect().unwrap();
        assert_eq!(cli.target(), target.canonicalize().unwrap());
        assert_eq!(
            probe(&cli, &checkout, &cancel),
            Err("Approve this CLI before running it.")
        );
        cli.approve();
        assert!(cli.launch(&Checkout::from(dir.path()), &cancel).is_err());
        let changed = Err("CLI changed. Check the installation again.");
        std::fs::remove_file(&link).unwrap();
        symlink(&replacement, &link).unwrap();
        assert_eq!(probe(&cli, &checkout, &cancel), changed);
        let mut cli = inspect().unwrap();
        cli.approve();
        std::fs::rename(&target, &replacement).unwrap();
        assert_eq!(probe(&cli, &checkout, &cancel), changed);
        std::fs::rename(&replacement, repo.join("tool")).unwrap();
        symlink(repo.join("tool"), &replacement).unwrap();
        assert!(inspect().is_err());
        assert!(cli.launch(&checkout, &cancel).is_err());
    }

    #[test]
    fn path_precedes_desktop_hints_and_skips_checkout_entries_without_granting_trust() {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let repo = dir.path().join("repo");
        let profile = dir.path().join(".nix-profile/bin");
        let fallback = dir.path().join("system/bin");
        let store = dir.path().join("packages/hash/bin");
        for parent in [&repo, &profile, &fallback, &store] {
            std::fs::create_dir_all(parent).unwrap();
        }
        for provider in [CliProvider::Codex, CliProvider::GrokBuild] {
            let name = binary(provider);
            for parent in [&repo, &fallback, &store] {
                let file = parent.join(name);
                std::fs::write(&file, "fixture").unwrap();
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            let entry = profile.join(name);
            symlink(store.join(name), &entry).unwrap();
            let cancel = AtomicBool::new(false);
            let search = |path: &std::ffi::OsStr| {
                find(
                    provider,
                    &Checkout::from(repo.as_path()),
                    path,
                    vec![fallback.clone()],
                    &cancel,
                )
            };
            let path = std::env::join_paths([Path::new("."), &repo, &profile]).unwrap();
            let cli = search(&path).unwrap();
            assert_eq!(cli.entry(), entry);
            assert_eq!(cli.target(), store.join(name).canonicalize().unwrap());
            assert!(!cli.approved());
            let other = search(std::ffi::OsStr::new("")).unwrap();
            assert_eq!(other.entry(), fallback.join(name));
            assert!(!other.approved());
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(search(&path), Err("Cancelled"));
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::fs;

    // Both windows inspected the same approved file before reconnecting.
    // Neither may skip launch-time verification, even with a matching mtime.
    #[test]
    fn concurrent_reconnects_reject_changed_content_and_replaced_files() {
        use std::io::{Seek, SeekFrom, Write};
        use std::sync::Barrier;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("codex.exe");
        let root = Checkout::default();
        let bytes = vec![1_u8; 512 * 1024 + 1];
        fs::write(&exe, &bytes).unwrap();
        let mut approved = Installation::inspect(CliProvider::Codex, exe.clone(), &root).unwrap();
        approved.approve();
        let modified = exe.metadata().unwrap().modified().unwrap();
        let check = || {
            let start = Barrier::new(2);
            std::thread::scope(|scope| {
                let reconnect = || {
                    start.wait();
                    let result =
                        approved.launch_with_auth(&root, &AtomicBool::new(false), Some("fixture"));
                    assert_eq!(
                        result.unwrap_err(),
                        "CLI changed. Check the installation again."
                    );
                };
                scope.spawn(reconnect);
                reconnect();
            });
        };
        {
            let mut file = fs::File::options().write(true).open(&exe).unwrap();
            file.seek(SeekFrom::End(-1)).unwrap();
            file.write_all(&[2]).unwrap();
            file.set_modified(modified).unwrap();
        }
        check();
        // Identical approved bytes in a different file must also fail.
        fs::rename(&exe, dir.path().join("old.exe")).unwrap();
        fs::write(&exe, &bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&exe)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        check();
    }

    #[test]
    fn windows_native_cli_discovery_and_reapproval() {
        let dir = tempfile::tempdir().unwrap();
        let root = Checkout::default();
        let cancel = AtomicBool::new(false);
        let locate = || {
            find(
                CliProvider::Codex,
                &root,
                dir.path().as_os_str(),
                vec![],
                &cancel,
            )
        };
        let shim = dir.path().join("codex.cmd");
        fs::write(&shim, b"exit").unwrap();
        assert!(locate().is_err());
        assert!(Installation::inspect(CliProvider::Codex, shim, &root).is_err());
        let exe = dir.path().join("codex.exe");
        fs::write(&exe, b"first").unwrap();
        let mut cli = locate().expect("discover codex.exe on PATH");
        assert_eq!(cli.entry(), exe);
        cli.approve();
        fs::write(&exe, b"other").unwrap();
        assert_eq!(
            cli.launch(&root, &cancel).unwrap_err(),
            "CLI changed. Check the installation again."
        );
        root.update(Some(dir.path()));
        assert!(locate().is_err());
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn windows_discovers_npm_binary_without_executing_shim() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "offline").unwrap();
        fs::write(dir.path().join("codex.cmd"), "exit").unwrap();
        let cli = find(
            CliProvider::Codex,
            &Checkout::default(),
            dir.path().as_os_str(),
            vec![],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(cli.entry(), exe);
        assert!(!cli.approved());
    }

    #[test]
    fn windows_native_cli_launch_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("grok.exe");
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let root = Checkout::default();
        let cancel = AtomicBool::new(false);
        let mut cli = find(
            CliProvider::GrokBuild,
            &root,
            dir.path().as_os_str(),
            vec![],
            &cancel,
        )
        .unwrap();
        cli.approve();
        let process = cli
            .launch(&root, &cancel)
            .expect("launch approved executable");
        let home = process.directory().to_owned();
        assert!(home.join("reviewable.md").is_file());
        drop(process);
        assert!(!home.exists());
    }
}
