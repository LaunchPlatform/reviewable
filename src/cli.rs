//! Optional `revw` shell command installer, launcher script generator, and CLI argument parser.
//!
//! Installing `revw` creates a small managed launcher script that opens Reviewable
//! in the current working directory (or an explicit path argument) and detaches
//! from the terminal.

use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use thiserror::Error;

/// Name of the optional shell command installed on `PATH`.
pub const COMMAND_NAME: &str = "revw";

const MANAGED_MARKER_UNIX: &str = "# reviewable-cli-managed";
const MANAGED_MARKER_WINDOWS: &str = ":: reviewable-cli-managed";
const TARGET_PREFIX_UNIX: &str = "# target: ";
const TARGET_PREFIX_WINDOWS: &str = ":: target: ";
const SCHEMA_PREFIX_UNIX: &str = "# schema: ";
const SCHEMA_PREFIX_WINDOWS: &str = ":: schema: ";
const CURRENT_LAUNCHER_SCHEMA: u32 = 2;

/// Action selected by parsing command-line arguments passed to `reviewable`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupAction {
    /// Launch the desktop GUI, optionally opening `path`.
    LaunchGui {
        /// Initial repository or folder path, if provided.
        path: Option<String>,
    },
    /// Run in the foreground with a new, sanitized Codex trace.
    LogCodex {
        /// Initial repository or folder.
        path: Option<String>,
        /// Destination for this run only.
        file: PathBuf,
    },
    /// Spawn a detached desktop GUI instance and exit immediately.
    LaunchDetached {
        /// Initial repository or folder path, if provided.
        path: Option<String>,
    },
    /// Install or update the optional `revw` shell command and exit.
    InstallCli,
    /// Uninstall the managed `revw` shell command and exit.
    UninstallCli,
    /// Print the current installation status of `revw` and exit.
    CliStatus,
    /// Print usage text and exit.
    PrintHelp,
    /// Print version text and exit.
    PrintVersion,
    /// Report an unrecognized argument and exit with a non-zero status.
    InvalidArg(String),
}

/// Parses command-line arguments (excluding `argv[0]`) for the `reviewable` executable.
pub fn parse_startup_args<I, S>(args: I) -> StartupAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut path: Option<String> = None;
    let mut detached = false;
    let mut end_of_options = false;

    let mut log = None;
    let mut args = args.into_iter();
    while let Some(raw) = args.next() {
        let arg = raw.as_ref();
        // macOS LaunchServices can pass a Process Serial Number argument when opening a `.app`.
        if !end_of_options && arg.starts_with("-psn_") {
            continue;
        }
        if !end_of_options {
            match arg {
                "-h" | "--help" => return StartupAction::PrintHelp,
                "-V" | "--version" => return StartupAction::PrintVersion,
                "--install-cli" => return StartupAction::InstallCli,
                "--uninstall-cli" => return StartupAction::UninstallCli,
                "--cli-status" => return StartupAction::CliStatus,
                "--codex-log" => {
                    let Some(file) = args.next() else {
                        return StartupAction::InvalidArg("Expected --codex-log FILE.".into());
                    };
                    let name = file.as_ref();
                    if log.is_some() || name.is_empty() || name.starts_with('-') {
                        return StartupAction::InvalidArg(
                            "Specify one new file with --codex-log FILE.".into(),
                        );
                    }
                    log = Some(PathBuf::from(name));
                    continue;
                }
                "--open-detached" => {
                    detached = true;
                    continue;
                }
                "--" => {
                    end_of_options = true;
                    continue;
                }
                _ if arg.starts_with('-') => {
                    return StartupAction::InvalidArg(format!(
                        "Unknown option: {arg}. Run 'reviewable --help' for usage."
                    ));
                }
                _ => {}
            }
        }
        if path.is_some() {
            return StartupAction::InvalidArg(
                "Expected at most one path argument. Run 'reviewable --help' for usage.".to_owned(),
            );
        }
        path = Some(arg.to_owned());
    }

    if let Some(file) = log {
        if detached {
            return StartupAction::InvalidArg("Use --codex-log with the foreground app.".into());
        }
        StartupAction::LogCodex { path, file }
    } else if detached {
        StartupAction::LaunchDetached { path }
    } else {
        StartupAction::LaunchGui { path }
    }
}

/// Usage text for `reviewable --help`.
pub fn reviewable_help_text() -> String {
    format!(
        "\
Usage: reviewable [OPTIONS] [PATH]

Desktop application for reading a local Git diff.

Options:
  --codex-log FILE   Write sanitized Codex diagnostics to a new file for this run
  --install-cli      Install or update the optional '{COMMAND_NAME}' shell command
  --uninstall-cli    Remove the managed '{COMMAND_NAME}' shell command
  --cli-status       Show the installation status of '{COMMAND_NAME}'
  -h, --help         Show this help message
  -V, --version      Show version information"
    )
}

/// Version line for `reviewable --version`.
pub fn reviewable_version_text() -> String {
    format!("reviewable {}", env!("CARGO_PKG_VERSION"))
}

/// Spawns a detached Reviewable GUI process and returns immediately.
///
/// On Windows this uses `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW` with null
/// standard handles (the same pattern VS Code uses), so no extra console window
/// appears and closing the parent terminal does not terminate the GUI.
///
/// # Errors
/// Returns an error if the current executable cannot be resolved or spawned.
pub fn spawn_detached_gui(path: Option<&str>) -> Result<(), CliError> {
    let exe = std::env::current_exe().map_err(CliError::CurrentExe)?;
    let mut cmd = std::process::Command::new(&exe);
    if let Some(target) = path {
        cmd.arg("--").arg(target);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;

        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }

    cmd.spawn().map_err(|source| CliError::Io {
        action: format!("could not launch {}", exe.display()),
        source,
    })?;
    Ok(())
}

/// Whether the CLI install directory currently appears in `PATH`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathMembership {
    /// The directory containing `revw` is listed in `PATH`.
    OnPath,
    /// The directory containing `revw` is not currently listed in `PATH`.
    MissingFromPath,
}

/// Target executable (and optional macOS `.app` bundle) that `revw` launches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchTarget {
    /// Path to the `reviewable` executable.
    pub executable: PathBuf,
    /// Enclosing `.app` bundle on macOS, when running from an application bundle.
    pub macos_app_bundle: Option<PathBuf>,
}

impl LaunchTarget {
    /// Resolves the [`LaunchTarget`] from the currently running executable.
    ///
    /// # Errors
    /// Returns [`CliError::CurrentExe`] if the executable path cannot be determined.
    pub fn current() -> Result<Self, CliError> {
        let exe = std::env::current_exe().map_err(CliError::CurrentExe)?;
        let executable =
            crate::paths::strip_verbatim_prefix_always(&fs::canonicalize(&exe).unwrap_or(exe));
        Ok(Self::from_executable(executable))
    }

    /// Builds a [`LaunchTarget`] from a known `reviewable` executable path.
    pub fn from_executable(executable: PathBuf) -> Self {
        let macos_app_bundle = detect_macos_app_bundle(&executable);
        Self {
            executable,
            macos_app_bundle,
        }
    }

    /// Primary path recorded in the managed launcher script and shown to the user.
    pub fn display_target(&self) -> &Path {
        self.macos_app_bundle
            .as_deref()
            .unwrap_or(self.executable.as_path())
    }
}

/// Current installation state of the optional `revw` shell command.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliStatus {
    /// `revw` is not installed yet.
    NotInstalled {
        /// Path where installing will place the `revw` launcher.
        install_path: PathBuf,
        /// Whether the install directory is already present on `PATH`.
        path_membership: PathMembership,
    },
    /// `revw` is installed by Reviewable and points to this Reviewable installation.
    Installed {
        /// Installed launcher path.
        install_path: PathBuf,
        /// Target executable or `.app` bundle launched by `revw`.
        target: PathBuf,
        /// Whether the install directory is present on `PATH`.
        path_membership: PathMembership,
        /// Another `revw` command appearing earlier in `PATH`, if any.
        shadowed_by: Option<PathBuf>,
    },
    /// `revw` is installed by Reviewable, but points to a different or moved Reviewable binary.
    Outdated {
        /// Installed launcher path.
        install_path: PathBuf,
        /// Target currently recorded in the launcher script.
        installed_target: PathBuf,
        /// Current Reviewable executable or `.app` bundle path.
        current_target: PathBuf,
        /// Whether the install directory is present on `PATH`.
        path_membership: PathMembership,
        /// Another `revw` command appearing earlier in `PATH`, if any.
        shadowed_by: Option<PathBuf>,
    },
    /// Another program already provides `revw` at the install path or on `PATH`.
    Conflict {
        /// Default path where Reviewable would install `revw`.
        install_path: PathBuf,
        /// Existing unmanaged command that Reviewable refuses to overwrite.
        existing_path: PathBuf,
    },
}

/// Outcome of installing or updating `revw`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    /// Path where the launcher was written.
    pub install_path: PathBuf,
    /// Target executable or `.app` bundle configured in the launcher.
    pub target: PathBuf,
    /// Whether the install directory is already on `PATH`.
    pub path_membership: PathMembership,
    /// Whether the user's persistent `PATH` was updated (Windows).
    pub updated_user_path: PathUpdate,
}

/// Whether persistent environment `PATH` was modified during installation.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathUpdate {
    /// `PATH` was not modified by the installer.
    Unchanged,
    /// The install directory was added to the user's persistent `PATH`.
    AddedToUserPath,
}

