use crate::{
    CliProvider,
    worker::{LAUNCH, Result},
};
use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use tokio::process::{Child, Command};

pub(crate) fn extend_fallback_dirs(dirs: &mut Vec<PathBuf>, _home: Option<&Path>) {
    if let Some(base) = directories::BaseDirs::new() {
        dirs.push(base.data_dir().join("npm"));
    }
}

pub(crate) fn search_dirs(provider: CliProvider, dir: PathBuf) -> impl Iterator<Item = PathBuf> {
    // npm exposes a shell shim. Look for its platform package directly
    // so approval and execution always refer to the native binary.
    let package = (provider == CliProvider::Codex).then(|| {
        let (platform, arch) = if cfg!(target_arch = "aarch64") {
            ("arm64", "aarch64")
        } else {
            ("x64", "x86_64")
        };
        let modules = dir.join("node_modules/@openai");
        let vendor = format!("codex-win32-{platform}/vendor/{arch}-pc-windows-msvc");
        let nested = modules.join("codex/node_modules/@openai").join(&vendor);
        let hoisted = modules.join(vendor);
        // Current packages use bin, older releases use codex.
        [
            nested.join("bin"),
            nested.join("codex"),
            hoisted.join("bin"),
            hoisted.join("codex"),
        ]
    });
    std::iter::once(dir).chain(package.into_iter().flatten())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "Unix can reject a package launcher without a native binary"
)]
pub(crate) fn packaged_binary(_: CliProvider, _: &Path) -> Result<Option<PathBuf>> {
    Ok(None)
}

pub(crate) fn executable(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && path.is_file()
}

pub(crate) type Identity = (u64, u64, [u8; 32]);

pub(crate) fn identity(path: &Path) -> std::io::Result<Identity> {
    use sha2::{Digest, Sha256};
    let file = File::open(path)?;
    let info = winapi_util::file::information(&file)?;
    let mut hash = Sha256::new();
    // Amortize cold Windows reads without caching executable contents or
    // identity across the two independent inspections.
    let mut reader = std::io::BufReader::with_capacity(256 * 1024, file);
    std::io::copy(&mut reader, &mut hash)?;
    Ok((
        info.volume_serial_number(),
        info.file_index(),
        hash.finalize().into(),
    ))
}

pub(crate) fn normalize_component(current: &mut PathBuf) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    // Resolve each component, including case and short names, into
    // the same verbatim form as the checkout. Reject junctions and
    // other reparse points that could hide an intermediate checkout.
    const REPARSE_POINT: u32 = 0x400;
    if current.symlink_metadata()?.file_attributes() & REPARSE_POINT != 0 {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    *current = current.canonicalize()?;

    Ok(())
}

pub(crate) fn approval_directory(path: &Path) -> bool {
    path.is_dir()
}

pub(crate) fn open_approval(path: &Path, _meta: &Metadata) -> Option<File> {
    let file = File::open(path).ok()?;
    (winapi_util::file::information(&file)
        .ok()?
        .number_of_links()
        == 1)
        .then_some(file)
}

pub(crate) fn open_lock(dir: &Path) -> std::io::Result<File> {
    // Windows cannot open a directory as a regular file for locking.
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("approvals.lock"))
}

pub(crate) fn check_binary(executable: &Path, binary: &Path) -> Result<()> {
    use winapi_util::file::information;
    for path in [executable, binary] {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(LAUNCH);
        }
    }
    let file = std::fs::File::open(binary).map_err(|_| LAUNCH)?;
    if information(&file).map_err(|_| LAUNCH)?.number_of_links() != 1 {
        return Err("Choose a CLI without mutable hard links.");
    }

    Ok(())
}

pub(crate) fn home_root() -> Result<PathBuf> {
    Ok(directories::BaseDirs::new()
        .ok_or(LAUNCH)?
        .data_local_dir()
        .to_owned())
}

pub(crate) fn create_home(root: &Path) -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("reviewable-cli-")
        .tempdir_in(root)
}

pub(crate) type ProcessGroup = Option<win32job::Job>;

pub(crate) fn spawn(
    mut command: Command,
    _provider: CliProvider,
    _binary: &Path,
    home: &Path,
    launch: impl FnOnce(&mut Command) -> Result<Child>,
) -> Result<(Child, ProcessGroup)> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(LAUNCH)?;
    command
        .creation_flags(CREATE_NO_WINDOW)
        .env("SystemRoot", &root)
        .env("WINDIR", &root)
        .env("PATH", root.join("System32"));
    for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
        command.env(key, home);
    }
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();

    let job = win32job::Job::create_with_limit_info(&info).map_err(|_| LAUNCH)?;
    let child = launch(&mut command)?;
    job.assign_process(child.raw_handle().ok_or(LAUNCH)?.addr().cast_signed())
        .map_err(|_| LAUNCH)?;

    Ok((child, Some(job)))
}

pub(crate) fn stop_group(job: &mut ProcessGroup, _: &Child) {
    drop(job.take());
}
