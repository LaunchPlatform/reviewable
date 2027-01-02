use crate::{
    CliProvider,
    worker::{LAUNCH, Result},
};
use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use tokio::process::{Child, Command};

pub(crate) fn extend_fallback_dirs(dirs: &mut Vec<PathBuf>, home: Option<&Path>) {
    // The Grok installer adds this directory only to the shell's PATH.
    if let Some(home) = home {
        dirs.push(home.join(".grok/bin"));
    }
    if cfg!(target_os = "linux") {
        if let Some(home) = home {
            dirs.push(home.join(".nix-profile/bin"));
            let state = std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".local/state"));
            dirs.push(state.join("nix/profiles/profile/bin"));
        }
        if let Some(user) = std::env::var_os("USER").filter(|u| Path::new(u).file_name() == Some(u))
        {
            dirs.push(Path::new("/etc/profiles/per-user").join(&user).join("bin"));
            dirs.push(
                Path::new("/nix/var/nix/profiles/per-user")
                    .join(user)
                    .join("profile/bin"),
            );
        }
        dirs.push("/run/current-system/sw/bin".into());
    } else if cfg!(target_os = "macos") {
        dirs.push("/opt/homebrew/bin".into());
    }
    dirs.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
}

pub(crate) fn search_dirs(_provider: CliProvider, dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    std::iter::once(dir)
}

/// Platform packages and target triples published by `@openai/codex`.
/// npm follows Node's architecture, so an Intel Node on Apple silicon
/// installs the x64 package, which runs under Rosetta.
const CODEX_PACKAGES: &[(&str, &str)] = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    &[
        ("codex-darwin-arm64", "aarch64-apple-darwin"),
        ("codex-darwin-x64", "x86_64-apple-darwin"),
    ]
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    &[("codex-darwin-x64", "x86_64-apple-darwin")]
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    &[("codex-linux-arm64", "aarch64-unknown-linux-musl")]
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    &[("codex-linux-x64", "x86_64-unknown-linux-musl")]
} else {
    &[]
};

// npm links `codex` to a Node launcher, and the isolated PATH has no Node.
// Follow the launcher's lookup inside its own installation so approval
// covers the native binary.
pub(crate) fn packaged_binary(provider: CliProvider, binary: &Path) -> Result<Option<PathBuf>> {
    if provider != CliProvider::Codex
        || !binary.ends_with("node_modules/@openai/codex/bin/codex.js")
    {
        return Ok(None);
    }
    let package = binary.ancestors().nth(2).ok_or(LAUNCH)?;
    let modules = package.ancestors().nth(2).ok_or(LAUNCH)?;
    // npm nests dependencies or hoists them beside the package. Other
    // `node_modules` directories above the prefix are unrelated.
    let roots: Vec<PathBuf> = [package.join("node_modules")]
        .into_iter()
        .chain(
            modules
                .ancestors()
                .filter(|dir| dir.ends_with("node_modules"))
                .map(Path::to_owned),
        )
        .collect();
    CODEX_PACKAGES
        .iter()
        .find_map(|(name, triple)| {
            let vendor = roots
                .iter()
                .map(|root| root.join("@openai").join(name))
                .find(|dir| dir.is_dir())
                .unwrap_or_else(|| package.to_owned())
                .join("vendor")
                .join(triple);
            // Current packages use bin, older releases use codex.
            ["bin", "codex"]
                .into_iter()
                .map(|dir| vendor.join(dir).join("codex"))
                .find(|path| executable(path))
        })
        .map(Some)
        .ok_or(crate::worker::MISSING_PACKAGE)
}

pub(crate) fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(crate) type Identity = (u64, u64, i64, i64);

pub(crate) fn identity(target: &Path) -> std::io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let meta = target.metadata()?;
    Ok((meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()))
}

