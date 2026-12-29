//! SourceKit-LSP for a trusted Swift package.
//!
//! The binary is looked up on the host. Reviewable does not ship `swiftc` or
//! `sourcekit-lsp`, and it does not download a toolchain. Syntax navigation
//! stays in place when the server is missing.

use crate::analysis::{DriveError, Server};
use crate::diagnostics::{Level, event, scope};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::ChildStderr;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;

use crate::analysis::AnalysisOutcome;
use crate::analysis::AnalysisProgress;
use crate::analysis::AnalysisStage;
use crate::analysis::AnalyzerKind;
use crate::symbols::AnalysisQuery;
use crate::symbols::SemanticLink;

/// Host operating system used for toolchain lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostOs {
    MacOs,
    Linux,
    Windows,
}

/// Inputs for [`resolve_sourcekit`]. Tests fill this without a real toolchain.
#[derive(Clone, Debug)]
pub(crate) struct LookupHost {
    pub(crate) os: HostOs,
    pub(crate) path_var: Option<OsString>,
    pub(crate) local_app_data: Option<PathBuf>,
    pub(crate) program_files: Option<PathBuf>,
    pub(crate) xcrun_sourcekit: Option<PathBuf>,
}

impl LookupHost {
    pub(crate) fn current() -> Self {
        Self {
            os: current_os(),
            path_var: std::env::var_os("PATH"),
            local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            program_files: std::env::var_os("ProgramFiles").map(PathBuf::from),
            xcrun_sourcekit: None,
        }
    }
}

const fn current_os() -> HostOs {
    if cfg!(target_os = "macos") {
        HostOs::MacOs
    } else if cfg!(windows) {
        HostOs::Windows
    } else {
        HostOs::Linux
    }
}

fn lsp_file_name(os: HostOs) -> &'static str {
    match os {
        HostOs::Windows => "sourcekit-lsp.exe",
        HostOs::MacOs | HostOs::Linux => "sourcekit-lsp",
    }
}

fn swift_file_name(os: HostOs) -> &'static str {
    match os {
        HostOs::Windows => "swift.exe",
        HostOs::MacOs | HostOs::Linux => "swift",
    }
}

const BUILD_FILES: &[&str] = &["Package.swift", "buildServer.json", "compile_commands.json"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwiftBuild {
    Package,
    Other,
    Absent,
}

fn skip_swift_walk(name: &str) -> bool {
    crate::worktree::skip_dir(name) || name == ".build" || name == ".swiftpm"
}

/// Prefer a package over other build descriptions so the trust prompt mentions plugins.
pub(crate) fn checkout_build(root: &Path, cancel: &AtomicBool) -> SwiftBuild {
    let mut found = SwiftBuild::Absent;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return SwiftBuild::Absent;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return SwiftBuild::Absent;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let filename = entry.file_name();
            let Some(name) = filename.to_str() else {
                continue;
            };
            if kind.is_dir() && !skip_swift_walk(name) {
                stack.push(entry.path());
            } else if kind.is_file() && BUILD_FILES.contains(&name) {
                if name == "Package.swift" {
                    return SwiftBuild::Package;
                }
                found = SwiftBuild::Other;
            }
        }
    }
    found
}

pub(crate) fn revision_build(root: &Path, rev: &str, cancel: &AtomicBool) -> SwiftBuild {
    match crate::git::revision_file(root, rev, BUILD_FILES, skip_swift_walk, cancel) {
        Some("Package.swift") => SwiftBuild::Package,
        Some(_) => SwiftBuild::Other,
        None => SwiftBuild::Absent,
    }
}

/// Status sentence when a trusted Swift package cannot find the server.
pub(crate) fn missing_sourcekit_message(os: HostOs) -> String {
    match os {
        HostOs::Windows => "sourcekit-lsp was not found. Install the Swift toolchain from swift.org. Indexing a package also needs Visual Studio 2022 with the MSVC v143 toolset and a Windows SDK. Syntax color does not need those. File names still work.".to_owned(),
        HostOs::MacOs | HostOs::Linux => "sourcekit-lsp was not found. Install a Swift 6.1 or newer toolchain so sourcekit-lsp is available. File names still work.".to_owned(),
    }
}

pub(crate) fn resolve_sourcekit(host: &LookupHost) -> Option<PathBuf> {
    match host.os {
        HostOs::MacOs => resolve_macos(host),
        HostOs::Linux => resolve_linux(host),
        HostOs::Windows => resolve_windows(host),
    }
}

fn resolve_macos(host: &LookupHost) -> Option<PathBuf> {
    if let Some(path) = &host.xcrun_sourcekit
        && usable_lsp(path, host.os)
    {
        return Some(path.clone());
    }
    find_on_path(host)
}

fn resolve_linux(host: &LookupHost) -> Option<PathBuf> {
    find_on_path(host)
}

fn resolve_windows(host: &LookupHost) -> Option<PathBuf> {
    if let Some(path) = find_on_path(host) {
        return Some(path);
    }
    windows_toolchain_lsp(
        host.local_app_data.as_deref(),
        &["Programs", "Swift", "Toolchains"],
    )
    .or_else(|| windows_toolchain_lsp(host.program_files.as_deref(), &["Swift", "Toolchains"]))
}

fn windows_toolchain_lsp(base: Option<&Path>, suffix: &[&str]) -> Option<PathBuf> {
    let mut dir = base?.to_path_buf();
    for part in suffix {
        dir.push(part);
    }
    let entries = fs::read_dir(&dir).ok()?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let candidate = entry
            .path()
            .join("usr")
            .join("bin")
            .join("sourcekit-lsp.exe");
        if usable_lsp(&candidate, HostOs::Windows) {
            let version = toolchain_dir_version(&entry.file_name().to_string_lossy());
            found.push((version, candidate));
        }
    }
    found
        .into_iter()
        .max_by_key(|(version, _)| *version)
        .map(|(_, path)| path)
}

