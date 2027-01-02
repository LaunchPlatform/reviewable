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
        let target =
            crate::worker::resolve_provider(provider, &entry, repository).map_err(|error| {
                if error == crate::worker::MISSING_PACKAGE {
                    error
                } else {
                    "Choose a CLI outside the checkout with secure file and directory permissions."
                }
            })?;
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

    fn private_dir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .expect("fixture directory")
    }

    fn program(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        std::fs::write(path, body).expect("write program");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .expect("mark executable");
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    /// The npm layout published for Codex 0.180.0.
    fn npm_platform() -> (&'static str, &'static str) {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => ("codex-darwin-arm64", "aarch64-apple-darwin"),
            ("macos", _) => ("codex-darwin-x64", "x86_64-apple-darwin"),
            (_, "aarch64") => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
            _ => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
        }
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn npm_codex(prefix: &Path) -> (PathBuf, PathBuf) {
        let package = prefix.join("lib/node_modules/@openai/codex");
        program(&package.join("bin/codex.js"), "#!/usr/bin/env node\n");
        std::fs::create_dir_all(prefix.join("bin")).expect("bin");
        let entry = prefix.join("bin/codex");
        symlink("../lib/node_modules/@openai/codex/bin/codex.js", &entry).expect("link");
        (entry, package)
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn npm_codex_launcher_resolves_to_its_native_binary() {
        let (name, triple) = npm_platform();
        for layout in [
            format!("node_modules/@openai/{name}/vendor/{triple}/bin/codex"),
            format!("../{name}/vendor/{triple}/bin/codex"),
            format!("../{name}/vendor/{triple}/codex/codex"),
            format!("vendor/{triple}/codex/codex"),
        ] {
            let dir = private_dir();
            let (entry, package) = npm_codex(dir.path());
            let native = package.join(&layout);
            program(
                &native,
                "#!/bin/sh\nread -r init\necho '{\"id\":1,\"result\":{\"userAgent\":\"reviewable/0.180.0\",\"codexHome\":\"'\"$HOME\"'\"}}'\nread -r done\n",
            );
            let root = Checkout::default();
            let cancel = AtomicBool::new(false);
            let path = dir.path().join("bin");
            let mut cli =
                find(CliProvider::Codex, &root, path.as_os_str(), vec![], &cancel).unwrap();
            assert_eq!(cli.entry(), entry);
            assert_eq!(cli.target(), native.canonicalize().unwrap(), "{layout}");
            assert!(!cli.approved());
            cli.approve();
            assert_eq!(
                probe(&cli, &root, &cancel).as_deref(),
                Ok("Codex App Server 0.180.0 responded.")
            );
            let custom =
                Installation::inspect(CliProvider::Codex, package.join("bin/codex.js"), &root)
                    .unwrap();
            assert_eq!(custom.target(), cli.target());
            let grok = Installation::inspect(CliProvider::GrokBuild, entry, &root).unwrap();
            assert!(grok.target().ends_with("codex.js"));
        }
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn npm_codex_never_falls_back_to_the_launcher_or_a_checkout_binary() {
        let (name, triple) = npm_platform();
        let dir = private_dir();
        let (entry, package) = npm_codex(dir.path());
        let inspect =
            |root: &Checkout| Installation::inspect(CliProvider::Codex, entry.clone(), root);
        let root = Checkout::default();
        assert_eq!(
            inspect(&root),
            Err(
                "This npm installation of Codex has no native binary for this system. Reinstall @openai/codex with its optional dependencies."
            )
        );

        let repo = dir.path().join("repo");
        program(&repo.join("codex"), "#!/bin/sh\n");
        let native = package.join(format!(
            "node_modules/@openai/{name}/vendor/{triple}/bin/codex"
        ));
        std::fs::create_dir_all(native.parent().unwrap()).unwrap();
        symlink(repo.join("codex"), &native).unwrap();
        assert!(inspect(&Checkout::from(repo.as_path())).is_err());

        std::fs::remove_file(&native).unwrap();
        program(&native, "#!/bin/sh\n");
        std::fs::set_permissions(&native, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(inspect(&root).is_err(), "world-writable native binary");
        std::fs::set_permissions(&native, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut cli = inspect(&root).unwrap();
        cli.approve();
        let replacement = dir.path().join("next");
        program(&replacement, "#!/bin/sh\nexit 1\n");
        std::fs::rename(replacement, &native).unwrap();
        assert_eq!(
            probe(&cli, &root, &AtomicBool::new(false)),
            Err("CLI changed. Check the installation again.")
        );
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn npm_codex_lookup_stays_inside_its_own_installation() {
        let (name, triple) = npm_platform();
        let dir = private_dir();
        let (entry, package) = npm_codex(&dir.path().join("prefix"));
        let root = Checkout::default();
        let inspect = || Installation::inspect(CliProvider::Codex, entry.clone(), &root);
        let binary = format!("vendor/{triple}/bin/codex");
        program(
            &dir.path()
                .join(format!("node_modules/@openai/{name}/{binary}")),
            "#!/bin/sh\n",
        );
        assert!(inspect().is_err(), "package above the npm prefix");

        let hoisted = package.join(format!("../{name}/{binary}"));
        program(&hoisted, "#!/bin/sh\n");
        let mut cli = inspect().unwrap();
        assert_eq!(cli.target(), hoisted.canonicalize().unwrap());
        cli.approve();
        let nested = package.join(format!("node_modules/@openai/{name}/{binary}"));
        program(&nested, "#!/bin/sh\n");
        assert_eq!(inspect().unwrap().target(), nested.canonicalize().unwrap());
        assert_eq!(
            probe(&cli, &root, &AtomicBool::new(false)),
            Err("CLI changed. Check the installation again.")
        );
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn npm_codex_installed_by_intel_node_runs_under_rosetta() {
        let dir = private_dir();
        let (entry, package) = npm_codex(dir.path());
        let native = package
            .join("node_modules/@openai/codex-darwin-x64/vendor/x86_64-apple-darwin/bin/codex");
        program(&native, "#!/bin/sh\n");
        let cli = Installation::inspect(CliProvider::Codex, entry, &Checkout::default()).unwrap();
        assert_eq!(cli.target(), native.canonicalize().unwrap());
    }

    #[test]
    fn desktop_discovery_finds_the_default_grok_install() {
        const CHILD: &str = "REVIEWABLE_TEST_GROK_HOME";
        if let Some(home) = std::env::var_os(CHILD) {
            let found = discover(
                CliProvider::GrokBuild,
                None,
                &Checkout::default(),
                &AtomicBool::new(false),
            );
            let cli = found.candidate.unwrap();
            assert_eq!(cli.entry(), Path::new(&home).join(".grok/bin/grok"));
            assert!(!cli.approved());
            return;
        }
        let home = private_dir();
        program(&home.path().join(".grok/downloads/grok-fixture"), "fixture");
        std::fs::create_dir(home.path().join(".grok/bin")).unwrap();
        symlink(
            "../downloads/grok-fixture",
            home.path().join(".grok/bin/grok"),
        )
        .unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "installation::tests::desktop_discovery_finds_the_default_grok_install",
            ])
            .env(CHILD, home.path())
            .env("HOME", home.path())
            .env("XDG_DATA_HOME", home.path().join("data"))
            .env("PATH", "")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && report.contains("1 passed"),
            "isolated discovery failed: {report}"
        );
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