// Keep intermediate symlinks visible to the checkout walk.
#[expect(
    clippy::unnecessary_wraps,
    reason = "Windows can reject reparse points during normalization"
)]
pub(crate) fn normalize_component(_: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn approval_directory(path: &Path) -> bool {
    path.is_dir() && check_installation(path).is_ok()
}

pub(crate) fn open_approval(path: &Path, meta: &Metadata) -> Option<File> {
    use std::os::unix::fs::MetadataExt;
    if meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
    {
        return None;
    }

    File::open(path).ok()
}

pub(crate) fn open_lock(dir: &Path) -> std::io::Result<File> {
    File::open(dir)
}

pub(crate) fn check_binary(_entry: &Path, binary: &Path) -> Result<()> {
    check_installation(binary)
}

fn check_installation(binary: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let uid = rustix::process::geteuid().as_raw();
    let system_uid = Path::new("/").metadata().map_err(|_| LAUNCH)?.uid();
    let mut linked = false;
    for path in binary.ancestors() {
        let entry = path.metadata().map_err(|_| LAUNCH)?;
        // Package stores may deduplicate root-owned, read-only executables.
        // For multiple names require system ownership up the entire tree.
        if entry.is_file() && entry.nlink() > 1 {
            linked = true;
        }
        if linked && (entry.uid() != 0 || (entry.is_file() && entry.mode() & 0o222 != 0)) {
            return Err("Choose a CLI without mutable hard links.");
        }
        if entry.is_dir() && entry.mode() & 0o1000 != 0 && entry.uid() == system_uid {
            continue;
        }
        if (entry.uid() != 0 && entry.uid() != uid && entry.uid() != system_uid)
            || entry.mode() & 0o022 != 0
        {
            return Err(LAUNCH);
        }
    }
    Ok(())
}

pub(crate) fn home_root() -> Result<PathBuf> {
    Path::new("/tmp").canonicalize().map_err(|_| LAUNCH)
}

pub(crate) fn create_home(root: &Path) -> std::io::Result<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix("reviewable-cli-")
        .tempdir_in(root)
}

// Codex checks for bwrap on PATH even when it ships its own copy.
// Nix links the resource to a separate bubblewrap package. Follow that link
// only within the store, without inheriting the caller's PATH.
fn cli_path(provider: CliProvider, binary: &Path, store: &Path) -> std::ffi::OsString {
    const BASE: &str = "/usr/bin:/bin";
    if provider == CliProvider::Codex
        && let Some(package) = binary.parent().and_then(Path::parent)
        && package.parent() == Some(store)
        && binary == package.join("bin/codex")
    {
        let resource = package.join("codex-resources/bwrap");
        if let Ok(sandbox) = resource.canonicalize()
            && sandbox.is_file()
            && sandbox.starts_with(store)
            && sandbox.ends_with("bwrap")
            && let Some(dir) = sandbox.parent()
            && (sandbox == resource
                || (sandbox.ends_with("bin/bwrap")
                    && dir.parent().and_then(Path::parent) == Some(store)))
            && let Ok(path) = std::env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")])
        {
            return path;
        }
    }
    BASE.into()
}

pub(crate) struct ProcessGroup;

pub(crate) fn spawn(
    mut command: Command,
    provider: CliProvider,
    binary: &Path,
    _home: &Path,
    launch: impl FnOnce(&mut Command) -> Result<Child>,
) -> Result<(Child, ProcessGroup)> {
    command
        .process_group(0)
        .env("PATH", cli_path(provider, binary, Path::new("/nix/store")));

    Ok((launch(&mut command)?, ProcessGroup))
}

pub(crate) fn stop_group(_: &mut ProcessGroup, child: &Child) {
    // Signal before waiting so the group leader's PID cannot be recycled.
    if let Some(group) = child
        .id()
        .and_then(|n| i32::try_from(n).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn nix_codex_finds_its_packaged_sandbox_without_inheriting_path() {
        let store = tempfile::tempdir().unwrap();
        let package = store.path().join("hash-codex");
        let resources = package.join("codex-resources");
        fs::create_dir_all(&resources).unwrap();
        let binary = package.join("bin/codex");
        let path = |provider| super::cli_path(provider, &binary, store.path());
        assert_eq!(path(CliProvider::Codex), "/usr/bin:/bin");
        fs::write(resources.join("bwrap"), b"fixture").unwrap();
        assert_eq!(
            std::env::split_paths(&path(CliProvider::Codex)).collect::<Vec<_>>(),
            [resources.clone(), "/usr/bin".into(), "/bin".into()]
        );
        assert_eq!(path(CliProvider::GrokBuild), "/usr/bin:/bin");
        assert_eq!(
            super::cli_path(CliProvider::Codex, &binary, Path::new("/nix/store")),
            "/usr/bin:/bin"
        );
        fs::remove_file(resources.join("bwrap")).unwrap();
        let tools = store.path().join("hash-bubblewrap/bin");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join("bwrap"), b"fixture").unwrap();
        symlink(tools.join("bwrap"), resources.join("bwrap")).unwrap();
        assert_eq!(
            std::env::split_paths(&path(CliProvider::Codex)).next(),
            Some(tools)
        );
        fs::remove_file(resources.join("bwrap")).unwrap();
        symlink("/bin/sh", resources.join("bwrap")).unwrap();
        assert_eq!(path(CliProvider::Codex), "/usr/bin:/bin");
    }
}