fn toolchain_dir_version(name: &str) -> (u32, u32, u32) {
    let core = name.split('+').next().unwrap_or(name);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn find_on_path(host: &LookupHost) -> Option<PathBuf> {
    std::env::split_paths(host.path_var.as_ref()?)
        .map(|dir| dir.join(lsp_file_name(host.os)))
        .find(|path| usable_lsp(path, host.os))
}

fn usable_lsp(path: &Path, os: HostOs) -> bool {
    if !path.is_file() {
        return false;
    }
    path.parent()
        .is_some_and(|dir| dir.join(swift_file_name(os)).is_file())
}

/// Look up the host `sourcekit-lsp`, including `xcrun` on macOS.
pub(crate) fn resolve_sourcekit_on_host(cancel: &AtomicBool) -> Option<PathBuf> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut host = LookupHost::current();
    if host.os == HostOs::MacOs {
        host.xcrun_sourcekit = xcrun_sourcekit(cancel);
    }
    resolve_sourcekit(&host)
}

fn xcrun_sourcekit(cancel: &AtomicBool) -> Option<PathBuf> {
    let mut cmd = Command::new("xcrun");
    cmd.args(["--find", "sourcekit-lsp"]);
    match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) if output.status.success() => {
            let text = String::from_utf8(output.stdout).ok()?;
            let path = PathBuf::from(text.trim());
            path.is_file().then_some(path)
        }
        _ => None,
    }
}

enum CommandRun {
    Completed(std::process::Output),
    Cancelled,
}

fn run_command_cancellable(
    cmd: &mut Command,
    cancel: &AtomicBool,
) -> Result<CommandRun, std::io::Error> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(CommandRun::Cancelled);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(CommandRun::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = std::io::Read::read_to_end(&mut out, &mut stdout);
            }
            if let Some(mut err) = child.stderr.take() {
                let _ = std::io::Read::read_to_end(&mut err, &mut stderr);
            }
            return Ok(CommandRun::Completed(std::process::Output {
                status,
                stdout,
                stderr,
            }));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn toolchain_version_ok(bin: &Path, cancel: &AtomicBool) -> Result<bool, AnalysisOutcome> {
    let Some(swift) = bin
        .parent()
        .map(|dir| dir.join(swift_file_name(current_os())))
        .filter(|path| path.is_file())
    else {
        return Ok(false);
    };
    let mut cmd = Command::new(&swift);
    cmd.arg("--version");
    match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Cancelled) => Err(AnalysisOutcome::Cancelled),
        Ok(CommandRun::Completed(output)) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            Ok(swift_version_at_least(&text, 6, 1))
        }
        Err(_) => Ok(false),
    }
}

pub(crate) fn swift_version_at_least(text: &str, major: u32, minor: u32) -> bool {
    let lower = text.to_ascii_lowercase();
    let Some(index) = lower.find("swift version ") else {
        return false;
    };
    parse_semver_anywhere(&text[index..], major, minor)
}

fn parse_semver_anywhere(text: &str, major: u32, minor: u32) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_digit() {
            let start = index;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            if index < bytes.len() && bytes[index] == b'.' {
                let major_text = &text[start..index];
                index += 1;
                let minor_start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if minor_start < index
                    && let (Ok(found_major), Ok(found_minor)) = (
                        major_text.parse::<u32>(),
                        text[minor_start..index].parse::<u32>(),
                    )
                {
                    return found_major > major || (found_major == major && found_minor >= minor);
                }
            }
        } else {
            index += 1;
        }
    }
    false
}

pub(crate) fn scratch_path(root: &Path) -> PathBuf {
    let cache = directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
        .map_or_else(std::env::temp_dir, |dirs| dirs.cache_dir().to_path_buf());
    cache.join("sourcekit-lsp").join(root_key(root))
}

fn root_key(root: &Path) -> String {
    let text = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned();
    format!("{:016x}", fnv(text.as_bytes()))
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) fn background_preparation_mode(os: HostOs) -> &'static str {
    match os {
        HostOs::Windows => "noLazy",
        HostOs::MacOs | HostOs::Linux => "enabled",
    }
}

pub(crate) fn initialization_options(root: &Path, os: HostOs) -> Value {
    let scratch = scratch_path(root);
    json!({
        "backgroundIndexing": true,
        "backgroundPreparationMode": background_preparation_mode(os),
        "swiftPM": {
            "forceResolvedVersions": true,
            "scratchPath": scratch.to_string_lossy(),
        }
    })
}

/// Run SourceKit-LSP over Swift `queries` and return definition spans inside `root`.
pub(crate) fn index_with_hover<F>(
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    mut report: F,
    connection: &mut Option<crate::analysis::Conn>,
) -> AnalysisOutcome
where
    F: FnMut(AnalysisProgress),
{
    index_impl(
        root,
        files,
        queries,
        cancel,
        None,
        &mut report,
        Some(connection),
    )
}

#[cfg(test)]
pub(crate) fn index_with_sourcekit_command<F>(
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    command_override: Option<Command>,
    report: &mut F,
) -> AnalysisOutcome
where
    F: FnMut(AnalysisProgress),
{
    index_impl(root, files, queries, cancel, command_override, report, None)
}
fn index_impl<F>(
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    command_override: Option<Command>,
    report: &mut F,
    connection: Option<&mut Option<crate::analysis::Conn>>,
) -> AnalysisOutcome
where
    F: FnMut(AnalysisProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    report(progress(AnalysisStage::Locating, 0, None));
    let build = checkout_build(root, cancel);
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    if build == SwiftBuild::Absent {
        return AnalysisOutcome::Ready(Vec::new());
    }
    let command = if let Some(command) = command_override {
        command
    } else {
        let bin = match resolve_sourcekit_on_host(cancel) {
            Some(bin) => bin,
            None if cancel.load(Ordering::Relaxed) => return AnalysisOutcome::Cancelled,
            None => return AnalysisOutcome::Failed(missing_sourcekit_message(current_os())),
        };
        match toolchain_version_ok(&bin, cancel) {
            Ok(true) => {}
            Ok(false) => {
                return AnalysisOutcome::Failed(missing_sourcekit_message(current_os()));
            }
            Err(outcome) => return outcome,
        }
        Command::new(bin)
    };
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    report(progress(AnalysisStage::Starting, 0, None));
    let root = crate::analysis::analyzer_root(root);
    match drive(command, &root, files, queries, cancel, report, connection) {
        Ok(links) => AnalysisOutcome::Ready(links),
        Err(DriveError::Cancelled) => AnalysisOutcome::Cancelled,
        Err(DriveError::Failed(err)) => AnalysisOutcome::Failed(err),
    }
}