/// Errors produced when inspecting, installing, or uninstalling `revw`.
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum CliError {
    /// The current executable path could not be resolved.
    #[error("could not locate the running Reviewable executable: {0}")]
    CurrentExe(#[source] io::Error),
    /// No writable user directory could be resolved for this platform.
    #[error("could not determine a directory in which to install '{COMMAND_NAME}'")]
    NoInstallDir,
    /// Target executable path contains characters that cannot be encoded safely in a launcher script.
    #[error("cannot embed Reviewable path containing unsupported characters: {0}")]
    UnsupportedPath(String),
    /// Another program already owns `revw` and will not be overwritten.
    #[error(
        "'{COMMAND_NAME}' already exists at {} and is not managed by Reviewable. Remove or rename it before installing.",
        .0.display()
    )]
    Conflict(PathBuf),
    /// `revw` is not installed, so there is nothing to remove.
    #[error("'{COMMAND_NAME}' is not currently installed")]
    NotInstalled,
    /// Creating directories or writing/removing files failed.
    #[error("{action}: {source}")]
    Io {
        /// Short description of the failing filesystem step.
        action: String,
        /// Underlying OS error.
        #[source]
        source: io::Error,
    },
    /// Elevated installation or environment update failed.
    #[error("{0}")]
    Command(String),
}