fn progress(stage: AnalysisStage, completed: usize, total: Option<usize>) -> AnalysisProgress {
    AnalysisProgress {
        stage,
        completed,
        total,
        analyzer: AnalyzerKind::Swift,
    }
}

fn drive<F>(
    mut command: Command,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
    connection: Option<&mut Option<crate::analysis::Conn>>,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    let scratch = scratch_path(root);
    let _ = fs::create_dir_all(&scratch);
    let _scope = scope("sourcekit-lsp", "start");
    let stderr_log = Arc::new(Mutex::new(String::new()));
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(root)
        .spawn()
        .inspect_err(|_| event(Level::Error, "sourcekit-lsp", "spawn_failed"))
        .map_err(|err| DriveError::Failed(format!("Could not start sourcekit-lsp: {err}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| DriveError::Failed("sourcekit-lsp closed stdin".to_owned()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DriveError::Failed("sourcekit-lsp closed stdout".to_owned()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| DriveError::Failed("sourcekit-lsp closed stderr".to_owned()))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || read_messages(stdout, &tx));
    let log = Arc::clone(&stderr_log);
    std::thread::spawn(move || collect_stderr(stderr, &log));
    let mut server = Server(child);
    let mut conn = Conn {
        writing: Arc::default(),
        stdin,
        rx,
        next: 1,
        stderr: stderr_log,
        index_progress_ended: false,
        index_tokens: HashSet::new(),
        active_progress: HashSet::new(),
        last_progress_at: None,
    };
    let result = server.during_indexing(cancel, Arc::clone(&conn.writing), || {
        let links = drive_conn(&mut conn, root, files, queries, cancel, report)?;
        if connection.is_none() {
            let _ = conn.request("shutdown", &json!(null));
            let _ = conn.notify("exit", &json!(null));
        }
        Ok(links)
    });
    if result.is_ok()
        && let Some(slot) = connection
    {
        *slot = Some(crate::analysis::Conn::from_sourcekit(
            server,
            conn.stdin,
            conn.rx,
            conn.next,
            conn.stderr,
        ));
        return result;
    }
    if matches!(&result, Err(DriveError::Failed(_))) {
        event(
            Level::Error,
            "sourcekit-lsp",
            if matches!(server.0.try_wait(), Ok(Some(_))) {
                "unexpected_exit"
            } else {
                "failed"
            },
        );
    }
    result
}

struct Conn {
    writing: Arc<Mutex<Option<Instant>>>,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<Value>,
    next: i64,
    stderr: Arc<Mutex<String>>,
    index_progress_ended: bool,
    index_tokens: HashSet<String>,
    active_progress: HashSet<String>,
    last_progress_at: Option<Instant>,
}

fn drive_conn<F>(
    conn: &mut Conn,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    initialize_server(conn, root, cancel)?;
    let sources: std::collections::HashMap<&str, &str> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    open_documents(conn, root, files, cancel)?;
    report(progress(AnalysisStage::LoadingWorkspace, 0, None));
    wait_until_ready(conn, cancel)?;
    query_definitions(conn, root, &sources, queries, cancel, report)
}

fn initialize_server(conn: &mut Conn, root: &Path, cancel: &AtomicBool) -> Result<(), DriveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    let root_uri = crate::analysis::file_uri(root).map_err(DriveError::Failed)?;
    let folder_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project");
    conn.request(
        "initialize",
        &json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "workspaceFolders": [{ "uri": root_uri, "name": folder_name }],
            "capabilities": {
                "window": { "workDoneProgress": true },
                "workspace": { "configuration": true }
            },
            "initializationOptions": initialization_options(root, current_os()),
        }),
    )
    .map_err(DriveError::Failed)?;
    let init = conn.wait_id(1, cancel, Duration::from_secs(60))?;
    if init.get("error").is_some() {
        return Err(DriveError::Failed(explain_failure(&stderr_text(
            &conn.stderr,
        ))));
    }
    conn.notify("initialized", &json!({}))
        .map_err(DriveError::Failed)
}

// Hover also needs the snapshot text of declaration-only files.
fn open_documents(
    conn: &mut Conn,
    root: &Path,
    files: &[(String, String)],
    cancel: &AtomicBool,
) -> Result<(), DriveError> {
    for (file, text) in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        let path = root.join(file);
        let uri = crate::analysis::file_uri(&path).map_err(DriveError::Failed)?;
        conn.notify(
            "textDocument/didOpen",
            &json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "swift",
                    "version": 1,
                    "text": text,
                }
            }),
        )
        .map_err(DriveError::Failed)?;
    }
    Ok(())
}

fn wait_until_ready(conn: &mut Conn, cancel: &AtomicBool) -> Result<(), DriveError> {
    // Cold indexing can take as long as a build. Cancel is the user's stop.
    // SourceKit-LSP titles index progress "Indexing" and prefixes the token
    // with "indexing". A prepare or package-reload task that ends first is
    // not readiness. Short indexes can finish inside the progress debounce
    // and emit nothing, so a quiet server with no progress becomes ready
    // after SOURCEKIT_PROGRESS_GRACE.
    const SOURCEKIT_PROGRESS_GRACE: Duration = Duration::from_secs(3);
    let start = Instant::now();
    let deadline = start + Duration::from_mins(30);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        if conn.index_progress_ended && conn.active_progress.is_empty() {
            return Ok(());
        }
        if conn.active_progress.is_empty() && conn.index_tokens.is_empty() {
            let quiet_since = conn.last_progress_at.unwrap_or(start);
            if Instant::now() >= quiet_since + SOURCEKIT_PROGRESS_GRACE {
                return Ok(());
            }
        }
        if Instant::now() >= deadline {
            return Err(DriveError::Failed(
                "Swift name resolution did not finish. File names still work.".to_owned(),
            ));
        }
        if !conn.drain(Duration::from_millis(200)) {
            return Err(DriveError::Failed(explain_failure(&stderr_text(
                &conn.stderr,
            ))));
        }
    }
}

fn query_definitions<F>(
    conn: &mut Conn,
    root: &Path,
    sources: &std::collections::HashMap<&str, &str>,
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    const PROGRESS_QUERY_STRIDE: usize = 16;
    let total = queries.len();
    report(progress(AnalysisStage::Querying, 0, Some(total)));
    let mut links = Vec::new();
    let mut last_report = Instant::now();
    for (index, query) in queries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        let completed = index + 1;
        if let Some(text) = sources.get(query.file.as_str()) {
            let (line, character) = crate::analysis::lsp_position(text, query.start);
            let uri =
                crate::analysis::file_uri(&root.join(&query.file)).map_err(DriveError::Failed)?;
            let id = conn
                .request(
                    "textDocument/definition",
                    &json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": line, "character": character }
                    }),
                )
                .map_err(DriveError::Failed)?;
            let message = conn.wait_id(id, cancel, Duration::from_secs(30))?;
            // Multiple definitions do not identify a unique jump or call edge.
            if let Some(result) = message.get("result")
                && result.as_array().is_none_or(|items| items.len() <= 1)
                && let Some(target) = crate::analysis::first_location(Some(result), root)
            {
                links.push(SemanticLink {
                    file: query.file.clone(),
                    start: query.start,
                    end: query.end,
                    target_file: target.0,
                    target_utf16: None,
                    target_line: target.1,
                    target_name: query.name.clone(),
                });
            }
        }
        if completed.is_multiple_of(PROGRESS_QUERY_STRIDE)
            || completed == total
            || last_report.elapsed().as_millis() >= 50
        {
            last_report = Instant::now();
            report(progress(AnalysisStage::Querying, completed, Some(total)));
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    Ok(links)
}

impl Conn {
    fn request(&mut self, method: &str, params: &Value) -> Result<i64, String> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;
        Ok(id)
    }

    fn notify(&mut self, method: &str, params: &Value) -> Result<(), String> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    fn reply(&mut self, id: &Value, result: &Value) -> Result<(), String> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }))
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let body = serde_json::to_vec(value).map_err(|err| err.to_string())?;
        *self.writing.lock().expect("write timer poisoned") = Some(Instant::now());
        let result = self.write_message(&body);
        *self.writing.lock().expect("write timer poisoned") = None;
        result
    }

    fn write_message(&mut self, body: &[u8]) -> Result<(), String> {
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len())
            .map_err(|err| err.to_string())?;
        self.stdin.write_all(body).map_err(|err| err.to_string())?;
        self.stdin.flush().map_err(|err| err.to_string())
    }

    fn wait_id(
        &mut self,
        id: i64,
        cancel: &AtomicBool,
        budget: Duration,
    ) -> Result<Value, DriveError> {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err(DriveError::Cancelled);
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => {
                    self.handle(&message)?;
                    if message.get("id").and_then(Value::as_i64) == Some(id)
                        && message.get("method").is_none()
                    {
                        return Ok(message);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(DriveError::Failed(explain_failure(&stderr_text(
                        &self.stderr,
                    ))));
                }
            }
        }
        Err(DriveError::Failed("sourcekit-lsp timed out.".to_owned()))
    }

    fn drain(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(message) => {
                    if self.handle(&message).is_err() {
                        return false;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return true,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
        true
    }

    fn handle(&mut self, message: &Value) -> Result<(), DriveError> {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            if message.get("id").is_some() {
                self.answer_request(message, method)?;
            } else {
                self.note(message, method);
            }
        }
        Ok(())
    }

    fn answer_request(&mut self, message: &Value, method: &str) -> Result<(), DriveError> {
        let Some(id) = message.get("id") else {
            return Ok(());
        };
        let result = match method {
            "workspace/configuration" => configuration_result(message),
            _ => json!(null),
        };
        self.reply(id, &result).map_err(DriveError::Failed)
    }

    fn note(&mut self, message: &Value, method: &str) {
        if method != "$/progress" {
            return;
        }
        let token = progress_token(message);
        let kind = message
            .pointer("/params/value/kind")
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "begin" => {
                self.last_progress_at = Some(Instant::now());
                if let Some(token) = token {
                    if progress_is_index(message, &token) {
                        self.index_tokens.insert(token.clone());
                    }
                    self.active_progress.insert(token);
                }
            }
            "report" => {
                self.last_progress_at = Some(Instant::now());
            }
            "end" => {
                self.last_progress_at = Some(Instant::now());
                if let Some(token) = token {
                    self.active_progress.remove(&token);
                    if self.index_tokens.contains(&token) {
                        self.index_progress_ended = true;
                    }
                }
            }
            _ => {}
        }
    }
}

fn progress_is_index(message: &Value, token: &str) -> bool {
    if token.to_ascii_lowercase().starts_with("indexing") {
        return true;
    }
    let title = message
        .pointer("/params/value/title")
        .and_then(Value::as_str)
        .unwrap_or("");
    let text = message
        .pointer("/params/value/message")
        .and_then(Value::as_str)
        .unwrap_or("");
    let combined = format!("{title} {text}").to_ascii_lowercase();
    combined.contains("index")
}

fn progress_token(message: &Value) -> Option<String> {
    match message.pointer("/params/token") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    }
}

fn configuration_result(message: &Value) -> Value {
    let count = message
        .pointer("/params/items")
        .and_then(Value::as_array)
        .map_or(1, Vec::len);
    Value::Array(vec![json!({}); count])
}

fn collect_stderr(stderr: ChildStderr, log: &Arc<Mutex<String>>) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let mut guard = log
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.len() < 4000 {
                    guard.push_str(&line);
                }
            }
        }
    }
}