/// Detects an enclosing macOS `.app` bundle for `<Bundle>.app/Contents/MacOS/<exe>`.
pub fn detect_macos_app_bundle(executable: &Path) -> Option<PathBuf> {
    let macos_dir = executable.parent()?;
    if macos_dir.file_name() != Some(OsStr::new("MacOS")) {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name() != Some(OsStr::new("Contents")) {
        return None;
    }
    let bundle = contents_dir.parent()?;
    let ext = bundle.extension()?;
    if ext.eq_ignore_ascii_case("app") {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

/// Returns the default path where `revw` will be installed on the current platform.
///
/// # Errors
/// Returns [`CliError::NoInstallDir`] if the platform user directory cannot be resolved.
pub fn default_install_path() -> Result<PathBuf, CliError> {
    #[cfg(target_os = "macos")]
    {
        Ok(PathBuf::from("/usr/local/bin").join(COMMAND_NAME))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = directories::BaseDirs::new().ok_or(CliError::NoInstallDir)?;
        let bin_dir = base.executable_dir().map_or_else(
            || base.home_dir().join(".local").join("bin"),
            Path::to_path_buf,
        );
        Ok(bin_dir.join(COMMAND_NAME))
    }
    #[cfg(windows)]
    {
        let base = directories::BaseDirs::new().ok_or(CliError::NoInstallDir)?;
        Ok(base
            .data_local_dir()
            .join("Reviewable")
            .join("bin")
            .join(format!("{COMMAND_NAME}.cmd")))
    }
}

/// Returns a shell snippet to add `install_dir` to `PATH` when it is not already present.
pub fn path_export_hint(install_path: &Path) -> Option<String> {
    let dir = install_path.parent()?;
    #[cfg(windows)]
    {
        Some(format!(
            "Add {} to your User PATH, then open a new terminal.",
            dir.display()
        ))
    }
    #[cfg(not(windows))]
    {
        Some(format!("export PATH=\"{}:$PATH\"", dir.display()))
    }
}

/// Outcome of a cancellable CLI operation run on a background worker.
pub(crate) enum CliOutcome<T> {
    Ready(Result<T, CliError>),
    Cancelled,
}

/// Inspects the current installation status of `revw` on this machine.
///
/// # Errors
/// Returns an error if the current executable or default install directory cannot be determined.
pub fn inspect() -> Result<CliStatus, CliError> {
    let cancel = AtomicBool::new(false);
    match inspect_cancellable(&cancel) {
        CliOutcome::Ready(result) => result,
        CliOutcome::Cancelled => Err(CliError::Command("CLI check cancelled.".to_owned())),
    }
}

pub(crate) fn inspect_cancellable(cancel: &AtomicBool) -> CliOutcome<CliStatus> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let target = match LaunchTarget::current() {
        Ok(target) => target,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let default_path = match default_install_path() {
        Ok(path) => path,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let path_env = std::env::var_os("PATH");
    let extra_candidates = platform_extra_managed_candidates(&target);
    let status = inspect_with(
        &target,
        &default_path,
        &extra_candidates,
        path_env.as_deref(),
    );
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    CliOutcome::Ready(Ok(status))
}

/// Installs or updates the optional `revw` shell command for the current Reviewable installation.
///
/// # Errors
/// Returns [`CliError::Conflict`] if an unmanaged `revw` command exists, or an I/O / elevation error.
pub fn install() -> Result<InstallOutcome, CliError> {
    let cancel = AtomicBool::new(false);
    match install_cancellable(&cancel) {
        CliOutcome::Ready(result) => result,
        CliOutcome::Cancelled => Err(CliError::Command("CLI installation cancelled.".to_owned())),
    }
}

pub(crate) fn install_cancellable(cancel: &AtomicBool) -> CliOutcome<InstallOutcome> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let target = match LaunchTarget::current() {
        Ok(target) => target,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let default_path = match default_install_path() {
        Ok(path) => path,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let path_env = std::env::var_os("PATH");
    let extra_candidates = platform_extra_managed_candidates(&target);
    let status = inspect_with(
        &target,
        &default_path,
        &extra_candidates,
        path_env.as_deref(),
    );
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }

    let install_path = match status {
        CliStatus::Conflict { existing_path, .. } => {
            return CliOutcome::Ready(Err(CliError::Conflict(existing_path)));
        }
        CliStatus::NotInstalled { install_path, .. }
        | CliStatus::Installed { install_path, .. }
        | CliStatus::Outdated { install_path, .. } => install_path,
    };

    install_to_path_cancellable(&target, &install_path, path_env.as_deref(), cancel)
}

/// Removes the managed `revw` shell command, refusing to delete any unmanaged file.
///
/// # Errors
/// Returns [`CliError::NotInstalled`], [`CliError::Conflict`], or an I/O / elevation error.
pub fn uninstall() -> Result<PathBuf, CliError> {
    let cancel = AtomicBool::new(false);
    match uninstall_cancellable(&cancel) {
        CliOutcome::Ready(result) => result,
        CliOutcome::Cancelled => Err(CliError::Command("CLI removal cancelled.".to_owned())),
    }
}

pub(crate) fn uninstall_cancellable(cancel: &AtomicBool) -> CliOutcome<PathBuf> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let target = match LaunchTarget::current() {
        Ok(target) => target,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let default_path = match default_install_path() {
        Ok(path) => path,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let path_env = std::env::var_os("PATH");
    let extra_candidates = platform_extra_managed_candidates(&target);

    match inspect_with(
        &target,
        &default_path,
        &extra_candidates,
        path_env.as_deref(),
    ) {
        CliStatus::NotInstalled { .. } => CliOutcome::Ready(Err(CliError::NotInstalled)),
        CliStatus::Conflict { existing_path, .. } => {
            CliOutcome::Ready(Err(CliError::Conflict(existing_path)))
        }
        CliStatus::Installed { install_path, .. } | CliStatus::Outdated { install_path, .. } => {
            match uninstall_at_path_cancellable(&install_path, cancel) {
                CliOutcome::Ready(Ok(())) => CliOutcome::Ready(Ok(install_path)),
                CliOutcome::Ready(Err(err)) => CliOutcome::Ready(Err(err)),
                CliOutcome::Cancelled => CliOutcome::Cancelled,
            }
        }
    }
}

/// Formats a human-readable summary of [`CliStatus`] for terminal output (`--cli-status`).
pub fn format_status_text(status: &CliStatus) -> String {
    match status {
        CliStatus::NotInstalled {
            install_path,
            path_membership,
        } => {
            let mut out = format!(
                "'{COMMAND_NAME}' is not installed (default location: {}).",
                install_path.display()
            );
            if *path_membership == PathMembership::MissingFromPath
                && let Some(hint) = path_export_hint(install_path)
            {
                let _ = write!(out, "\nNote: its directory is not on PATH ({hint}).");
            }
            out
        }
        CliStatus::Installed {
            install_path,
            target,
            path_membership,
            shadowed_by,
        } => {
            let mut out = format!(
                "'{COMMAND_NAME}' is installed at {} -> {}.",
                install_path.display(),
                target.display()
            );
            if let Some(other) = shadowed_by {
                let _ = write!(
                    out,
                    "\nWarning: {} appears earlier on PATH and will shadow this command.",
                    other.display()
                );
            } else if *path_membership == PathMembership::MissingFromPath
                && let Some(hint) = path_export_hint(install_path)
            {
                let _ = write!(
                    out,
                    "\nNote: its directory is not on PATH yet. Add it with:\n  {hint}"
                );
            }
            out
        }
        CliStatus::Outdated {
            install_path,
            installed_target,
            current_target,
            ..
        } => {
            if paths_equivalent(installed_target, current_target) {
                format!(
                    "'{COMMAND_NAME}' at {} was created by an older launcher template.\nRun 'reviewable --install-cli' to update it.",
                    install_path.display()
                )
            } else {
                format!(
                    "'{COMMAND_NAME}' is installed at {}, but points to {} instead of {}.\nRun 'reviewable --install-cli' to update it.",
                    install_path.display(),
                    installed_target.display(),
                    current_target.display()
                )
            }
        }
        CliStatus::Conflict { existing_path, .. } => format!(
            "Conflict: '{}' already exists at {} and is not managed by Reviewable.",
            COMMAND_NAME,
            existing_path.display()
        ),
    }
}

#[cfg(target_os = "macos")]
fn platform_extra_managed_candidates(_target: &LaunchTarget) -> Vec<PathBuf> {
    directories::BaseDirs::new()
        .map(|base| {
            vec![
                base.home_dir()
                    .join(".local")
                    .join("bin")
                    .join(COMMAND_NAME),
            ]
        })
        .unwrap_or_default()
}

#[cfg(windows)]
fn platform_extra_managed_candidates(target: &LaunchTarget) -> Vec<PathBuf> {
    target
        .executable
        .parent()
        .map(|exe_dir| vec![exe_dir.join("bin").join(format!("{COMMAND_NAME}.cmd"))])
        .unwrap_or_default()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_extra_managed_candidates(_target: &LaunchTarget) -> Vec<PathBuf> {
    Vec::new()
}

#[derive(Debug, PartialEq, Eq)]
enum FileInspection {
    Missing,
    Managed {
        recorded_target: PathBuf,
        schema: u32,
    },
    Unmanaged,
}

fn inspect_file(path: &Path) -> FileInspection {
    if fs::symlink_metadata(path).is_err() {
        return FileInspection::Missing;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return FileInspection::Unmanaged;
    };
    parse_managed_header(path, &text).map_or(
        FileInspection::Unmanaged,
        |(recorded_target, schema)| FileInspection::Managed {
            recorded_target,
            schema,
        },
    )
}

fn parse_managed_header(script_path: &Path, script: &str) -> Option<(PathBuf, u32)> {
    let mut is_managed = false;
    let mut raw_target: Option<&str> = None;
    let mut schema: u32 = 1;

    for line in script.lines().take(8) {
        let trimmed = line.trim_end_matches('\r');
        if trimmed == MANAGED_MARKER_UNIX || trimmed == MANAGED_MARKER_WINDOWS {
            is_managed = true;
        } else if let Some(rest) = trimmed
            .strip_prefix(TARGET_PREFIX_UNIX)
            .or_else(|| trimmed.strip_prefix(TARGET_PREFIX_WINDOWS))
        {
            raw_target = Some(rest);
        } else if let Some(rest) = trimmed
            .strip_prefix(SCHEMA_PREFIX_UNIX)
            .or_else(|| trimmed.strip_prefix(SCHEMA_PREFIX_WINDOWS))
            && let Ok(parsed) = rest.trim().parse::<u32>()
        {
            schema = parsed;
        }
    }

    if !is_managed {
        return None;
    }
    let Some(raw) = raw_target else {
        return Some((PathBuf::new(), schema));
    };
    if let Some(rel) = raw.strip_prefix("%~dp0") {
        let base = script_path.parent().unwrap_or_else(|| Path::new(""));
        let mut resolved = base.to_path_buf();
        for part in rel.split(['\\', '/']) {
            match part {
                "" | "." => {}
                ".." => {
                    resolved.pop();
                }
                segment => resolved.push(segment),
            }
        }
        return Some((resolved, schema));
    }
    Some((
        crate::paths::strip_verbatim_prefix_always(Path::new(raw)),
        schema,
    ))
}

#[cfg(test)]
fn parse_managed_target(script_path: &Path, script: &str) -> Option<PathBuf> {
    parse_managed_header(script_path, script).map(|(target, _)| target)
}

fn inspect_with(
    target: &LaunchTarget,
    default_path: &Path,
    extra_candidates: &[PathBuf],
    path_env: Option<&OsStr>,
) -> CliStatus {
    let current_target = target.display_target();

    // 1. Check the default install location first.
    match inspect_file(default_path) {
        FileInspection::Managed {
            recorded_target,
            schema,
        } => {
            return managed_status(
                default_path,
                recorded_target,
                schema,
                current_target,
                path_env,
            );
        }
        FileInspection::Unmanaged => {
            return CliStatus::Conflict {
                install_path: default_path.to_path_buf(),
                existing_path: default_path.to_path_buf(),
            };
        }
        FileInspection::Missing => {}
    }

    // 2. Check known alternate managed locations (e.g. Inno Setup's `{app}\bin\revw.cmd`).
    for candidate in extra_candidates {
        if let FileInspection::Managed {
            recorded_target,
            schema,
        } = inspect_file(candidate)
        {
            return managed_status(candidate, recorded_target, schema, current_target, path_env);
        }
    }

    // 3. Scan PATH for an existing command (either a managed install elsewhere or a conflict).
    for found in find_commands_on_path(path_env) {
        match inspect_file(&found) {
            FileInspection::Managed {
                recorded_target,
                schema,
            } => {
                return managed_status(&found, recorded_target, schema, current_target, path_env);
            }
            FileInspection::Unmanaged => {
                return CliStatus::Conflict {
                    install_path: default_path.to_path_buf(),
                    existing_path: found,
                };
            }
            FileInspection::Missing => {}
        }
    }

    let path_membership = dir_path_membership(default_path, path_env);
    CliStatus::NotInstalled {
        install_path: default_path.to_path_buf(),
        path_membership,
    }
}

fn managed_status(
    install_path: &Path,
    recorded_target: PathBuf,
    schema: u32,
    current_target: &Path,
    path_env: Option<&OsStr>,
) -> CliStatus {
    let path_membership = dir_path_membership(install_path, path_env);
    let shadowed_by = find_shadowing_command(install_path, path_env);
    let companion_current = windows_companion_is_current(install_path, current_target);
    if schema >= CURRENT_LAUNCHER_SCHEMA
        && companion_current
        && paths_equivalent(&recorded_target, current_target)
    {
        CliStatus::Installed {
            install_path: install_path.to_path_buf(),
            target: recorded_target,
            path_membership,
            shadowed_by,
        }
    } else {
        CliStatus::Outdated {
            install_path: install_path.to_path_buf(),
            installed_target: recorded_target,
            current_target: current_target.to_path_buf(),
            path_membership,
            shadowed_by,
        }
    }
}

#[cfg(windows)]
fn windows_companion_is_current(install_path: &Path, current_target: &Path) -> bool {
    let companion = install_path.with_file_name(COMMAND_NAME);
    matches!(
        inspect_file(&companion),
        FileInspection::Managed {
            recorded_target,
            schema,
        } if schema >= CURRENT_LAUNCHER_SCHEMA
            && paths_equivalent(&recorded_target, current_target)
    )
}

#[cfg(not(windows))]
fn windows_companion_is_current(_install_path: &Path, _current_target: &Path) -> bool {
    true
}

fn dir_path_membership(install_path: &Path, path_env: Option<&OsStr>) -> PathMembership {
    let Some(install_dir) = install_path.parent() else {
        return PathMembership::MissingFromPath;
    };
    let Some(path_env) = path_env else {
        return PathMembership::MissingFromPath;
    };
    let target_norm = normalize_for_compare(install_dir);
    for entry in std::env::split_paths(path_env) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        if normalize_for_compare(&entry) == target_norm {
            return PathMembership::OnPath;
        }
    }
    PathMembership::MissingFromPath
}

fn find_shadowing_command(install_path: &Path, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let install_norm = normalize_for_compare(install_path);
    let candidate = find_commands_on_path(path_env).into_iter().next()?;
    if normalize_for_compare(&candidate) == install_norm {
        None
    } else {
        Some(candidate)
    }
}

fn find_commands_on_path(path_env: Option<&OsStr>) -> Vec<PathBuf> {
    let Some(path_env) = path_env else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        #[cfg(windows)]
        {
            // Check in standard Windows PATHEXT precedence so `revw.exe` shadowing `revw.cmd`
            // in the same directory is detected accurately.
            for name in [
                format!("{COMMAND_NAME}.com"),
                format!("{COMMAND_NAME}.exe"),
                format!("{COMMAND_NAME}.bat"),
                format!("{COMMAND_NAME}.cmd"),
            ] {
                let candidate = dir.join(name);
                if is_executable_file(&candidate) {
                    found.push(candidate);
                }
            }
        }
        #[cfg(not(windows))]
        {
            let candidate = dir.join(COMMAND_NAME);
            if is_executable_file(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    fs::metadata(path).is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn paths_equivalent(left: &Path, right: &Path) -> bool {
    normalize_for_compare(left) == normalize_for_compare(right)
}

fn normalize_for_compare(path: &Path) -> OsString {
    let resolved = crate::paths::strip_verbatim_prefix_always(
        &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
    );
    #[cfg(windows)]
    {
        let lowered = resolved.to_string_lossy().to_ascii_lowercase();
        let trimmed = lowered.trim_end_matches(['\\', '/']);
        if trimmed.len() == 2 && trimmed.ends_with(':') {
            OsString::from(format!("{trimmed}\\"))
        } else {
            OsString::from(trimmed)
        }
    }
    #[cfg(not(windows))]
    {
        resolved.into_os_string()
    }
}

/// Renders the POSIX `sh` launcher script for Unix/macOS.
///
/// # Errors
/// Returns [`CliError::UnsupportedPath`] if a path contains newline or NUL characters.
pub fn render_unix_script(target: &LaunchTarget, version: &str) -> Result<String, CliError> {
    let target_str = validated_path_str(target.display_target())?;
    let exe_str = validated_path_str(&target.executable)?;
    let app_bundle_str = match &target.macos_app_bundle {
        Some(bundle) => validated_path_str(bundle)?,
        None => "",
    };

    let quoted_bundle = shell_single_quote(app_bundle_str);
    let quoted_exe = shell_single_quote(exe_str);
    let quoted_version = shell_single_quote(version);

    Ok(format!(
        "\
#!/bin/sh
{MANAGED_MARKER_UNIX}
{SCHEMA_PREFIX_UNIX}{CURRENT_LAUNCHER_SCHEMA}
{TARGET_PREFIX_UNIX}{target_str}
set -eu

APP_BUNDLE={quoted_bundle}
TARGET_BIN={quoted_exe}
VERSION={quoted_version}

usage() {{
  cat <<'EOF'
Usage: {COMMAND_NAME} [OPTIONS] [PATH]

Open Reviewable in the current folder, or at PATH.

Options:
  -w, --wait       Wait for the Reviewable window to close
  -h, --help       Show this help message
  -V, --version    Show version information
EOF
}}

resolve_path() {{
  p=\"$1\"
  if [ -d \"$p\" ]; then
    (cd -- \"$p\" && pwd)
  elif [ -e \"$p\" ]; then
    d=$(dirname -- \"$p\")
    b=$(basename -- \"$p\")
    printf '%s/%s\\n' \"$(cd -- \"$d\" && pwd)\" \"$b\"
  else
    case \"$p\" in
      /*) printf '%s\\n' \"$p\" ;;
      *)
        if [ \"$PWD\" = \"/\" ]; then
          printf '/%s\\n' \"$p\"
        else
          printf '%s/%s\\n' \"$PWD\" \"$p\"
        fi
        ;;
    esac
  fi
}}

wait_mode=0
target_arg=\"\"

while [ \"$#\" -gt 0 ]; do
  case \"$1\" in
    -h|--help)
      usage
      exit 0
      ;;
    -V|--version)
      printf '{COMMAND_NAME} %s\\n' \"$VERSION\"
      exit 0
      ;;
    -w|--wait)
      wait_mode=1
      shift
      ;;
    --)
      shift
      if [ \"$#\" -gt 0 ]; then
        if [ -n \"$target_arg\" ]; then
          printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
          exit 2
        fi
        target_arg=\"$1\"
        shift
      fi
      if [ \"$#\" -gt 0 ]; then
        printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
        exit 2
      fi
      ;;
    -*)
      printf '{COMMAND_NAME}: unknown option: %s\\n' \"$1\" >&2
      printf \"Run '{COMMAND_NAME} --help' for usage.\\n\" >&2
      exit 2
      ;;
    *)
      if [ -n \"$target_arg\" ]; then
        printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
        exit 2
      fi
      target_arg=\"$1\"
      shift
      ;;
  esac
done

if [ -z \"$target_arg\" ]; then
  target_path=\"$PWD\"
else
  target_path=$(resolve_path \"$target_arg\")
fi

if [ -n \"$APP_BUNDLE\" ] && [ -d \"$APP_BUNDLE\" ] && command -v open >/dev/null 2>&1; then
  if [ \"$wait_mode\" -eq 1 ]; then
    exec open -W -n -a \"$APP_BUNDLE\" --args -- \"$target_path\"
  else
    exec open -n -a \"$APP_BUNDLE\" --args -- \"$target_path\"
  fi
fi

if [ ! -x \"$TARGET_BIN\" ]; then
  printf '{COMMAND_NAME}: Reviewable executable not found at %s\\n' \"$TARGET_BIN\" >&2
  printf 'Open Reviewable and reinstall the {COMMAND_NAME} CLI command.\\n' >&2
  exit 1
fi

if [ \"$wait_mode\" -eq 1 ]; then
  exec \"$TARGET_BIN\" -- \"$target_path\"
else
  nohup \"$TARGET_BIN\" -- \"$target_path\" >/dev/null 2>&1 </dev/null &
fi
"
    ))
}

/// Renders the Windows `.cmd` launcher script.
///
/// # Errors
/// Returns [`CliError::UnsupportedPath`] if the executable path contains quotes, newlines, or NUL.
pub fn render_windows_script(target: &LaunchTarget, version: &str) -> Result<String, CliError> {
    let exe_str = validated_path_str(&target.executable)?;
    if exe_str.contains('"') {
        return Err(CliError::UnsupportedPath(exe_str.to_owned()));
    }
    let escaped_exe = exe_str.replace('%', "%%");
    let escaped_version = version.replace('%', "%%");

    Ok(format!(
        "\
@echo off\r\n\
{MANAGED_MARKER_WINDOWS}\r\n\
{SCHEMA_PREFIX_WINDOWS}{CURRENT_LAUNCHER_SCHEMA}\r\n\
{TARGET_PREFIX_WINDOWS}{exe_str}\r\n\
setlocal EnableExtensions\r\n\
\r\n\
set \"TARGET_BIN={escaped_exe}\"\r\n\
set \"VERSION={escaped_version}\"\r\n\
set \"WAIT_MODE=0\"\r\n\
set \"TARGET_ARG=\"\r\n\
set \"END_OPTS=0\"\r\n\
\r\n\
:parse_args\r\n\
if \"%~1\"==\"\" goto done_args\r\n\
if \"%END_OPTS%\"==\"1\" goto positional\r\n\
if \"%~1\"==\"--\" (\r\n\
  set \"END_OPTS=1\"\r\n\
  shift\r\n\
  goto parse_args\r\n\
)\r\n\
if /I \"%~1\"==\"-h\" goto show_help\r\n\
if /I \"%~1\"==\"--help\" goto show_help\r\n\
if /I \"%~1\"==\"-?\" goto show_help\r\n\
if \"%~1\"==\"-V\" goto show_version\r\n\
if /I \"%~1\"==\"--version\" goto show_version\r\n\
if /I \"%~1\"==\"-w\" (\r\n\
  set \"WAIT_MODE=1\"\r\n\
  shift\r\n\
  goto parse_args\r\n\
)\r\n\
if /I \"%~1\"==\"--wait\" (\r\n\
  set \"WAIT_MODE=1\"\r\n\
  shift\r\n\
  goto parse_args\r\n\
)\r\n\
set \"FIRST_ARG=%~1\"\r\n\
if \"%FIRST_ARG:~0,1%\"==\"-\" goto unknown_opt\r\n\
\r\n\
:positional\r\n\
if defined TARGET_ARG (\r\n\
  echo {COMMAND_NAME}: expected at most one path argument 1>&2\r\n\
  exit /b 2\r\n\
)\r\n\
set \"TARGET_ARG=%~f1\"\r\n\
shift\r\n\
goto parse_args\r\n\
\r\n\
:done_args\r\n\
if not defined TARGET_ARG set \"TARGET_ARG=%CD%\"\r\n\
if \"%TARGET_ARG:~-1%\"==\"\\\" set \"TARGET_ARG=%TARGET_ARG%.\"\r\n\
if not exist \"%TARGET_BIN%\" (\r\n\
  echo {COMMAND_NAME}: Reviewable executable not found at \"%TARGET_BIN%\" 1>&2\r\n\
  echo Open Reviewable and reinstall the {COMMAND_NAME} CLI command. 1>&2\r\n\
  exit /b 1\r\n\
)\r\n\
if \"%WAIT_MODE%\"==\"1\" goto run_wait\r\n\
\"%TARGET_BIN%\" --open-detached -- \"%TARGET_ARG%\"\r\n\
exit /b %ERRORLEVEL%\r\n\
\r\n\
:run_wait\r\n\
\"%TARGET_BIN%\" -- \"%TARGET_ARG%\"\r\n\
exit /b %ERRORLEVEL%\r\n\
\r\n\
:unknown_opt\r\n\
setlocal EnableDelayedExpansion\r\n\
echo {COMMAND_NAME}: unknown option: !FIRST_ARG! 1>&2\r\n\
echo Run '{COMMAND_NAME} --help' for usage. 1>&2\r\n\
exit /b 2\r\n\
\r\n\
:show_help\r\n\
echo Usage: {COMMAND_NAME} [OPTIONS] [PATH]\r\n\
echo.\r\n\
echo Open Reviewable in the current folder, or at PATH.\r\n\
echo.\r\n\
echo Options:\r\n\
echo   -w, --wait       Wait for the Reviewable window to close\r\n\
echo   -h, --help       Show this help message\r\n\
echo   -V, --version    Show version information\r\n\
exit /b 0\r\n\
\r\n\
:show_version\r\n\
echo {COMMAND_NAME} %VERSION%\r\n\
exit /b 0\r\n"
    ))
}

/// Renders the companion POSIX `sh` launcher script installed next to `revw.cmd` on Windows.
///
/// WSL and Git Bash / MSYS2 ignore `.cmd` files on `PATH` and execute this extensionless script
/// instead, translating Linux/MSYS paths to Windows paths (`wslpath -w` / `cygpath -w`) before
/// launching `reviewable.exe`.
///
/// # Errors
/// Returns [`CliError::UnsupportedPath`] if the executable path contains newline or NUL characters.
pub fn render_windows_posix_script(
    target: &LaunchTarget,
    version: &str,
) -> Result<String, CliError> {
    let exe_str = validated_path_str(&target.executable)?;
    let quoted_exe = shell_single_quote(exe_str);
    let quoted_version = shell_single_quote(version);

    Ok(format!(
        "\
#!/bin/sh
{MANAGED_MARKER_UNIX}
{SCHEMA_PREFIX_UNIX}{CURRENT_LAUNCHER_SCHEMA}
{TARGET_PREFIX_UNIX}{exe_str}
set -eu

TARGET_WIN={quoted_exe}
VERSION={quoted_version}

usage() {{
  cat <<'EOF'
Usage: {COMMAND_NAME} [OPTIONS] [PATH]

Open Reviewable in the current folder, or at PATH.

Options:
  -w, --wait       Wait for the Reviewable window to close
  -h, --help       Show this help message
  -V, --version    Show version information
EOF
}}

resolve_unix_path() {{
  p=\"$1\"
  if [ -d \"$p\" ]; then
    (cd -- \"$p\" && pwd)
  elif [ -e \"$p\" ]; then
    d=$(dirname -- \"$p\")
    b=$(basename -- \"$p\")
    printf '%s/%s\\n' \"$(cd -- \"$d\" && pwd)\" \"$b\"
  else
    case \"$p\" in
      /*) printf '%s\\n' \"$p\" ;;
      *)
        if [ \"$PWD\" = \"/\" ]; then
          printf '/%s\\n' \"$p\"
        else
          printf '%s/%s\\n' \"$PWD\" \"$p\"
        fi
        ;;
    esac
  fi
}}

to_windows_path() {{
  p=\"$1\"
  case \"$p\" in
    [A-Za-z]:\\\\*|[A-Za-z]:/*|\\\\\\\\*)
      printf '%s\\n' \"$p\"
      return 0
      ;;
  esac
  unix_path=$(resolve_unix_path \"$p\")
  if command -v wslpath >/dev/null 2>&1; then
    if out=$(wslpath -w \"$unix_path\" 2>/dev/null); then
      printf '%s\\n' \"$out\"
      return 0
    fi
    d=$(dirname -- \"$unix_path\")
    b=$(basename -- \"$unix_path\")
    if parent=$(wslpath -w \"$d\" 2>/dev/null); then
      printf '%s\\\\%s\\n' \"$parent\" \"$b\"
      return 0
    fi
  elif command -v cygpath >/dev/null 2>&1; then
    cygpath -w \"$unix_path\"
    return 0
  fi
  printf '%s\\n' \"$unix_path\"
}}

to_unix_path() {{
  p=\"$1\"
  if command -v wslpath >/dev/null 2>&1; then
    wslpath -u \"$p\"
  elif command -v cygpath >/dev/null 2>&1; then
    cygpath -u \"$p\"
  else
    printf '%s\\n' \"$p\"
  fi
}}

wait_mode=0
target_arg=\"\"

while [ \"$#\" -gt 0 ]; do
  case \"$1\" in
    -h|--help)
      usage
      exit 0
      ;;
    -V|--version)
      printf '{COMMAND_NAME} %s\\n' \"$VERSION\"
      exit 0
      ;;
    -w|--wait)
      wait_mode=1
      shift
      ;;
    --)
      shift
      if [ \"$#\" -gt 0 ]; then
        if [ -n \"$target_arg\" ]; then
          printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
          exit 2
        fi
        target_arg=\"$1\"
        shift
      fi
      if [ \"$#\" -gt 0 ]; then
        printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
        exit 2
      fi
      ;;
    -*)
      printf '{COMMAND_NAME}: unknown option: %s\\n' \"$1\" >&2
      printf \"Run '{COMMAND_NAME} --help' for usage.\\n\" >&2
      exit 2
      ;;
    *)
      if [ -n \"$target_arg\" ]; then
        printf '{COMMAND_NAME}: expected at most one path argument\\n' >&2
        exit 2
      fi
      target_arg=\"$1\"
      shift
      ;;
  esac
done

if [ -z \"$target_arg\" ]; then
  win_path=$(to_windows_path \"$PWD\")
else
  win_path=$(to_windows_path \"$target_arg\")
fi

target_bin=$(to_unix_path \"$TARGET_WIN\")

if [ ! -e \"$target_bin\" ]; then
  printf '{COMMAND_NAME}: Reviewable executable not found at %s\\n' \"$TARGET_WIN\" >&2
  printf 'Open Reviewable and reinstall the {COMMAND_NAME} CLI command.\\n' >&2
  exit 1
fi

if [ \"$wait_mode\" -eq 1 ]; then
  MSYS_NO_PATHCONV=1 exec \"$target_bin\" -- \"$win_path\"
else
  MSYS_NO_PATHCONV=1 exec \"$target_bin\" --open-detached -- \"$win_path\"
fi
"
    ))
}

fn validated_path_str(path: &Path) -> Result<&str, CliError> {
    let text = path
        .to_str()
        .ok_or_else(|| CliError::UnsupportedPath(path.display().to_string()))?;
    if text.contains('\n') || text.contains('\r') || text.contains('\0') {
        return Err(CliError::UnsupportedPath(text.to_owned()));
    }
    Ok(text)
}

fn shell_single_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

#[cfg(all(test, unix))]
fn install_to_path(
    target: &LaunchTarget,
    install_path: &Path,
    path_env: Option<&OsStr>,
) -> Result<InstallOutcome, CliError> {
    let cancel = AtomicBool::new(false);
    match install_to_path_cancellable(target, install_path, path_env, &cancel) {
        CliOutcome::Ready(res) => res,
        CliOutcome::Cancelled => Err(CliError::Command("cancelled".to_owned())),
    }
}

fn install_to_path_cancellable(
    target: &LaunchTarget,
    install_path: &Path,
    path_env: Option<&OsStr>,
    cancel: &AtomicBool,
) -> CliOutcome<InstallOutcome> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let version = env!("CARGO_PKG_VERSION");

    #[cfg(windows)]
    {
        let companion_path = install_path.with_file_name(COMMAND_NAME);
        if matches!(inspect_file(&companion_path), FileInspection::Unmanaged) {
            return CliOutcome::Ready(Err(CliError::Conflict(companion_path)));
        }
        let cmd_script = match render_windows_script(target, version) {
            Ok(script) => script,
            Err(err) => return CliOutcome::Ready(Err(err)),
        };
        let posix_script = match render_windows_posix_script(target, version) {
            Ok(script) => script,
            Err(err) => return CliOutcome::Ready(Err(err)),
        };
        match write_launcher_cancellable(install_path, &cmd_script, cancel) {
            CliOutcome::Ready(Ok(())) => {}
            CliOutcome::Ready(Err(err)) => return CliOutcome::Ready(Err(err)),
            CliOutcome::Cancelled => return CliOutcome::Cancelled,
        }
        match write_launcher_cancellable(&companion_path, &posix_script, cancel) {
            CliOutcome::Ready(Ok(())) => {}
            CliOutcome::Ready(Err(err)) => return CliOutcome::Ready(Err(err)),
            CliOutcome::Cancelled => return CliOutcome::Cancelled,
        }
    }
    #[cfg(not(windows))]
    {
        let script = match render_unix_script(target, version) {
            Ok(script) => script,
            Err(err) => return CliOutcome::Ready(Err(err)),
        };
        match write_launcher_cancellable(install_path, &script, cancel) {
            CliOutcome::Ready(Ok(())) => {}
            CliOutcome::Ready(Err(err)) => return CliOutcome::Ready(Err(err)),
            CliOutcome::Cancelled => return CliOutcome::Cancelled,
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }

    #[cfg(windows)]
    let updated_user_path = match ensure_windows_user_path(install_path, cancel) {
        CliOutcome::Ready(Ok(update)) => update,
        CliOutcome::Ready(Err(err)) => return CliOutcome::Ready(Err(err)),
        CliOutcome::Cancelled => return CliOutcome::Cancelled,
    };
    #[cfg(not(windows))]
    let updated_user_path = PathUpdate::Unchanged;

    let path_membership = if updated_user_path == PathUpdate::AddedToUserPath {
        PathMembership::OnPath
    } else {
        dir_path_membership(install_path, path_env)
    };

    CliOutcome::Ready(Ok(InstallOutcome {
        install_path: install_path.to_path_buf(),
        target: target.display_target().to_path_buf(),
        path_membership,
        updated_user_path,
    }))
}

fn write_launcher_cancellable(
    install_path: &Path,
    script: &str,
    cancel: &AtomicBool,
) -> CliOutcome<()> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    let Some(parent) = install_path.parent() else {
        return CliOutcome::Ready(Err(CliError::NoInstallDir));
    };

    match write_launcher_direct(parent, install_path, script) {
        Ok(()) => CliOutcome::Ready(Ok(())),
        #[cfg(target_os = "macos")]
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            install_launcher_macos_elevated(parent, install_path, script, cancel)
        }
        Err(source) => CliOutcome::Ready(Err(CliError::Io {
            action: format!("could not write {}", install_path.display()),
            source,
        })),
    }
}

fn write_launcher_direct(parent: &Path, install_path: &Path, script: &str) -> io::Result<()> {
    fs::create_dir_all(parent)?;
    let tmp_name = format!(".{COMMAND_NAME}.tmp.{}", std::process::id());
    let tmp_path = parent.join(tmp_name);
    fs::write(&tmp_path, script.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        if let Err(err) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    if let Err(err) = fs::rename(&tmp_path, install_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(all(test, unix))]
fn uninstall_at_path(install_path: &Path) -> Result<(), CliError> {
    let cancel = AtomicBool::new(false);
    match uninstall_at_path_cancellable(install_path, &cancel) {
        CliOutcome::Ready(res) => res,
        CliOutcome::Cancelled => Err(CliError::Command("cancelled".to_owned())),
    }
}

fn uninstall_at_path_cancellable(install_path: &Path, cancel: &AtomicBool) -> CliOutcome<()> {
    if cancel.load(Ordering::Relaxed) {
        return CliOutcome::Cancelled;
    }
    match inspect_file(install_path) {
        FileInspection::Missing => return CliOutcome::Ready(Err(CliError::NotInstalled)),
        FileInspection::Unmanaged => {
            return CliOutcome::Ready(Err(CliError::Conflict(install_path.to_path_buf())));
        }
        FileInspection::Managed { .. } => {}
    }

    match fs::remove_file(install_path) {
        Ok(()) => {
            #[cfg(windows)]
            {
                let companion_path = install_path.with_file_name(COMMAND_NAME);
                if matches!(
                    inspect_file(&companion_path),
                    FileInspection::Managed { .. }
                ) {
                    let _ = fs::remove_file(&companion_path);
                }
            }
            cleanup_windows_user_path(install_path, cancel);
            CliOutcome::Ready(Ok(()))
        }
        #[cfg(target_os = "macos")]
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            uninstall_launcher_macos_elevated(install_path, cancel)
        }
        Err(source) => CliOutcome::Ready(Err(CliError::Io {
            action: format!("could not remove {}", install_path.display()),
            source,
        })),
    }
}

#[cfg(any(target_os = "macos", windows, test))]
enum CommandRun {
    Completed(std::process::Output),
    Cancelled,
}

#[cfg(any(target_os = "macos", windows, test))]
fn run_command_cancellable(
    cmd: &mut std::process::Command,
    cancel: &AtomicBool,
) -> io::Result<CommandRun> {
    use std::process::Stdio;

    if cancel.load(Ordering::Relaxed) {
        return Ok(CommandRun::Cancelled);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout_handle = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = io::Read::read_to_end(&mut out, &mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = io::Read::read_to_end(&mut err, &mut buf);
            buf
        })
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(handle) = stdout_handle {
                let _ = handle.join();
            }
            if let Some(handle) = stderr_handle {
                let _ = handle.join();
            }
            return Ok(CommandRun::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            let stdout = stdout_handle
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            let stderr = stderr_handle
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            return Ok(CommandRun::Completed(std::process::Output {
                status,
                stdout,
                stderr,
            }));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(any(target_os = "macos", test))]
fn applescript_string_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn create_staging_script(script: &str) -> Result<PathBuf, CliError> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let tmp_dir = std::env::temp_dir();
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());

    for attempt in 0u32..32 {
        let candidate = tmp_dir.join(format!(
            "reviewable-{COMMAND_NAME}-install-{pid}-{nanos}-{attempt}.sh"
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(source) = file.write_all(script.as_bytes()) {
                    let _ = fs::remove_file(&candidate);
                    return Err(CliError::Io {
                        action: format!(
                            "could not write temporary script at {}",
                            candidate.display()
                        ),
                        source,
                    });
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(CliError::Io {
                    action: format!(
                        "could not stage temporary script at {}",
                        candidate.display()
                    ),
                    source,
                });
            }
        }
    }

    Err(CliError::Command(
        "Could not allocate a unique temporary file for elevated installation.".to_owned(),
    ))
}

#[cfg(target_os = "macos")]
fn install_launcher_macos_elevated(
    parent: &Path,
    install_path: &Path,
    script: &str,
    cancel: &AtomicBool,
) -> CliOutcome<()> {
    let parent_str = match validated_path_str(parent) {
        Ok(text) => text,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let install_str = match validated_path_str(install_path) {
        Ok(text) => text,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let tmp_path = match create_staging_script(script) {
        Ok(path) => path,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let tmp_str = match validated_path_str(&tmp_path) {
        Ok(text) => text.to_owned(),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return CliOutcome::Ready(Err(err));
        }
    };

    let shell_cmd = format!(
        "mkdir -p {} && install -m 0755 {} {}",
        shell_single_quote(parent_str),
        shell_single_quote(&tmp_str),
        shell_single_quote(install_str),
    );
    let result = run_macos_admin_shell(&shell_cmd, cancel);
    let _ = fs::remove_file(&tmp_path);
    result
}

#[cfg(target_os = "macos")]
fn uninstall_launcher_macos_elevated(install_path: &Path, cancel: &AtomicBool) -> CliOutcome<()> {
    let install_str = match validated_path_str(install_path) {
        Ok(text) => text,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let shell_cmd = format!("rm -f {}", shell_single_quote(install_str));
    run_macos_admin_shell(&shell_cmd, cancel)
}

#[cfg(target_os = "macos")]
fn run_macos_admin_shell(shell_cmd: &str, cancel: &AtomicBool) -> CliOutcome<()> {
    let escaped = applescript_string_escape(shell_cmd);
    let script = format!("do shell script \"{escaped}\" with administrator privileges");
    let mut cmd = std::process::Command::new("osascript");
    cmd.arg("-e").arg(&script);
    let output = match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) => output,
        Ok(CommandRun::Cancelled) => return CliOutcome::Cancelled,
        Err(source) => {
            return CliOutcome::Ready(Err(CliError::Io {
                action: "could not run osascript for administrator authorization".to_owned(),
                source,
            }));
        }
    };
    if output.status.success() {
        CliOutcome::Ready(Ok(()))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            CliOutcome::Ready(Err(CliError::Command(
                "Administrator authorization was canceled or failed.".to_owned(),
            )))
        } else {
            CliOutcome::Ready(Err(CliError::Command(format!(
                "Administrator authorization failed: {stderr}"
            ))))
        }
    }
}

#[cfg(windows)]
fn ensure_windows_user_path(install_path: &Path, cancel: &AtomicBool) -> CliOutcome<PathUpdate> {
    use std::os::windows::process::CommandExt as _;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Some(dir) = install_path.parent() else {
        return CliOutcome::Ready(Ok(PathUpdate::Unchanged));
    };
    let dir_str = match validated_path_str(dir) {
        Ok(text) => text,
        Err(err) => return CliOutcome::Ready(Err(err)),
    };
    let ps_script = "\
$dir = $env:REVIEWABLE_CLI_DIR.TrimEnd('\\'); \
$cur = [Environment]::GetEnvironmentVariable('Path', 'User'); \
$parts = @(); \
if ($cur) { $parts = $cur -split ';' | Where-Object { $_ -ne '' } }; \
$exists = $false; \
foreach ($p in $parts) { if ($p.TrimEnd('\\').Equals($dir, [System.StringComparison]::OrdinalIgnoreCase)) { $exists = $true; break } }; \
if (-not $exists) { \
  $next = ($parts + $dir) -join ';'; \
  [Environment]::SetEnvironmentVariable('Path', $next, 'User'); \
  Write-Output 'ADDED' \
} else { \
  Write-Output 'UNCHANGED' \
}";

    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .env("REVIEWABLE_CLI_DIR", dir_str)
        .creation_flags(CREATE_NO_WINDOW);
    let output = match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) => output,
        Ok(CommandRun::Cancelled) => return CliOutcome::Cancelled,
        Err(source) => {
            return CliOutcome::Ready(Err(CliError::Io {
                action: "could not update User PATH via PowerShell".to_owned(),
                source,
            }));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return CliOutcome::Ready(Err(CliError::Command(format!(
            "Failed to update User PATH: {stderr}"
        ))));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.trim() == "ADDED" {
        CliOutcome::Ready(Ok(PathUpdate::AddedToUserPath))
    } else {
        CliOutcome::Ready(Ok(PathUpdate::Unchanged))
    }
}

#[cfg(windows)]
fn cleanup_windows_user_path(install_path: &Path, cancel: &AtomicBool) {
    use std::os::windows::process::CommandExt as _;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Some(dir) = install_path.parent() else {
        return;
    };
    let is_empty = fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none());
    if !is_empty {
        return;
    }
    let Some(dir_str) = dir.to_str() else {
        return;
    };
    let ps_script = "\
$dir = $env:REVIEWABLE_CLI_DIR.TrimEnd('\\'); \
$cur = [Environment]::GetEnvironmentVariable('Path', 'User'); \
if (-not $cur) { exit 0 }; \
$parts = $cur -split ';' | Where-Object { $_ -ne '' -and -not $_.TrimEnd('\\').Equals($dir, [System.StringComparison]::OrdinalIgnoreCase) }; \
[Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')";
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .env("REVIEWABLE_CLI_DIR", dir_str)
        .creation_flags(CREATE_NO_WINDOW);
    let _ = run_command_cancellable(&mut cmd, cancel);
    let _ = fs::remove_dir(dir);
}

#[cfg(not(windows))]
fn cleanup_windows_user_path(_install_path: &Path, _cancel: &AtomicBool) {}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::ffi::OsStr;
    #[cfg(unix)]
    use std::fs;
    use std::path::Path;
    use std::path::PathBuf;

    #[cfg(unix)]
    use super::COMMAND_NAME;
    use super::CliError;
    #[cfg(unix)]
    use super::CliStatus;
    use super::LaunchTarget;
    #[cfg(unix)]
    use super::PathMembership;
    use super::StartupAction;
    use super::applescript_string_escape;
    use super::detect_macos_app_bundle;
    #[cfg(unix)]
    use super::inspect_with;
    #[cfg(unix)]
    use super::install_to_path;
    use super::parse_managed_target;
    use super::parse_startup_args;
    use super::render_unix_script;
    #[cfg(unix)]
    use super::render_windows_posix_script;
    use super::render_windows_script;
    use super::shell_single_quote;
    #[cfg(unix)]
    use super::uninstall_at_path;

    #[test]
    fn codex_log_has_a_separate_destination_and_respects_option_boundaries() {
        assert_eq!(
            parse_startup_args(["--codex-log", "session log.txt", "."]),
            StartupAction::LogCodex {
                path: Some(".".into()),
                file: "session log.txt".into()
            }
        );
        assert_eq!(
            parse_startup_args(["--", "--codex-log"]),
            StartupAction::LaunchGui {
                path: Some("--codex-log".into())
            }
        );
        for invalid in [
            &["--codex-log"][..],
            &["--codex-log", "--version"],
            &["--codex-log", "a", "--codex-log", "b"],
            &["--open-detached", "--codex-log", "a"],
        ] {
            assert!(matches!(
                parse_startup_args(invalid),
                StartupAction::InvalidArg(_)
            ));
        }
    }

    #[test]
    fn startup_args_handle_gui_flags_and_macos_psn() {
        assert_eq!(
            parse_startup_args(std::iter::empty::<&str>()),
            StartupAction::LaunchGui { path: None }
        );
        assert_eq!(
            parse_startup_args(["-psn_0_123456"]),
            StartupAction::LaunchGui { path: None }
        );
        assert_eq!(
            parse_startup_args(["/tmp/repo"]),
            StartupAction::LaunchGui {
                path: Some("/tmp/repo".to_owned()),
            }
        );
        assert_eq!(
            parse_startup_args(["--", "-weird-dir"]),
            StartupAction::LaunchGui {
                path: Some("-weird-dir".to_owned()),
            }
        );
        assert_eq!(
            parse_startup_args(["--open-detached", "/tmp/repo"]),
            StartupAction::LaunchDetached {
                path: Some("/tmp/repo".to_owned()),
            }
        );
        assert_eq!(
            parse_startup_args(["--open-detached", "--", "-weird-dir"]),
            StartupAction::LaunchDetached {
                path: Some("-weird-dir".to_owned()),
            }
        );
        assert_eq!(
            parse_startup_args(["--install-cli"]),
            StartupAction::InstallCli
        );
        assert_eq!(
            parse_startup_args(["--uninstall-cli"]),
            StartupAction::UninstallCli
        );
        assert_eq!(
            parse_startup_args(["--cli-status"]),
            StartupAction::CliStatus
        );
        assert_eq!(parse_startup_args(["--help"]), StartupAction::PrintHelp);
        assert_eq!(parse_startup_args(["-V"]), StartupAction::PrintVersion);
        assert!(matches!(
            parse_startup_args(["--unknown-flag"]),
            StartupAction::InvalidArg(_)
        ));
        assert!(matches!(
            parse_startup_args(["first", "second"]),
            StartupAction::InvalidArg(_)
        ));
    }

    #[test]
    fn detects_macos_app_bundle_only_for_standard_bundle_layout() {
        assert_eq!(
            detect_macos_app_bundle(Path::new(
                "/Applications/Reviewable.app/Contents/MacOS/reviewable"
            )),
            Some(PathBuf::from("/Applications/Reviewable.app"))
        );
        assert_eq!(
            detect_macos_app_bundle(Path::new("/usr/bin/reviewable")),
            None
        );
        assert_eq!(
            detect_macos_app_bundle(Path::new("/tmp/Reviewable/Contents/MacOS/reviewable")),
            None
        );
    }

    #[test]
    fn shell_and_applescript_escaping_handle_special_characters() {
        assert_eq!(
            shell_single_quote("/Users/O'Brien/Reviewable.app"),
            "'/Users/O'\\''Brien/Reviewable.app'"
        );
        assert_eq!(
            applescript_string_escape(r#"install "a\b""#),
            r#"install \"a\\b\""#
        );
    }

    #[test]
    fn windows_script_contains_managed_marker_and_escapes_percent() {
        let target = LaunchTarget::from_executable(PathBuf::from(
            r"C:\Users\100%dev\Reviewable\reviewable.exe",
        ));
        let script = render_windows_script(&target, "0.0.3").unwrap();
        assert_eq!(
            parse_managed_target(Path::new(r"C:\Users\dev\bin\revw.cmd"), &script),
            Some(PathBuf::from(r"C:\Users\100%dev\Reviewable\reviewable.exe"))
        );
        assert!(script.contains("100%%dev"));
        assert!(script.contains("if not defined TARGET_ARG set \"TARGET_ARG=%CD%\""));
        assert!(
            script.contains("\"%TARGET_BIN%\" --open-detached -- \"%TARGET_ARG%\""),
            "Windows launcher must detach natively without spawning a console via `start`"
        );
        assert!(
            !script.contains("start \"\""),
            "Windows launcher must not use cmd `start` which attaches a console window"
        );
        assert!(
            script.contains("goto run_wait") && script.contains(":run_wait"),
            "Windows launcher must exit outside `if (...)` so %ERRORLEVEL% reflects reviewable.exe"
        );
        assert!(
            script.contains("goto unknown_opt")
                && script.contains("setlocal EnableDelayedExpansion")
                && script.contains("!FIRST_ARG!")
                && !script.contains("unknown option: %~1"),
            "Windows launcher must print unknown options via delayed expansion to prevent cmd metacharacter injection"
        );

        let relative_script =
            "@echo off\r\n:: reviewable-cli-managed\r\n:: target: %~dp0..\\reviewable.exe\r\n";
        assert_eq!(
            parse_managed_target(Path::new("/opt/Reviewable/bin/revw.cmd"), relative_script),
            Some(PathBuf::from("/opt/Reviewable/reviewable.exe"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn legacy_schema_managed_launcher_is_reported_outdated() {
        use std::os::unix::fs::PermissionsExt as _;

        let root =
            std::env::temp_dir().join(format!("reviewable-cli-schema-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_exe = root.join("reviewable-bin");
        fs::write(&fake_exe, "#!/bin/sh\nexit 0\n").unwrap();
        let install_path = bin_dir.join(COMMAND_NAME);
        fs::write(
            &install_path,
            format!(
                "#!/bin/sh\n# reviewable-cli-managed\n# target: {}\n",
                fake_exe.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&install_path, fs::Permissions::from_mode(0o755)).unwrap();

        let target = LaunchTarget::from_executable(fake_exe);
        let path_env = std::env::join_paths([&bin_dir]).unwrap();
        let status = inspect_with(&target, &install_path, &[], Some(&path_env));
        assert!(
            matches!(status, CliStatus::Outdated { .. }),
            "legacy schema-1 launcher should prompt an update, got {status:?}"
        );
        assert!(
            super::format_status_text(&status).contains("older launcher template"),
            "status text should explain template upgrade when target path matches"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_paths_with_newlines() {
        let target = LaunchTarget::from_executable(PathBuf::from("/tmp/bad\npath/reviewable"));
        assert!(matches!(
            render_unix_script(&target, "0.0.3"),
            Err(CliError::UnsupportedPath(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn install_inspect_update_conflict_and_uninstall_lifecycle() {
        use std::os::unix::fs::PermissionsExt as _;

        let root =
            std::env::temp_dir().join(format!("reviewable-cli-lifecycle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bin_dir = root.join("bin");
        let early_dir = root.join("early");
        let fake_exe = root.join("reviewable-bin");
        let moved_exe = root.join("reviewable-bin-v2");
        fs::create_dir_all(&early_dir).unwrap();
        fs::write(&fake_exe, "#!/bin/sh\nexit 0\n").unwrap();
        fs::write(&moved_exe, "#!/bin/sh\nexit 0\n").unwrap();

        let install_path = bin_dir.join(COMMAND_NAME);
        let target_v1 = LaunchTarget::from_executable(fake_exe);
        let target_v2 = LaunchTarget::from_executable(moved_exe);
        let path_with_bin = std::env::join_paths([&early_dir, &bin_dir]).unwrap();

        // Initially not installed.
        let status = inspect_with(&target_v1, &install_path, &[], Some(&path_with_bin));
        assert_eq!(
            status,
            CliStatus::NotInstalled {
                install_path: install_path.clone(),
                path_membership: PathMembership::OnPath,
            }
        );

        // Install and verify Installed status.
        let outcome = install_to_path(&target_v1, &install_path, Some(&path_with_bin)).unwrap();
        assert_eq!(outcome.install_path, install_path);
        assert_eq!(outcome.path_membership, PathMembership::OnPath);
        let status = inspect_with(&target_v1, &install_path, &[], Some(&path_with_bin));
        assert!(matches!(
            status,
            CliStatus::Installed {
                path_membership: PathMembership::OnPath,
                shadowed_by: None,
                ..
            }
        ));

        // When binary moves, status becomes Outdated.
        let outdated = inspect_with(&target_v2, &install_path, &[], Some(&path_with_bin));
        assert!(matches!(outdated, CliStatus::Outdated { .. }));

        // Another revw earlier in PATH is flagged as shadowed_by.
        let shadow = early_dir.join(COMMAND_NAME);
        fs::write(&shadow, "#!/bin/sh\necho other\n").unwrap();
        fs::set_permissions(&shadow, fs::Permissions::from_mode(0o755)).unwrap();
        let shadowed = inspect_with(&target_v1, &install_path, &[], Some(&path_with_bin));
        assert!(matches!(
            shadowed,
            CliStatus::Installed {
                shadowed_by: Some(ref p),
                ..
            } if p == &shadow
        ));
        fs::remove_file(&shadow).unwrap();

        // Uninstall removes the managed script cleanly.
        uninstall_at_path(&install_path).unwrap();
        assert!(!install_path.exists());

        // An unmanaged file at install_path reports Conflict and uninstall refuses to remove it.
        fs::write(&install_path, "#!/bin/sh\necho foreign\n").unwrap();
        fs::set_permissions(&install_path, fs::Permissions::from_mode(0o755)).unwrap();
        let conflict = inspect_with(&target_v1, &install_path, &[], Some(&path_with_bin));
        assert_eq!(
            conflict,
            CliStatus::Conflict {
                install_path: install_path.clone(),
                existing_path: install_path.clone(),
            }
        );
        assert!(matches!(
            uninstall_at_path(&install_path),
            Err(CliError::Conflict(_))
        ));
        assert!(install_path.exists());

        let _ = fs::remove_dir_all(&root);
    }

    /// Retries `Command::output` on transient Linux `ETXTBSY` ("Text file busy")
    /// errors that occur when another parallel test thread forks while a freshly
    /// written test script file descriptor is still closing.
    #[cfg(unix)]
    fn run_output_retry_etxtbsy(cmd: &mut std::process::Command) -> std::process::Output {
        for attempt in 0..10 {
            match cmd.output() {
                Ok(output) => return output,
                Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 9 => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(err) => panic!("failed to run test script: {err}"),
            }
        }
        unreachable!("loop returns or panics on final attempt")
    }

    #[cfg(unix)]
    #[test]
    fn generated_unix_script_launches_cwd_and_explicit_paths() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;

        let root = std::env::temp_dir().join(format!("reviewable-cli-exec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let work_dir = root.join("my repo");
        let sub_dir = work_dir.join("sub dir");
        let dash_dir = work_dir.join("-dash");
        fs::create_dir_all(&sub_dir).unwrap();
        fs::create_dir_all(&dash_dir).unwrap();

        let args_log = root.join("args.txt");
        let fake_bin = root.join("reviewable");
        fs::write(
            &fake_bin,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n",
                shell_single_quote(&args_log.display().to_string())
            ),
        )
        .unwrap();
        fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).unwrap();

        let install_path = root.join("bin").join(COMMAND_NAME);
        let target = LaunchTarget::from_executable(fake_bin);
        install_to_path(&target, &install_path, None).unwrap();

        // --version and --help exit cleanly without launching the GUI.
        let version_out = run_output_retry_etxtbsy(Command::new(&install_path).arg("--version"));
        assert!(version_out.status.success());
        assert!(
            String::from_utf8_lossy(&version_out.stdout).starts_with(&format!("{COMMAND_NAME} "))
        );
        let help_out = run_output_retry_etxtbsy(Command::new(&install_path).arg("--help"));
        assert!(help_out.status.success());
        assert!(
            String::from_utf8_lossy(&help_out.stdout)
                .contains("Open Reviewable in the current folder")
        );

        // Bare `revw --wait` passes the current working directory.
        let out = run_output_retry_etxtbsy(
            Command::new(&install_path)
                .arg("--wait")
                .current_dir(&work_dir),
        );
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let recorded = fs::read_to_string(&args_log).unwrap();
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines.first().copied(), Some("--"));
        assert_eq!(
            lines.get(1).map(PathBuf::from),
            Some(fs::canonicalize(&work_dir).unwrap())
        );

        // Relative path argument resolves against current working directory.
        let out = run_output_retry_etxtbsy(
            Command::new(&install_path)
                .args(["--wait", "sub dir"])
                .current_dir(&work_dir),
        );
        assert!(out.status.success());
        let recorded = fs::read_to_string(&args_log).unwrap();
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines.first().copied(), Some("--"));
        assert_eq!(
            lines.get(1).map(PathBuf::from),
            Some(fs::canonicalize(&sub_dir).unwrap())
        );

        // Dash-prefixed directory after `--` resolves safely.
        let out = run_output_retry_etxtbsy(
            Command::new(&install_path)
                .args(["--wait", "--", "-dash"])
                .current_dir(&work_dir),
        );
        assert!(out.status.success());
        let recorded = fs::read_to_string(&args_log).unwrap();
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines.first().copied(), Some("--"));
        assert_eq!(
            lines.get(1).map(PathBuf::from),
            Some(fs::canonicalize(&dash_dir).unwrap())
        );

        // Unknown flag exits non-zero.
        let bad = run_output_retry_etxtbsy(Command::new(&install_path).arg("--not-a-flag"));
        assert!(!bad.status.success());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn generated_unix_script_detaches_by_default_and_reports_missing_path() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;

        let root =
            std::env::temp_dir().join(format!("reviewable-cli-detach-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let work_dir = root.join("work");
        fs::create_dir_all(&work_dir).unwrap();

        let args_log = root.join("args.txt");
        let fake_bin = root.join("reviewable");
        fs::write(
            &fake_bin,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n",
                shell_single_quote(&args_log.display().to_string())
            ),
        )
        .unwrap();
        fs::set_permissions(&fake_bin, fs::Permissions::from_mode(0o755)).unwrap();

        let install_path = root.join("bin").join(COMMAND_NAME);
        let target = LaunchTarget::from_executable(fake_bin);
        install_to_path(&target, &install_path, None).unwrap();

        let detached =
            run_output_retry_etxtbsy(Command::new(&install_path).current_dir(&work_dir)).status;
        assert!(detached.success());
        let mut got = None;
        for _ in 0..40 {
            if let Ok(text) = fs::read_to_string(&args_log)
                && !text.trim().is_empty()
            {
                let lines: Vec<&str> = text.lines().collect();
                assert_eq!(lines.first().copied(), Some("--"));
                got = lines.get(1).map(PathBuf::from);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(got, Some(fs::canonicalize(&work_dir).unwrap()));

        let missing = inspect_with(
            &target,
            &install_path,
            &[],
            Some(OsStr::new("/nonexistent")),
        );
        assert!(matches!(
            missing,
            CliStatus::Installed {
                path_membership: PathMembership::MissingFromPath,
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn write_wsl_stubs(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;

        let stub_bin = root.join("stub-bin");
        let fake_app_dir = root.join("app");
        let fake_app_bin = fake_app_dir.join("bin");
        fs::create_dir_all(&stub_bin).unwrap();
        fs::create_dir_all(&fake_app_bin).unwrap();

        let args_log = root.join("args.txt");
        let fake_exe = fake_app_dir.join("reviewable.exe");
        fs::write(
            &fake_exe,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\n",
                shell_single_quote(&args_log.display().to_string())
            ),
        )
        .unwrap();
        fs::set_permissions(&fake_exe, fs::Permissions::from_mode(0o755)).unwrap();

        let wslpath_stub = stub_bin.join("wslpath");
        fs::write(
            &wslpath_stub,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"-u\" ]; then\n\
                   printf '%s\\n' {}\n\
                 elif [ \"$1\" = \"-w\" ]; then\n\
                   win=$(printf '%s' \"$2\" | tr '/' '\\\\')\n\
                   printf '\\\\\\\\wsl.localhost\\\\Ubuntu%s\\n' \"$win\"\n\
                 fi\n",
                shell_single_quote(&fake_exe.display().to_string())
            ),
        )
        .unwrap();
        fs::set_permissions(&wslpath_stub, fs::Permissions::from_mode(0o755)).unwrap();

        (stub_bin, fake_app_bin, args_log)
    }

    #[cfg(unix)]
    #[test]
    fn windows_posix_companion_translates_paths_via_wslpath() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;

        let root = std::env::temp_dir().join(format!("reviewable-cli-wsl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let work_dir = root.join("my repo");
        let sub_dir = work_dir.join("sub");
        fs::create_dir_all(&sub_dir).unwrap();
        let (stub_bin, fake_app_bin, args_log) = write_wsl_stubs(&root);

        let target = LaunchTarget::from_executable(PathBuf::from(
            r"C:\Users\ada\AppData\Local\Programs\Reviewable\reviewable.exe",
        ));
        let script = render_windows_posix_script(&target, "0.0.3").unwrap();
        assert!(!script.contains('\r'), "WSL shim must use LF line endings");
        assert_eq!(
            parse_managed_target(Path::new("/mnt/c/Reviewable/bin/revw"), &script),
            Some(PathBuf::from(
                r"C:\Users\ada\AppData\Local\Programs\Reviewable\reviewable.exe"
            ))
        );

        let revw_path = root.join("revw");
        fs::write(&revw_path, &script).unwrap();
        fs::set_permissions(&revw_path, fs::Permissions::from_mode(0o755)).unwrap();

        let test_path = format!(
            "{}:{}",
            stub_bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );

        let out = run_output_retry_etxtbsy(
            Command::new(&revw_path)
                .arg("--wait")
                .env("PATH", &test_path)
                .current_dir(&work_dir),
        );
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let expected_cwd = format!(
            r"\\wsl.localhost\Ubuntu{}",
            fs::canonicalize(&work_dir)
                .unwrap()
                .to_string_lossy()
                .replace('/', "\\")
        );
        assert_eq!(
            fs::read_to_string(&args_log).unwrap().trim(),
            format!("--\n{expected_cwd}")
        );

        let out = run_output_retry_etxtbsy(
            Command::new(&revw_path)
                .args([r"C:\work\repo"])
                .env("PATH", &test_path)
                .current_dir(&work_dir),
        );
        assert!(out.status.success());
        assert_eq!(
            fs::read_to_string(&args_log).unwrap().trim(),
            "--open-detached\n--\nC:\\work\\repo"
        );

        let packaged_src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("packaging")
            .join("windows")
            .join("revw");
        let packaged_text = fs::read_to_string(&packaged_src).unwrap();
        assert!(
            !packaged_text.contains('\r'),
            "packaging/windows/revw must use LF line endings for WSL"
        );
        let packaged_copy = fake_app_bin.join("revw");
        fs::write(&packaged_copy, &packaged_text).unwrap();
        fs::set_permissions(&packaged_copy, fs::Permissions::from_mode(0o755)).unwrap();

        let out = run_output_retry_etxtbsy(
            Command::new(&packaged_copy)
                .args(["--wait", "sub"])
                .env("PATH", &test_path)
                .current_dir(&work_dir),
        );
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let expected_sub = format!(
            r"\\wsl.localhost\Ubuntu{}",
            fs::canonicalize(&sub_dir)
                .unwrap()
                .to_string_lossy()
                .replace('/', "\\")
        );
        assert_eq!(
            fs::read_to_string(&args_log).unwrap().trim(),
            format!("--\n{expected_sub}")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn cancellable_command_completes_or_terminates_child_when_cancelled() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        use std::sync::atomic::Ordering;

        let no_cancel = AtomicBool::new(false);
        let mut echo_cmd = std::process::Command::new("sh");
        echo_cmd.args(["-c", "printf hello"]);
        match super::run_command_cancellable(&mut echo_cmd, &no_cancel).unwrap() {
            super::CommandRun::Completed(output) => {
                assert!(output.status.success());
                assert_eq!(output.stdout, b"hello");
            }
            super::CommandRun::Cancelled => panic!("un-cancelled command must complete"),
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&cancel);
        let killer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            trigger.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("30");
        let outcome = super::run_command_cancellable(&mut cmd, &cancel).unwrap();
        let elapsed = started.elapsed();
        killer.join().unwrap();
        assert!(
            matches!(outcome, super::CommandRun::Cancelled),
            "cancelled child process should report Cancelled"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "cancelled child should terminate promptly, took {elapsed:?}"
        );
    }
}