fn stderr_text(log: &Mutex<String>) -> String {
    std::thread::sleep(Duration::from_millis(50));
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn explain_failure(stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("msvc")
        || lower.contains("visual studio")
        || lower.contains("windows sdk")
        || lower.contains("v143")
    {
        return "SourceKit-LSP could not index this package because Visual Studio 2022 with the MSVC v143 toolset and a Windows SDK is missing. File names still work.".to_owned();
    }
    if (lower.contains("iphoneos")
        || lower.contains("ios")
        || lower.contains("macosx")
        || lower.contains("apple sdk"))
        && (lower.contains("sdk") || lower.contains("cannot") || lower.contains("unsupported"))
        && !cfg!(target_os = "macos")
    {
        return "iOS and macOS SDK targets cannot be indexed on Linux or Windows. File names still work.".to_owned();
    }
    match stderr.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => format!("Swift name resolution stopped. {line} File names still work."),
        None => "Swift name resolution stopped. File names still work.".to_owned(),
    }
}

fn read_messages(stdout: std::process::ChildStdout, tx: &mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let Some(len) = read_length(&mut reader) else {
            return;
        };
        let mut buf = vec![0u8; len];
        if std::io::Read::read_exact(&mut reader, &mut buf).is_err() {
            return;
        }
        let Ok(value) = serde_json::from_slice(&buf) else {
            continue;
        };
        if tx.send(value).is_err() {
            return;
        }
    }
}

fn read_length(reader: &mut BufReader<std::process::ChildStdout>) -> Option<usize> {
    let mut len = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        if line == "\r\n" || line == "\n" {
            return len;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            len = rest.trim().parse().ok();
        }
    }
}

#[cfg(test)]
pub(crate) fn write_executable(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::HostOs;
    use super::LookupHost;
    use super::SwiftBuild;
    use super::background_preparation_mode;
    use super::checkout_build;
    use super::initialization_options;
    use super::missing_sourcekit_message;
    use super::resolve_sourcekit;
    use super::scratch_path;
    use super::swift_version_at_least;
    use super::write_executable;
    use crate::analysis::AnalysisOutcome;
    use crate::symbols::AnalysisQuery;
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use std::time::Instant;

    fn path_var(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs.iter().copied()).unwrap()
    }

    fn host(os: HostOs, path: OsString) -> LookupHost {
        LookupHost {
            os,
            path_var: Some(path),
            local_app_data: None,
            program_files: None,
            xcrun_sourcekit: None,
        }
    }

    #[test]
    fn lookup_prefers_path_when_the_compiler_sits_beside_the_server() {
        let dir = crate::test_support::TempDir::new("sk-path");
        write_executable(&dir.join("sourcekit-lsp"), "#!/bin/sh\n");
        write_executable(&dir.join("swift"), "#!/bin/sh\n");
        let found = resolve_sourcekit(&host(HostOs::Linux, path_var(&[&dir]))).unwrap();
        assert_eq!(found, dir.join("sourcekit-lsp"));
    }

    #[test]
    fn lookup_skips_a_copied_server_without_the_compiler() {
        let copied = crate::test_support::TempDir::new("sk-copied");
        write_executable(&copied.join("sourcekit-lsp"), "#!/bin/sh\n");
        assert!(resolve_sourcekit(&host(HostOs::Linux, path_var(&[&copied]))).is_none());
        let valid = crate::test_support::TempDir::new("sk-valid");
        write_executable(&valid.join("sourcekit-lsp"), "");
        write_executable(&valid.join("swift"), "");
        let lookup = host(HostOs::Linux, path_var(&[&copied, &valid]));
        assert_eq!(
            resolve_sourcekit(&lookup),
            Some(valid.join("sourcekit-lsp"))
        );
    }

    #[test]
    fn windows_lookup_finds_the_exe_under_per_user_and_system_toolchains() {
        let user = crate::test_support::TempDir::new("sk-win-user");
        let system = crate::test_support::TempDir::new("sk-win-sys");
        let user_bin = user
            .join("Programs")
            .join("Swift")
            .join("Toolchains")
            .join("6.1.0+Asserts")
            .join("usr")
            .join("bin");
        let system_bin = system
            .join("Swift")
            .join("Toolchains")
            .join("6.1.0+Asserts")
            .join("usr")
            .join("bin");
        std::fs::create_dir_all(&user_bin).unwrap();
        std::fs::create_dir_all(&system_bin).unwrap();
        std::fs::write(user_bin.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(user_bin.join("swift.exe"), b"").unwrap();
        std::fs::write(system_bin.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(system_bin.join("swift.exe"), b"").unwrap();
        let mut lookup = host(HostOs::Windows, OsString::new());
        lookup.local_app_data = Some(user.to_path_buf());
        let found = resolve_sourcekit(&lookup).unwrap();
        assert_eq!(found, user_bin.join("sourcekit-lsp.exe"));
        lookup.local_app_data = None;
        lookup.program_files = Some(system.to_path_buf());
        let found = resolve_sourcekit(&lookup).unwrap();
        assert_eq!(found, system_bin.join("sourcekit-lsp.exe"));
    }

    #[test]
    fn windows_lookup_prefers_the_usr_bin_that_contains_swift_on_path() {
        let path_dir = crate::test_support::TempDir::new("sk-win-path");
        let other = crate::test_support::TempDir::new("sk-win-other");
        std::fs::write(path_dir.join("swift.exe"), b"").unwrap();
        std::fs::write(path_dir.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(other.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(other.join("swift.exe"), b"").unwrap();
        let lookup = host(
            HostOs::Windows,
            path_var(&[path_dir.as_ref(), other.as_ref()]),
        );
        let found = resolve_sourcekit(&lookup).unwrap();
        assert_eq!(found, path_dir.join("sourcekit-lsp.exe"));
    }

    #[test]
    fn windows_lookup_skips_a_server_without_the_compiler_and_prefers_the_newer_toolchain() {
        let user = crate::test_support::TempDir::new("sk-win-versions");
        let incomplete = user
            .join("Programs")
            .join("Swift")
            .join("Toolchains")
            .join("6.2.0+Asserts")
            .join("usr")
            .join("bin");
        let older = user
            .join("Programs")
            .join("Swift")
            .join("Toolchains")
            .join("6.2.1+Asserts")
            .join("usr")
            .join("bin");
        let newer = user
            .join("Programs")
            .join("Swift")
            .join("Toolchains")
            .join("6.10.0+Asserts")
            .join("usr")
            .join("bin");
        std::fs::create_dir_all(&incomplete).unwrap();
        std::fs::create_dir_all(&older).unwrap();
        std::fs::create_dir_all(&newer).unwrap();
        std::fs::write(incomplete.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(older.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(older.join("swift.exe"), b"").unwrap();
        std::fs::write(newer.join("sourcekit-lsp.exe"), b"").unwrap();
        std::fs::write(newer.join("swift.exe"), b"").unwrap();
        let mut lookup = host(HostOs::Windows, OsString::new());
        lookup.local_app_data = Some(user.to_path_buf());
        let found = resolve_sourcekit(&lookup).unwrap();
        assert_eq!(found, newer.join("sourcekit-lsp.exe"));
    }

    #[test]
    fn macos_lookup_uses_xcrun_before_path() {
        let xcode = crate::test_support::TempDir::new("sk-xcode");
        let path_dir = crate::test_support::TempDir::new("sk-mac-path");
        write_executable(&xcode.join("sourcekit-lsp"), "#!/bin/sh\n");
        write_executable(&xcode.join("swift"), "#!/bin/sh\n");
        write_executable(&path_dir.join("sourcekit-lsp"), "#!/bin/sh\n");
        write_executable(&path_dir.join("swift"), "#!/bin/sh\n");
        let mut lookup = host(HostOs::MacOs, path_var(&[&path_dir]));
        lookup.xcrun_sourcekit = Some(xcode.join("sourcekit-lsp"));
        let found = resolve_sourcekit(&lookup).unwrap();
        assert_eq!(found, xcode.join("sourcekit-lsp"));
    }

    #[test]
    fn server_is_not_started_without_a_build_description() {
        let lone = crate::test_support::TempDir::with_files(
            "sk-lone",
            &[
                ("main.swift", "print(1)\n"),
                ("App.xcodeproj/project.pbxproj", "// xcode\n"),
            ],
        );
        let cancel = AtomicBool::new(false);
        assert_eq!(checkout_build(&lone, &cancel), SwiftBuild::Absent);
        let outcome = super::index_with_hover(
            &lone,
            &[("main.swift".to_owned(), "print(1)\n".to_owned())],
            &[],
            &cancel,
            |_| {},
            &mut None,
        );
        assert!(matches!(outcome, AnalysisOutcome::Ready(links) if links.is_empty()));
        let package = crate::test_support::TempDir::with_files(
            "sk-pkg",
            &[("Package.swift", "// swift-tools-version: 6.1\n")],
        );
        assert_eq!(checkout_build(&package, &cancel), SwiftBuild::Package);
        let compile = crate::test_support::TempDir::with_files(
            "sk-cmds",
            &[("compile_commands.json", "[]\n")],
        );
        assert_eq!(checkout_build(&compile, &cancel), SwiftBuild::Other);
        let server =
            crate::test_support::TempDir::with_files("sk-bsp", &[("buildServer.json", "{}\n")]);
        assert_eq!(checkout_build(&server, &cancel), SwiftBuild::Other);
        let nested = crate::test_support::TempDir::with_files(
            "sk-nested",
            &[
                (
                    "Packages/Foo/Package.swift",
                    "// swift-tools-version: 6.1\n",
                ),
                ("compile_commands.json", "[]"),
                ("Packages/Foo/.build/debug/huge", "x\n"),
            ],
        );
        assert_eq!(checkout_build(&nested, &cancel), SwiftBuild::Package);
        assert_eq!(
            checkout_build(&nested, &AtomicBool::new(true)),
            SwiftBuild::Absent
        );
    }

    #[test]
    fn init_options_enable_background_indexing_and_keep_scratch_outside_the_repo() {
        let root = crate::test_support::TempDir::new("sk-init");
        let options = initialization_options(&root, HostOs::Linux);
        assert_eq!(options["backgroundIndexing"], true);
        assert_eq!(options["backgroundPreparationMode"], "enabled");
        assert_eq!(options["swiftPM"]["forceResolvedVersions"], true);
        let scratch = options["swiftPM"]["scratchPath"].as_str().unwrap();
        assert!(
            !scratch.starts_with(&*root.to_string_lossy()),
            "scratch path {scratch} must stay outside the repository"
        );
        assert!(!scratch.contains(".build"), "{scratch}");
        let windows = initialization_options(&root, HostOs::Windows);
        assert_eq!(windows["backgroundPreparationMode"], "noLazy");
        assert_eq!(background_preparation_mode(HostOs::Windows), "noLazy");
        let scratch_path = scratch_path(&root);
        assert!(!scratch_path.starts_with(&*root));
    }

    #[test]
    fn missing_server_sentence_names_the_platform_and_keeps_file_names() {
        let unix = missing_sourcekit_message(HostOs::Linux);
        assert!(unix.contains("was not found"), "{unix}");
        assert!(unix.contains("Swift 6.1"), "{unix}");
        assert!(unix.contains("File names still work"), "{unix}");
        let windows = missing_sourcekit_message(HostOs::Windows);
        assert!(windows.contains("swift.org"), "{windows}");
        assert!(windows.contains("MSVC v143"), "{windows}");
        assert!(windows.contains("File names still work"), "{windows}");
        assert!(swift_version_at_least("Swift version 6.1.2", 6, 1));
        assert!(!swift_version_at_least("Swift version 6.0.3", 6, 1));
        assert!(!swift_version_at_least(
            "sourcekit-lsp\nOVERVIEW: 6.2 language server",
            6,
            1
        ));
    }

    #[test]
    fn stub_answers_server_requests_and_maps_definitions() {
        let root = crate::test_support::TempDir::with_files(
            "sk-stub-root",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                (
                    "Sources/Demo/main.swift",
                    "func ping() {}\nfunc run() { ping() }\n",
                ),
            ],
        );
        let stub_dir = crate::test_support::TempDir::new("sk-stub-bin");
        let log = stub_dir.join("log.jsonl");
        let stub = write_stub(&stub_dir, &log, StubMode::Ready);
        let source = "func ping() {}\nfunc run() { ping() }\n";
        let start = u32::try_from(source.rfind("ping").unwrap()).unwrap();
        let queries = [AnalysisQuery {
            macro_call: false,
            file: "Sources/Demo/main.swift".to_owned(),
            start,
            end: start + 4,
            name: "ping".to_owned(),
        }];
        let files = [("Sources/Demo/main.swift".to_owned(), source.to_owned())];
        let cancel = AtomicBool::new(false);
        let outcome = super::index_with_sourcekit_command(
            &root,
            &files,
            &queries,
            &cancel,
            Some(stub),
            &mut |_| {},
        );
        let AnalysisOutcome::Ready(links) = outcome else {
            panic!("stub session should finish, {outcome:?}");
        };
        assert_eq!(links.len(), 1, "{links:?}");
        let recorded = std::fs::read_to_string(&log).unwrap();
        assert_eq!(links[0].target_file, "Sources/Demo/main.swift");
        assert!(recorded.contains("backgroundIndexing"), "{recorded}");
        assert!(recorded.contains("forceResolvedVersions"), "{recorded}");
        assert!(recorded.contains("languageId"), "{recorded}");
        assert!(
            recorded.contains("answered:window/workDoneProgress/create"),
            "{recorded}"
        );
        assert!(
            recorded.contains("answered:workspace/configuration"),
            "{recorded}"
        );
        assert!(
            recorded.contains("answered:client/registerCapability"),
            "{recorded}"
        );
        let scratch = initialization_options(&root, super::current_os());
        let scratch_path = scratch["swiftPM"]["scratchPath"].as_str().unwrap();
        assert!(
            recorded.contains(&serde_json::json!(scratch_path).to_string()),
            "{recorded}"
        );
        if cfg!(windows) {
            assert!(recorded.contains("noLazy"), "{recorded}");
        }
    }

    fn run_definition_stub(mode: StubMode) -> AnalysisOutcome {
        let root = crate::test_support::TempDir::with_files(
            "sk-out-root",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func run() { outside() }\n"),
            ],
        );
        let stub_dir = crate::test_support::TempDir::new("sk-out-bin");
        let log = stub_dir.join("log.jsonl");
        let stub = write_stub(&stub_dir, &log, mode);
        let source = "func run() { outside() }\n";
        let start = u32::try_from(source.find("outside").unwrap()).unwrap();
        let queries = [AnalysisQuery {
            macro_call: false,
            file: "Sources/Demo/main.swift".to_owned(),
            start,
            end: start + 7,
            name: "outside".to_owned(),
        }];
        let files = [("Sources/Demo/main.swift".to_owned(), source.to_owned())];
        let cancel = AtomicBool::new(false);
        super::index_with_sourcekit_command(
            &root,
            &files,
            &queries,
            &cancel,
            Some(stub),
            &mut |_| {},
        )
    }

    #[test]
    fn stub_drops_outside_and_ambiguous_definitions() {
        for mode in [StubMode::Outside, StubMode::Ambiguous] {
            let outcome = run_definition_stub(mode);
            assert!(matches!(outcome, AnalysisOutcome::Ready(links) if links.is_empty()));
        }
    }

    #[test]
    fn disconnect_during_definition_fails_analysis() {
        assert!(matches!(
            run_definition_stub(StubMode::Disconnect),
            AnalysisOutcome::Failed(_)
        ));
    }

    #[test]
    fn stub_waits_for_index_progress_after_a_prepare_task() {
        let root = crate::test_support::TempDir::with_files(
            "sk-delay-root",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                (
                    "Sources/Demo/main.swift",
                    "func ping() {}\nfunc run() { ping() }\n",
                ),
            ],
        );
        let stub_dir = crate::test_support::TempDir::new("sk-delay-bin");
        let log = stub_dir.join("log.jsonl");
        let stub = write_stub(&stub_dir, &log, StubMode::DelayedIndex);
        let source = "func ping() {}\nfunc run() { ping() }\n";
        let start = u32::try_from(source.rfind("ping").unwrap()).unwrap();
        let queries = [AnalysisQuery {
            macro_call: false,
            file: "Sources/Demo/main.swift".to_owned(),
            start,
            end: start + 4,
            name: "ping".to_owned(),
        }];
        let files = [("Sources/Demo/main.swift".to_owned(), source.to_owned())];
        let cancel = AtomicBool::new(false);
        let outcome = super::index_with_sourcekit_command(
            &root,
            &files,
            &queries,
            &cancel,
            Some(stub),
            &mut |_| {},
        );
        let AnalysisOutcome::Ready(links) = outcome else {
            panic!("stub session should finish, {outcome:?}");
        };
        assert_eq!(links.len(), 1, "{links:?}");
        let recorded = std::fs::read_to_string(&log).unwrap();
        let index_end = recorded.find("index-end").expect("index end");
        let definition = recorded.find("definition").expect("definition query");
        assert!(
            index_end < definition,
            "definition ran before index progress ended: {recorded}"
        );
    }

    #[test]
    fn cancel_stops_the_stub_child() {
        let root = crate::test_support::TempDir::with_files(
            "sk-cancel-root",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func ping() {}\n"),
            ],
        );
        let stub_dir = crate::test_support::TempDir::new("sk-cancel-bin");
        let log = stub_dir.join("log.jsonl");
        let stub = write_stub(&stub_dir, &log, StubMode::Hang);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&cancel);
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            flag.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let outcome = super::index_with_sourcekit_command(
            &root,
            &[(
                "Sources/Demo/main.swift".to_owned(),
                "func ping() {}\n".to_owned(),
            )],
            &[AnalysisQuery {
                macro_call: false,
                file: "Sources/Demo/main.swift".to_owned(),
                start: 5,
                end: 9,
                name: "ping".to_owned(),
            }],
            &cancel,
            Some(stub),
            &mut |_| {},
        );
        killer.join().unwrap();
        assert!(matches!(outcome, AnalysisOutcome::Cancelled), "{outcome:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "cancel should stop the child promptly, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn review_regression_cancel_unblocks_swift_document_write() {
        let root = crate::test_support::TempDir::with_files(
            "sk-block",
            &[("Package.swift", "// swift-tools-version: 6.1\n")],
        );
        let log = root.join("log.jsonl");
        let stub = write_stub(&root, &log, StubMode::Blocked);
        let cancel = AtomicBool::default();
        let files = [("Large.swift".to_owned(), "// declaration\n".repeat(60000))];
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let start = Instant::now();
                while !std::fs::read_to_string(&log)
                    .unwrap_or_default()
                    .contains("blocked")
                    && start.elapsed() < Duration::from_secs(5)
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_millis(200));
                cancel.store(true, Ordering::Relaxed);
            });
            let result = super::index_with_sourcekit_command(
                &root,
                &files,
                &[],
                &cancel,
                Some(stub),
                &mut |_| {},
            );
            assert!(matches!(result, AnalysisOutcome::Cancelled), "{result:?}");
            assert!(
                !std::fs::read_to_string(&log)
                    .unwrap()
                    .contains("finished waiting")
            );
        });
    }

    #[derive(Clone, Copy)]
    enum StubMode {
        Blocked,
        Ready,
        Outside,
        Hang,
        DelayedIndex,
        Disconnect,
        Ambiguous,
    }

    fn write_stub(dir: &Path, log: &Path, mode: StubMode) -> std::process::Command {
        let script = dir.join("sourcekit-lsp.py");
        let mode_text = match mode {
            StubMode::Blocked => "blocked",
            StubMode::Ready => "ready",
            StubMode::Outside => "outside",
            StubMode::Hang => "hang",
            StubMode::DelayedIndex => "delayed",
            StubMode::Disconnect => "disconnect",
            StubMode::Ambiguous => "ambiguous",
        };
        std::fs::write(&script, STUB_PY).unwrap();
        let mut command =
            std::process::Command::new(if cfg!(windows) { "python" } else { "python3" });
        command
            .arg(script)
            .env("REVIEWABLE_STUB_LOG", log)
            .env("REVIEWABLE_STUB_MODE", mode_text);
        command
    }

    const STUB_PY: &str = r#"
import json, os, sys, time

log_path = os.environ.get("REVIEWABLE_STUB_LOG", "")
mode = os.environ.get("REVIEWABLE_STUB_MODE", "ready")

def log(line):
    if not log_path:
        return
    with open(log_path, "a", encoding="utf-8") as handle:
        handle.write(line + "\n")

def read_msg():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b"\r\n", b"\n"):
            break
        if b":" in line:
            key, value = line.decode("utf-8").split(":", 1)
            headers[key.strip().lower()] = value.strip()
    length = int(headers.get("content-length", "0"))
    body = sys.stdin.buffer.read(length)
    return json.loads(body.decode("utf-8"))

def send(obj):
    body = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body)
    sys.stdout.buffer.flush()

opened = {}
pending = {
    "window/workDoneProgress/create": False,
    "workspace/configuration": False,
    "client/registerCapability": False,
}

id_to_method = {
    100: "window/workDoneProgress/create",
    101: "workspace/configuration",
    102: "client/registerCapability",
}

def answer_client_request(msg):
    ident = msg.get("id")
    method = id_to_method.get(ident)
    if method and "result" in msg:
        pending[method] = True
        log("answered:" + method)

while True:
    msg = read_msg()
    if msg is None:
        break
    if "method" not in msg and "id" in msg:
        answer_client_request(msg)
        continue
    method = msg.get("method")
    ident = msg.get("id")
    if method == "initialize":
        log(json.dumps(msg.get("params", {})))
        send({"jsonrpc": "2.0", "id": ident, "result": {"capabilities": {}}})
    elif method == "initialized":
        send({"jsonrpc": "2.0", "id": 100, "method": "window/workDoneProgress/create", "params": {"token": "index"}})
        send({"jsonrpc": "2.0", "id": 101, "method": "workspace/configuration", "params": {"items": [{"section": "sourcekit-lsp"}]}})
        send({"jsonrpc": "2.0", "id": 102, "method": "client/registerCapability", "params": {"registrations": []}})
        if mode == "blocked":
            log("blocked")
            time.sleep(3)
            log("finished waiting")
            break
        if mode == "hang":
            while True:
                time.sleep(0.2)
        if mode == "delayed":
            send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "prepare", "value": {"kind": "begin", "title": "Preparing"}}})
            send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "prepare", "value": {"kind": "end"}}})
            log("prepare-end")
            time.sleep(1.0)
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "index", "value": {"kind": "begin", "title": "Indexing"}}})
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "index", "value": {"kind": "end"}}})
        log("index-end")
    elif method == "textDocument/didOpen":
        doc = msg["params"]["textDocument"]
        opened[doc["uri"]] = doc["text"]
        log("languageId:" + doc.get("languageId", ""))
    elif method == "textDocument/definition":
        log("definition")
        uri = msg["params"]["textDocument"]["uri"]
        if mode == "disconnect":
            break
        if mode == "outside":
            result = {"uri": "file:///usr/lib/swift/outside.swift", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}}
        else:
            result = {"uri": uri, "range": {"start": {"line": 0, "character": 5}, "end": {"line": 0, "character": 9}}}
        if mode == "ambiguous":
            result = [result, dict(result, uri=uri + ".other")]
        send({"jsonrpc": "2.0", "id": ident, "result": result})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": ident, "result": None})
    elif method == "exit":
        break
"#;
}
