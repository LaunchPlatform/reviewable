//! Project trust and the rust-analyzer index.
//!
//! Syntax navigation always runs. rust-analyzer runs only after the project is
//! trusted, as its own process, with build scripts and procedural macros off.
//! The manual says rust-analyzer assumes the code is trusted: a
//! `.cargo/config.toml` can still replace `rustc`, which is why this stays
//! behind the banner. Proc-macro libraries load into the analyzer process, so
//! that process is never the review window. A trusted Swift package starts
//! SourceKit-LSP on the same choice; that server is looked up on the host.

pub(crate) mod hover;
pub(crate) mod interaction;
mod metrics;
pub(crate) mod recovery;
pub(crate) mod schedule;
mod services;
use crate::timing::detail;
pub(crate) mod providers;

use crate::diagnostics::{Level, event, scope};
use std::fmt::Write as _;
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

use crate::symbols::AnalysisQuery;
use crate::symbols::SemanticLink;

/// How far a project is allowed to go past the parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrustChoice {
    /// First open. The banner is up and the index stays on syntax.
    Ask,
    /// The parser, including Rust module paths. Neither language server runs.
    Syntax,
    /// Language servers may index this project. rust-analyzer keeps build
    /// scripts and proc macros off. SourceKit-LSP starts only for a Swift
    /// package or a build description.
    Trusted,
}

/// Phase of `rust-analyzer` semantic indexing reported to the progress UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnalysisStage {
    Locating,
    Starting,
    LoadingWorkspace,
    Querying,
}

/// Which language server a progress snapshot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AnalyzerKind {
    Rust,
    Swift,
    Python,
    Go,
    Java,
    Script,
    Clang,
    CSharp,
    Kotlin,
    Ruby,
}

/// Snapshot of progress emitted by [`index_with_rust_analyzer_with_progress`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AnalysisProgress {
    pub(crate) stage: AnalysisStage,
    pub(crate) completed: usize,
    pub(crate) total: Option<usize>,
    pub(crate) analyzer: AnalyzerKind,
}

#[derive(Debug)]
pub(crate) enum AnalysisOutcome {
    Ready(Vec<SemanticLink>),
    Cancelled,
    Failed(String),
}

pub(crate) fn load_trust(root: &Path) -> TrustChoice {
    let Some(dir) = trust_dir() else {
        return TrustChoice::Ask;
    };
    load_trust_from(&dir, root)
}

pub(crate) fn store_trust(root: &Path, choice: TrustChoice) -> Result<(), String> {
    let Some(dir) = trust_dir() else {
        return Err("Could not locate application data directory for project trust.".to_owned());
    };
    store_trust_at(&dir, root, choice)
}

fn trust_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("io.amendable", "Amendable", "reviewable")
        .map(|dirs| dirs.data_dir().join("trust"))
}

pub(crate) fn load_trust_from(dir: &Path, root: &Path) -> TrustChoice {
    let key = root_key(root);
    let path = dir.join(trust_name_for_key(&key));
    let Ok(text) = fs::read_to_string(path) else {
        return TrustChoice::Ask;
    };
    let mut lines = text.lines();
    let mode = lines.next().unwrap_or("");
    let saved = lines.next().unwrap_or("");
    if saved != key {
        return TrustChoice::Ask;
    }
    match mode {
        "trusted" => TrustChoice::Trusted,
        "syntax" => TrustChoice::Syntax,
        _ => TrustChoice::Ask,
    }
}

pub(crate) fn store_trust_at(dir: &Path, root: &Path, choice: TrustChoice) -> Result<(), String> {
    let mode = match choice {
        TrustChoice::Trusted => "trusted",
        TrustChoice::Syntax => "syntax",
        TrustChoice::Ask => return Ok(()),
    };
    fs::create_dir_all(dir).map_err(|err| format!("Could not save project trust choice: {err}"))?;
    let key = root_key(root);
    let path = dir.join(trust_name_for_key(&key));
    let body = format!("{mode}\n{key}\n");
    fs::write(path, body).map_err(|err| format!("Could not save project trust choice: {err}"))
}

fn trust_name_for_key(key: &str) -> String {
    format!("{:016x}.txt", fnv(key.as_bytes()))
}

fn root_key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Run rust-analyzer over `queries` and return definition spans inside `root`.
///
/// `cancel` stops subprocess lookup and LSP requests promptly. A missing binary
/// is a failure string, not a panic: syntax navigation keeps working.
fn index_with_rust_analyzer_with_progress<F>(
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    mut launch: Launch<'_>,
    mut report: F,
    connected: impl FnOnce(Conn),
) -> AnalysisOutcome
where
    F: FnMut(AnalysisProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    report(AnalysisProgress {
        stage: AnalysisStage::Locating,
        completed: 0,
        total: None,
        analyzer: AnalyzerKind::Rust,
    });
    let preferred = launch
        .pull_request
        .then_some(())
        .and_then(|()| installed_pr_analyzer(root, cancel));
    launch.toolchain = preferred.as_ref().map(|(_, channel)| *channel);
    let bin = match preferred.map_or_else(
        || resolve_rust_analyzer_cancellable(root, cancel),
        |(path, _)| Ok(path),
    ) {
        Ok(bin) => bin,
        Err(ResolveError::Cancelled) => return AnalysisOutcome::Cancelled,
        Err(ResolveError::Failed(message)) => return AnalysisOutcome::Failed(message),
    };
    if cancel.load(Ordering::Relaxed) {
        return AnalysisOutcome::Cancelled;
    }
    report(AnalysisProgress {
        stage: AnalysisStage::Starting,
        completed: 0,
        total: None,
        analyzer: AnalyzerKind::Rust,
    });
    let root = analyzer_root(root);
    match drive(&bin, &root, files, queries, cancel, &mut report, launch) {
        Ok((links, conn)) => {
            connected(conn);
            AnalysisOutcome::Ready(links)
        }
        Err(DriveError::Cancelled) => AnalysisOutcome::Cancelled,
        Err(DriveError::Failed(err)) => AnalysisOutcome::Failed(err),
    }
}

enum ResolveError {
    Cancelled,
    Failed(String),
}

pub(crate) enum DriveError {
    Cancelled,
    Failed(String),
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
    let stdout_handle = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut out, &mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut err, &mut buf);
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
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
fn resolve_rust_analyzer(root: &Path) -> Result<PathBuf, String> {
    let cancel = AtomicBool::new(false);
    match resolve_rust_analyzer_cancellable(root, &cancel) {
        Ok(bin) => Ok(bin),
        Err(ResolveError::Failed(msg)) => Err(msg),
        Err(ResolveError::Cancelled) => Err("cancelled".to_owned()),
    }
}

/// The rust-analyzer binary for `root`'s toolchain.
///
/// `rust-analyzer` on `PATH` is usually a rustup proxy. Starting it with the
/// project as its working directory makes rustup select `rust-toolchain.toml`.
/// If that toolchain has no rust-analyzer component, the proxy prints an error
/// and exits. `rustup which` returns the real binary for that toolchain, so
/// the proxy is not what we spawn.
fn resolve_rust_analyzer_cancellable(
    root: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, ResolveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ResolveError::Cancelled);
    }
    if let Some(path) = which_in(root, cancel)? {
        return Ok(path);
    }
    for candidate in direct_candidates() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ResolveError::Cancelled);
        }
        if version_ok(&candidate, root, cancel)? {
            return Ok(candidate);
        }
    }
    let text = project_version_text(root, cancel)?;
    Err(ResolveError::Failed(explain_analyzer_failure(&text)))
}

fn which_in(root: &Path, cancel: &AtomicBool) -> Result<Option<PathBuf>, ResolveError> {
    let mut cmd = Command::new("rustup");
    cmd.args(["which", "rust-analyzer"])
        .current_dir(root)
        .env_remove("RUSTUP_TOOLCHAIN");
    let output = match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) => output,
        Ok(CommandRun::Cancelled) => return Err(ResolveError::Cancelled),
        Err(_) => return Ok(None),
    };
    if !output.status.success() {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(output.stdout) else {
        return Ok(None);
    };
    let path = PathBuf::from(text.trim());
    Ok(path.is_file().then_some(path))
}

fn direct_candidates() -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("rust-analyzer")];
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(home).join(".cargo/bin/rust-analyzer"));
    }
    paths.push(PathBuf::from("/usr/local/cargo/bin/rust-analyzer"));
    paths
}

fn version_ok(bin: &Path, root: &Path, cancel: &AtomicBool) -> Result<bool, ResolveError> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .current_dir(root)
        .env_remove("RUSTUP_TOOLCHAIN");
    match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) => Ok(output.status.success()),
        Ok(CommandRun::Cancelled) => Err(ResolveError::Cancelled),
        Err(_) => Ok(false),
    }
}

fn project_version_text(root: &Path, cancel: &AtomicBool) -> Result<String, ResolveError> {
    let mut cmd = Command::new("rust-analyzer");
    cmd.arg("--version")
        .current_dir(root)
        .env_remove("RUSTUP_TOOLCHAIN");
    let output = match run_command_cancellable(&mut cmd, cancel) {
        Ok(CommandRun::Completed(output)) => output,
        Ok(CommandRun::Cancelled) => return Err(ResolveError::Cancelled),
        Err(_) => return Ok(String::new()),
    };
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    Ok(text)
}

fn explain_analyzer_failure(text: &str) -> String {
    if missing_component(text) {
        if let Some(toolchain) = toolchain_from_rustup(text) {
            return format!(
                "rust-analyzer is not installed for toolchain {toolchain}. In this project, run rustup component add rust-analyzer."
            );
        }
        return "rust-analyzer is not installed for this project's toolchain. In this project, run rustup component add rust-analyzer.".to_owned();
    }
    match first_line(text) {
        Some(line) => format!("Could not resolve names. {line}"),
        None => "rust-analyzer is not installed. Run rustup component add rust-analyzer, then choose Trust project again.".to_owned(),
    }
}

fn exited_message(stderr: &str) -> String {
    if missing_component(stderr) {
        return explain_analyzer_failure(stderr);
    }
    match failure_line(stderr) {
        Some(line) => format!("Name resolution stopped. {line}"),
        None => "Name resolution stopped.".to_owned(),
    }
}

/// The panic text, not the last Windows frame (`RtlUserThreadStart`).
fn failure_line(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if let Some(index) = lines
        .iter()
        .position(|line| line.to_ascii_lowercase().contains("panicked at"))
    {
        let mut summary = lines[index].to_owned();
        if let Some(next) = lines.get(index + 1)
            && !is_stack_frame(next)
            && !next.to_ascii_lowercase().starts_with("stack backtrace")
        {
            summary.push(' ');
            summary.push_str(next);
        }
        return Some(clip_line(&summary).to_owned());
    }
    if let Some(line) = lines.iter().find(|line| {
        let lower = line.to_ascii_lowercase();
        lower.contains("error:") && !is_stack_frame(line)
    }) {
        return Some(clip_line(line).to_owned());
    }
    lines
        .into_iter()
        .find(|line| {
            !is_stack_frame(line) && !line.to_ascii_lowercase().starts_with("stack backtrace")
        })
        .map(|line| clip_line(line).to_owned())
}

fn is_stack_frame(line: &str) -> bool {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with(": ")
}

fn missing_component(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("unknown binary") && lower.contains("rust-analyzer")
}

fn toolchain_from_rustup(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let key = "toolchain '";
    let index = lower.find(key)?;
    let rest = &text[index + key.len()..];
    let end = rest.find('\'')?;
    let name = &rest[..end];
    (!name.is_empty()).then_some(name)
}

fn first_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(clip_line)
}

fn clip_line(line: &str) -> &str {
    if line.len() <= 240 {
        line
    } else {
        let mut end = 240;
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        &line[..end]
    }
}

/// Absolute path in the spelling rust-analyzer accepts.
///
/// `canonicalize` on Windows is `\\?\C:\...`. rust-analyzer unwraps that form
/// and the process exits. The backtrace ends at `RtlUserThreadStart`.
pub(crate) fn analyzer_root(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    };
    crate::paths::strip_verbatim_prefix_always(&absolute.canonicalize().unwrap_or(absolute))
}

// The pin comes from Reviewable itself. Never read a toolchain override
// from the reviewed revision, install components or change rustup defaults.
fn installed_pr_analyzer(root: &Path, cancel: &AtomicBool) -> Option<(PathBuf, &'static str)> {
    if std::env::var("REVIEWABLE_PR_TOOLCHAIN").as_deref() == Ok("default") {
        return None;
    }
    let channel = include_str!("../rust-toolchain.toml")
        .lines()
        .find_map(|line| line.strip_prefix("channel = "))?
        .trim_matches('"');
    let mut cmd = Command::new("rustup");
    cmd.current_dir(root)
        .env_remove("RUSTUP_TOOLCHAIN")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .args(["which", "--toolchain", channel, "rust-analyzer"]);
    let CommandRun::Completed(out) = run_command_cancellable(&mut cmd, cancel).ok()? else {
        return None;
    };
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(std::str::from_utf8(&out.stdout).ok()?.trim());
    let sysroot = path.parent()?.parent()?;
    (path.is_file()
        && sysroot
            .join("lib/rustlib/src/rust/library/core/src/lib.rs")
            .is_file())
    .then_some((path, channel))
}

#[derive(Default)]
struct Launch<'a> {
    pull_request: bool,
    sweep: Option<schedule::Sweep<'a>>,
    inbox: Option<hover::Inbox>,
    toolchain: Option<&'static str>,
}

fn drive<F>(
    bin: &Path,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
    launch: Launch<'_>,
) -> Result<(Vec<SemanticLink>, Conn), DriveError>
where
    F: FnMut(AnalysisProgress),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    let _scope = scope("rust-analyzer", "start");
    let stderr_log = Arc::new(Mutex::new(String::new()));
    let mut command = Command::new(bin);
    command.env_remove("RUSTUP_TOOLCHAIN");
    if let Some(channel) = launch.toolchain {
        command
            .env("RUSTUP_TOOLCHAIN", channel)
            .env("RUSTUP_AUTO_INSTALL", "0");
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CARGO_NET_OFFLINE", "true")
        .current_dir(root)
        .spawn()
        .inspect_err(|_| event(Level::Error, "rust-analyzer", "spawn_failed"))
        .map_err(|err| DriveError::Failed(format!("Could not start rust-analyzer: {err}")))?;
    detail(format_args!(
        "server={} app_toolchain={}",
        child.id(),
        launch.toolchain.unwrap_or("default")
    ));
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stdin".to_owned()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stdout".to_owned()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| DriveError::Failed("rust-analyzer closed stderr".to_owned()))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || read_messages(stdout, &tx));
    let log = Arc::clone(&stderr_log);
    std::thread::spawn(move || collect_stderr(stderr, &log));
    let mut conn = Conn {
        kind: AnalyzerKind::Rust,
        _data: None,
        supports_type: true,
        encoding: Encoding::Utf16,
        inbox: launch.inbox,
        snapshot: None,
        server: None,
        writing: Arc::default(),
        stdin: Box::new(stdin),
        rx,
        next: 1,
        deferred: std::collections::BTreeMap::new(),
        quiescent: false,
        rust: recovery::CargoWorkspace {
            toolchain: launch.toolchain,
            ..Default::default()
        },
        stderr: stderr_log,
    };
    let mut server = Server(child);
    let result = server.during_indexing(cancel, Arc::clone(&conn.writing), || {
        drive_conn(
            &mut conn,
            root,
            files,
            queries,
            cancel,
            report,
            launch.sweep,
        )
    });
    if matches!(&result, Err(DriveError::Failed(_))) {
        event(
            Level::Error,
            "rust-analyzer",
            if matches!(server.0.try_wait(), Ok(Some(_))) {
                "unexpected_exit"
            } else {
                "failed"
            },
        );
    }
    conn.server = Some(server);
    result.map(|links| (links, conn))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16,
}

pub(crate) struct Conn {
    kind: AnalyzerKind,
    supports_type: bool,
    encoding: Encoding,
    inbox: Option<hover::Inbox>,
    // Reap the process before removing its working directory on Windows.
    server: Option<Server>,
    _data: Option<tempfile::TempDir>,
    snapshot: Option<providers::PrSnapshot>,
    writing: Arc<Mutex<Option<Instant>>>,
    stdin: Box<dyn Write + Send>,
    rx: mpsc::Receiver<Value>,
    next: i64,
    // Only IDs currently in the background window may buffer one reply
    // while an interactive request owns the reader.
    deferred: std::collections::BTreeMap<i64, Option<Value>>,
    quiescent: bool,
    rust: recovery::CargoWorkspace,
    stderr: Arc<Mutex<String>>,
}

pub(crate) struct Server(pub(crate) std::process::Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    // The OS can block a pipe write indefinitely if the server stops reading.
    // Monitor only the indexing phase. The hover client owns the process later.
    pub(crate) fn during_indexing<T>(
        &mut self,
        cancel: &AtomicBool,
        writing: Arc<Mutex<Option<Instant>>>,
        run: impl FnOnce() -> Result<T, DriveError>,
    ) -> Result<T, DriveError> {
        let (finished, stop) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let monitor = scope.spawn(move || {
                while matches!(
                    stop.recv_timeout(Duration::from_millis(50)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    let stalled = writing
                        .lock()
                        .expect("write timer poisoned")
                        .is_some_and(|start| start.elapsed() >= Duration::from_secs(20));
                    if stalled || cancel.load(Ordering::Relaxed) {
                        let _ = self.0.kill();
                        return stalled;
                    }
                }
                false
            });
            let result = run();
            drop(finished);
            let stalled = monitor.join().expect("analyzer monitor panicked");
            if cancel.load(Ordering::Relaxed) {
                Err(DriveError::Cancelled)
            } else if stalled {
                Err(DriveError::Failed(
                    "Language server stopped reading requests.".into(),
                ))
            } else {
                result
            }
        })
    }
}

fn drive_conn<F>(
    conn: &mut Conn,
    root: &Path,
    files: &[(String, String)],
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut F,
    sweep: Option<schedule::Sweep<'_>>,
) -> Result<Vec<SemanticLink>, DriveError>
where
    F: FnMut(AnalysisProgress),
{
    let threads = crate::parallel::workers("REVIEWABLE_RA_THREADS");
    let loading = crate::timing::Stage::worker("rust-load");
    let started = Instant::now();
    initialize_server(conn, root, cancel, threads, queries.len())?;
    detail(format_args!(
        "initialized_ms={} documents={}",
        started.elapsed().as_millis(),
        files.len()
    ));
    let documents = open_documents(conn, root, files, cancel)?;
    report(AnalysisProgress {
        stage: AnalysisStage::LoadingWorkspace,
        completed: 0,
        total: None,
        analyzer: AnalyzerKind::Rust,
    });
    wait_quiescent(conn, cancel)?;
    detail(format_args!(
        "quiescent={} loaded_ms={}",
        conn.quiescent,
        started.elapsed().as_millis()
    ));
    drop(loading);
    let window = definition_window(threads);
    detail(format_args!("window={window}"));
    query_definitions(
        conn,
        root,
        &documents,
        queries,
        cancel,
        report,
        (window, sweep),
    )
}

fn definition_window(threads: usize) -> usize {
    std::env::var("REVIEWABLE_RA_WINDOW")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&v| v > 0)
        .map_or(threads * 2, |v| v.min(128))
}

fn initialize_server(
    conn: &mut Conn,
    root: &Path,
    cancel: &AtomicBool,
    threads: usize,
    query_count: usize,
) -> Result<(), DriveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    // Priming runs across dependencies. Avoid that up-front work for a
    // handful of lookups or when little parallelism is available.
    let prime = match std::env::var("REVIEWABLE_RA_PRIME").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => threads >= 3 && query_count >= 1_000,
    };
    detail(format_args!(
        "initialize threads={threads} prime={prime} queries={query_count}"
    ));
    let root_uri = file_uri(root).map_err(DriveError::Failed)?;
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
                "textDocument": { "typeDefinition": {"linkSupport": true}, "hover": { "contentFormat": ["markdown", "plaintext"] } },
                "experimental": {
                    // Without this opt-in the server never sends experimental/serverStatus,
                    // so the wait below sits until the deadline after loading has finished.
                    "serverStatusNotification": true
                }
            },
            "initializationOptions": {
                "files": { "watcher": "client" },
                "numThreads": threads,
                "checkOnSave": false,
                "diagnostics": { "enable": false },
                "cachePriming": { "enable": prime, "numThreads": threads },
                "cargo": {
                    // rust-analyzer reloads the crate graph during startup as
                    // dependencies appear. Suppressing this leaves even cached
                    // crates unresolved. File watching stays client-controlled.
                    "autoreload": true,
                    "features": "all",
                    "buildScripts": { "enable": false },
                    "extraArgs": ["--offline"]
                },
                "procMacro": { "enable": false }
            }
        }),
    )
    .map_err(DriveError::Failed)?;
    let init = conn.wait_id(1, cancel, Duration::from_secs(30))?;
    if init.get("error").is_some() {
        return Err(DriveError::Failed(
            "rust-analyzer rejected initialization.".to_owned(),
        ));
    }
    conn.notify("initialized", &json!({}))
        .map_err(DriveError::Failed)
}

// A hover can target any indexed file, including files without
// definition queries. Register their snapshot text before workspace load
// settles so hovers use the same revision as navigation.
fn open_documents<'a>(
    conn: &mut Conn,
    root: &Path,
    files: &'a [(String, String)],
    cancel: &AtomicBool,
) -> Result<std::collections::HashMap<&'a str, Document<'a>>, DriveError> {
    let mut opened = std::collections::HashMap::new();
    for (file, text) in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        let path = root.join(file);
        let uri = file_uri(&path).map_err(DriveError::Failed)?;
        conn.notify(
            "textDocument/didOpen",
            &json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": services::document_language(file),
                    "version": 1,
                    "text": text,
                }
            }),
        )
        .map_err(DriveError::Failed)?;
        opened.insert(file.as_str(), Document::new(text, uri));
    }
    Ok(opened)
}

fn wait_quiescent(conn: &mut Conn, cancel: &AtomicBool) -> Result<(), DriveError> {
    // `quiescent` flips when project load finishes. The deadline covers a
    // server that never sends experimental/serverStatus.
    let deadline = Instant::now() + Duration::from_secs(45);
    while !conn.quiescent && Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        if !conn.drain(Duration::from_millis(200)) {
            return Err(DriveError::Failed(exited_message(&stderr_text(
                &conn.stderr,
            ))));
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    Ok(())
}

struct Document<'a> {
    text: &'a str,
    uri: String,
    starts: Vec<usize>,
}

impl<'a> Document<'a> {
    fn new(text: &'a str, uri: String) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self { text, uri, starts }
    }

    fn position(&self, byte: u32, encoding: Encoding) -> (usize, usize) {
        let byte = self
            .text
            .floor_char_boundary(crate::idx(byte).min(self.text.len()));
        let line = self.starts.partition_point(|&start| start <= byte) - 1;
        (
            line,
            if encoding == Encoding::Utf8 {
                byte - self.starts[line]
            } else {
                self.text[self.starts[line]..byte].encode_utf16().count()
            },
        )
    }
}

// query_location has already rejected multiple destinations. Only use a
// name range here, never the enclosing targetRange of a LocationLink.
fn selection_column(result: &Value) -> Option<u32> {
    let item = result.get(0).unwrap_or(result);
    let range = item
        .get("selectionRange")
        .or_else(|| item.get("targetSelectionRange"))
        .or_else(|| item.get("range"))?;
    u32::try_from(range.pointer("/start/character")?.as_u64()?).ok()
}

fn query_method(query: &AnalysisQuery) -> &'static str {
    if query.macro_call {
        "textDocument/prepareCallHierarchy"
    } else {
        "textDocument/definition"
    }
}

fn definition_progress(
    kind: AnalyzerKind,
    total: usize,
    report: &mut impl FnMut(AnalysisProgress),
) -> impl FnMut(usize) {
    let mut last_report = Instant::now();
    move |completed: usize| {
        if completed.is_multiple_of(16)
            || completed == total
            || last_report.elapsed().as_millis() >= 50
        {
            last_report = Instant::now();
            report(AnalysisProgress {
                stage: AnalysisStage::Querying,
                completed,
                total: Some(total),
                analyzer: kind,
            });
        }
    }
}
fn query_definitions(
    conn: &mut Conn,
    root: &Path,
    documents: &std::collections::HashMap<&str, Document<'_>>,
    queries: &[AnalysisQuery],
    cancel: &AtomicBool,
    report: &mut impl FnMut(AnalysisProgress),
    (window, mut sweep): (usize, Option<schedule::Sweep<'_>>),
) -> Result<Vec<SemanticLink>, DriveError> {
    let _timing = crate::timing::Stage::worker("language-definitions");
    let focus = conn.inbox.as_ref().map(|i| i.client.focus.clone());
    let mut schedule = schedule::Schedule::new(queries, focus.as_ref(), cancel);
    let total = schedule.total();
    let mut report_progress = definition_progress(conn.kind, total, report);
    report_progress(0);
    // IDs increase in send order. Bound the window and the time spent waiting
    // for its oldest request even when newer replies keep arriving.
    let mut stats = crate::timing::enabled().then(|| metrics::Stats::new(cancel));
    let mut pending = std::collections::BTreeMap::new();
    let mut links: Vec<(usize, SemanticLink)> = Vec::new();
    // Keep a single reader. wait_id parks replies from this bounded window
    // during hover, including out-of-order replies.
    let mut completed = 0;
    let mut checkpoint = 128;
    let mut published = 0;
    let mut work_checkpoint = 2048;
    let mut retries = std::collections::VecDeque::new();
    let mut used_retry = vec![false; queries.len()];
    while completed < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(DriveError::Cancelled);
        }
        let interactive = conn.inbox.as_mut().is_some_and(hover::Inbox::requested);
        if interactive {
            for id in pending.keys() {
                conn.deferred.entry(*id).or_default();
            }
            conn.serve_hover(root);
        }
        // Drain before rebuilding so the time spent publishing never counts
        // against the deadline of a request in flight.
        let checkpoint_due = sweep.is_some()
            && links.len() > published
            && (links.len() >= checkpoint || completed >= work_checkpoint);
        if checkpoint_due
            && pending.is_empty()
            && let Some(active) = &mut sweep
        {
            (active.publish)(links.iter().map(|(_, link)| link.clone()).collect()).map_err(
                |()| DriveError::Failed("Workspace changed during analysis.".to_owned()),
            )?;
            published = links.len();
            checkpoint = checkpoint.saturating_mul(8);
            work_checkpoint = work_checkpoint.saturating_mul(8);
            continue;
        }
        if !checkpoint_due
            && (!interactive || pending.is_empty())
            && pending.len() < window
            && let Some(slot) = retries
                .pop_front()
                .or_else(|| schedule.next(focus.as_ref()))
        {
            let query = &queries[slot];
            let Some(doc) = documents.get(query.file.as_str()) else {
                completed += 1;
                report_progress(completed);
                continue;
            };
            let (line, character) = doc.position(query.start, conn.encoding);
            let id = conn
                .request(
                    query_method(query),
                    &json!({
                        "textDocument": { "uri": doc.uri },
                        "position": { "line": line, "character": character }
                    }),
                )
                .map_err(DriveError::Failed)?;
            pending.insert(id, (slot, Instant::now()));
            if let Some(stats) = &mut stats {
                stats.sent(pending.len());
            }
            continue;
        }
        let Some((&oldest, &(_, sent))) = pending.first_key_value() else {
            break;
        };
        let deadline = sent + Duration::from_secs(20);
        let reply = conn.definition_reply(cancel, deadline)?;
        let Some((id, message)) = reply else {
            if Instant::now() < deadline {
                continue;
            }
            conn.deferred.remove(&oldest);
            if let Some(stats) = &mut stats {
                stats.timeout();
            }
            if conn.kind != AnalyzerKind::Rust {
                return Err(DriveError::Failed(format!(
                    "{} timed out.",
                    conn.kind.server()
                )));
            }
            pending.remove(&oldest);
            conn.notify("$/cancelRequest", &json!({"id":oldest}))
                .map_err(DriveError::Failed)?;
            if conn.rust.recovering {
                return Err(DriveError::Failed("Definition request timed out.".into()));
            }
            completed += 1;
            report_progress(completed);
            continue;
        };
        conn.deferred.remove(&id);
        let Some((slot, sent)) = pending.remove(&id) else {
            continue;
        };
        let query = &queries[slot];
        let location = query_location(query, message.get("result"), root);
        if let Some(stats) = &mut stats {
            stats.reply(sent, &message, location.as_ref());
        }
        if let Some((target_file, target_line)) = location {
            links.push((
                slot,
                SemanticLink {
                    file: query.file.clone(),
                    start: query.start,
                    end: query.end,
                    target_file,
                    target_line,
                    target_utf16: if conn.kind == AnalyzerKind::Rust
                        && conn.encoding == Encoding::Utf16
                    {
                        selection_column(&message["result"])
                    } else {
                        None
                    },
                    target_name: query.name.clone(),
                },
            ));
        } else if conn.kind == AnalyzerKind::Rust
            && !used_retry[slot]
            && matches!(
                message.pointer("/error/code").and_then(Value::as_i64),
                Some(-32802..=-32800)
            )
        {
            used_retry[slot] = true;
            retries.push_back(slot);
            continue;
        } else if conn.rust.recovering && message.get("result").is_none() {
            // A successful null result removes an obsolete link. A failed
            // request cannot establish that the old link is obsolete.
            return Err(DriveError::Failed("Definition request failed.".into()));
        }
        completed += 1;
        report_progress(completed);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    links.sort_unstable_by_key(|(slot, _)| *slot);
    Ok(links.into_iter().map(|(_, link)| link).collect())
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

    fn definition_reply(
        &mut self,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Option<(i64, Value)>, DriveError> {
        if let Some(reply) = self
            .deferred
            .iter_mut()
            .find_map(|(&id, slot)| slot.take().map(|value| (id, value)))
        {
            return Ok(Some(reply));
        }
        let until = if self.inbox.is_some() {
            deadline.min(Instant::now() + Duration::from_millis(50))
        } else {
            deadline
        };
        self.response(cancel, until)
    }

    fn wait_id(
        &mut self,
        id: i64,
        cancel: &AtomicBool,
        budget: Duration,
    ) -> Result<Value, DriveError> {
        let deadline = Instant::now() + budget;
        while let Some((reply, message)) = self.response(cancel, deadline)? {
            if reply == id {
                return Ok(message);
            }
            if let Some(slot) = self.deferred.get_mut(&reply) {
                slot.get_or_insert(message);
            }
        }
        Err(DriveError::Failed(format!(
            "{} timed out.",
            self.kind.server()
        )))
    }

    fn response(
        &mut self,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Option<(i64, Value)>, DriveError> {
        let mut last = Instant::now();
        while Instant::now() < deadline {
            if last.elapsed().as_secs() >= 5 {
                detail(format_args!("no LSP reply in 5s"));
                last = Instant::now();
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(DriveError::Cancelled);
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => {
                    self.note(&message);
                    if message.get("method").is_none()
                        && let Some(id) = message.get("id").and_then(Value::as_i64)
                    {
                        return Ok(Some((id, message)));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if self.kind != AnalyzerKind::Rust {
                        return Err(DriveError::Failed(format!(
                            "{} stopped.",
                            self.kind.server()
                        )));
                    }
                    return Err(DriveError::Failed(exited_message(&stderr_text(
                        &self.stderr,
                    ))));
                }
            }
        }
        Ok(None)
    }

    /// `false` means stdout closed. The caller must not keep polling until the deadline.
    fn drain(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(message) => {
                    self.note(&message);
                    // A cold hover may retry while definitions are in flight.
                    if message.get("method").is_none()
                        && let Some(id) = message.get("id").and_then(Value::as_i64)
                        && let Some(slot) = self.deferred.get_mut(&id)
                    {
                        slot.get_or_insert(message);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return true,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
        true
    }

    fn serve_hover(&mut self, root: &Path) {
        if let Some(mut inbox) = self.inbox.take() {
            if inbox.requested() {
                inbox.serve(self, root);
            }
            self.inbox = Some(inbox);
        }
    }

    fn note(&mut self, message: &Value) {
        if self.kind != AnalyzerKind::Rust {
            self.handle_service_message(message);
            return;
        }
        if message.get("method").and_then(Value::as_str) != Some("experimental/serverStatus") {
            return;
        }
        self.rust.unhealthy =
            message.pointer("/params/health").and_then(Value::as_str) == Some("error");
        self.rust.missing = message
            .pointer("/params/message")
            .and_then(Value::as_str)
            .is_some_and(recovery::missing_dependencies);
        if let Some(quiescent) = message
            .pointer("/params/quiescent")
            .and_then(Value::as_bool)
        {
            self.quiescent = quiescent;
            // During explicit recovery verify the revision before publishing the new epoch.
            if quiescent
                && !self.rust.recovering
                && let Some(control) = self.rust.control.upgrade()
            {
                control.status(&self.rust);
            }
        }
    }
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
                remember_stderr(&mut guard, &line);
            }
        }
    }
}

fn remember_stderr(buf: &mut String, line: &str) {
    const CAP: usize = 4000;
    if buf.len() >= CAP {
        return;
    }
    let room = CAP - buf.len();
    if line.len() <= room {
        buf.push_str(line);
        return;
    }
    let mut end = room;
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    buf.push_str(&line[..end]);
}

fn stderr_text(log: &Mutex<String>) -> String {
    std::thread::sleep(Duration::from_millis(50));
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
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

pub(crate) fn lsp_position(source: &str, byte: u32) -> (u32, u32) {
    let byte = usize::try_from(byte).unwrap_or(0).min(source.len());
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (index, item) in source.bytes().enumerate() {
        if index >= byte {
            break;
        }
        if item == b'\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let col = source[line_start..byte].encode_utf16().count();
    (line, u32::try_from(col).unwrap_or(u32::MAX))
}

// Ask at the argument itself: rust-analyzer descends through macro expansions
// here. Its incomingCalls list also contains non-call uses of the function.
fn query_location(
    query: &AnalysisQuery,
    result: Option<&Value>,
    root: &Path,
) -> Option<(String, u32)> {
    if !query.macro_call {
        return first_location(result, root);
    }
    let [item] = result?.as_array()?.as_slice() else {
        return None;
    };
    // LSP Method or Function. The enclosing range can begin on an attribute.
    if !matches!(item.get("kind")?.as_u64()?, 6 | 12) || item.get("name")?.as_str()? != query.name {
        return None;
    }
    first_location(
        Some(&json!({"uri":item.get("uri")?, "range":item.get("selectionRange")?})),
        root,
    )
}

/// Both analyzers require one unambiguous definition. Check cardinality
/// before projecting to a line, since two declarations can share a line.
pub(crate) fn first_location(result: Option<&Value>, root: &Path) -> Option<(String, u32)> {
    let item = match result? {
        Value::Array(items) => {
            let [only] = items.as_slice() else {
                return None;
            };
            only
        }
        single => single,
    };
    let uri = item
        .get("uri")
        .or_else(|| item.get("targetUri"))?
        .as_str()?;
    let range = item
        .get("range")
        .or_else(|| item.get("targetSelectionRange"))
        .or_else(|| item.get("targetRange"))?;
    let line = u32::try_from(range.pointer("/start/line")?.as_u64()?).ok()?;
    let path = rel_under(root, uri)?;
    if !crate::worktree::safe_rel(&path) {
        return None;
    }
    Some((path, line.checked_add(1)?))
}

fn rel_under(root: &Path, uri: &str) -> Option<String> {
    let path = uri_path(uri)?;
    relative_to(root, &path).or_else(|| {
        let canon = root.canonicalize().ok()?;
        relative_to(&canon, &path).or_else(|| {
            let canon_path = path.canonicalize().ok()?;
            relative_to(&canon, &canon_path)
        })
    })
}

fn relative_to(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    let path = if let Some(windows) = windows_drive_path(&decoded) {
        windows
    } else {
        decoded
    };
    Some(PathBuf::from(path))
}

/// `/C:/repo/src` from a `file:///C:/repo/src` URI, after `file://` is removed.
fn windows_drive_path(decoded: &str) -> Option<String> {
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(decoded[1..].to_owned());
    }
    None
}

pub(crate) fn file_uri(path: &Path) -> Result<String, String> {
    let text = path.to_str().ok_or_else(|| {
        format!(
            "rust-analyzer cannot open {}. The path is not UTF-8.",
            path.display()
        )
    })?;
    Ok(file_uri_from_absolute(text))
}

/// `file:///` URI. Windows drive paths keep the colon and use forward slashes.
/// `\\?\C:\repo` becomes `file:///C:/repo`, which is the form rust-analyzer accepts.
pub(crate) fn file_uri_from_absolute(path: &str) -> String {
    let mut slash = path.replace('\\', "/");
    if let Some(rest) = slash.strip_prefix("//?/") {
        slash = rest.to_owned();
        if let Some(unc) = slash.strip_prefix("UNC/") {
            slash = format!("//{unc}");
        }
    }
    let bytes = slash.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        slash.insert(0, '/');
    }
    let prefix = if slash.starts_with("//") {
        "file:"
    } else {
        "file://"
    };
    let mut out = String::from(prefix);
    for byte in slash.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::Encoding;
    use super::TrustChoice;
    use super::first_location;
    use super::load_trust_from;
    use super::store_trust_at;
    use serde_json::json;

    #[test]
    fn interactive_hover_is_answered_before_the_bulk_queue_finishes() {
        use std::sync::{Arc, Mutex, atomic::AtomicBool, mpsc};
        let root = crate::test_support::TempDir::new("interactive");
        let uri = super::file_uri(&root.join("lib.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        let inbox = super::hover::Inbox::new(vec![("lib.rs".into(), "foo".into())]);
        let ticket = inbox.client.request("lib.rs", 0, 0, || {}).unwrap();
        tx.send(json!({"id":1,"result":{"contents":"fn foo()"}}))
            .unwrap();
        tx.send(json!({"id":2,"result":null})).unwrap();
        tx.send(json!({"id":3,"result":{"uri":uri,"range":{"start":{"line":6}}}}))
            .unwrap();
        drop(tx);
        let mut conn = super::Conn {
            kind: super::AnalyzerKind::Rust,
            _data: None,
            supports_type: true,
            encoding: Encoding::Utf16,
            inbox: Some(inbox),
            snapshot: None,
            server: None,
            writing: Arc::default(),
            stdin: Box::new(std::io::sink()),
            rx,
            next: 1,
            deferred: std::collections::BTreeMap::new(),
            quiescent: false,
            rust: super::recovery::CargoWorkspace::default(),
            stderr: Arc::new(Mutex::new(String::new())),
        };
        let docs = std::collections::HashMap::from([("lib.rs", super::Document::new("foo", uri))]);
        let queries = [super::AnalysisQuery {
            macro_call: false,
            file: "lib.rs".into(),
            name: "foo".into(),
            start: 0,
            end: 3,
        }];
        let Ok(links) = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &AtomicBool::default(),
            &mut |p| {
                if p.completed == 1 {
                    assert_eq!(ticket.text(), Some("fn foo()"));
                }
            },
            (2, None),
        ) else {
            panic!("lost definition reply")
        };
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_line, 7);
    }

    #[test]
    fn pipeline_matches_reordered_replies_and_ignores_duplicates() {
        use std::sync::{Arc, Mutex, atomic::AtomicBool, mpsc};
        let root = crate::test_support::TempDir::new("replies");
        let uri = super::file_uri(&root.join("target.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        // A server request may reuse a client ID. The second reply
        // precedes the first and a duplicate must not advance the window.
        tx.send(json!({"id":1,"method":"server/request"})).unwrap();
        for (id, line) in [(2, 9), (2, 99), (1, 3)] {
            tx.send(json!({"id":id,"result":{"uri":uri,"range":{"start":{"line":line}}}}))
                .unwrap();
        }
        drop(tx);
        let mut conn = super::Conn {
            kind: super::AnalyzerKind::Rust,
            _data: None,
            supports_type: true,
            encoding: Encoding::Utf16,
            inbox: None,
            snapshot: None,
            server: None,
            writing: Arc::default(),
            stdin: Box::new(std::io::sink()),
            rx,
            next: 1,
            deferred: std::collections::BTreeMap::new(),
            quiescent: false,
            rust: super::recovery::CargoWorkspace::default(),
            stderr: Arc::new(Mutex::new(String::new())),
        };
        let doc = super::Document::new("a\r\n😀b", uri);
        assert_eq!(doc.position(7, Encoding::Utf16), (1, 2));
        assert_eq!(doc.position(7, Encoding::Utf8), (1, 4));
        let docs = std::collections::HashMap::from([("lib.rs", doc)]);
        let queries = [(0, "a"), (7, "b")].map(|(start, name)| super::AnalysisQuery {
            macro_call: false,
            file: "lib.rs".into(),
            start,
            end: start + 1,
            name: name.into(),
        });
        let mut counts = Vec::new();
        let Ok(links) = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &AtomicBool::new(false),
            &mut |p| counts.push(p.completed),
            (2, None),
        ) else {
            panic!("lost a reply")
        };
        assert_eq!(counts.last(), Some(&2));
        assert_eq!(
            links
                .iter()
                .map(|link| (link.start, link.target_line))
                .collect::<Vec<_>>(),
            [(0, 4), (7, 10)]
        );
    }

    pub(super) fn test_connection(rx: std::sync::mpsc::Receiver<serde_json::Value>) -> super::Conn {
        use std::sync::{Arc, Mutex};
        super::Conn {
            kind: super::AnalyzerKind::Rust,
            _data: None,
            supports_type: true,
            encoding: Encoding::Utf16,
            inbox: None,
            snapshot: None,
            server: None,
            writing: Arc::default(),
            stdin: Box::new(std::io::sink()),
            rx,
            next: 1,
            deferred: std::collections::BTreeMap::new(),
            quiescent: false,
            rust: super::recovery::CargoWorkspace::default(),
            stderr: Arc::new(Mutex::new(String::new())),
        }
    }
    #[test]
    fn dependency_reload_does_not_publish_failed_definition_queries_as_misses() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let root = crate::test_support::TempDir::new("failed-definitions");
        let uri = super::file_uri(&root.join("lib.rs")).unwrap();
        let docs = std::collections::HashMap::from([("lib.rs", super::Document::new("run", uri))]);
        let queries = [super::AnalysisQuery {
            file: "lib.rs".into(),
            name: "run".into(),
            start: 0,
            end: 3,
            macro_call: false,
        }];
        for (reply, success) in [
            (json!({"error":{"code":-32603}}), false),
            (json!({"result":null}), true),
        ] {
            let (tx, rx) = mpsc::channel();
            let mut conn = test_connection(rx);
            conn.rust.recovering = true;
            let mut message = reply;
            message["id"] = json!(1);
            tx.send(message).unwrap();
            let result = super::query_definitions(
                &mut conn,
                &root,
                &docs,
                &queries,
                &AtomicBool::default(),
                &mut |_| {},
                (2, None),
            );
            assert_eq!(result.is_ok(), success);
        }
    }

    #[test]
    fn dependency_reload_rejects_unhealthy_workspace() {
        interrupted_reload("error");
    }

    #[test]
    fn dependency_reload_can_retry_cancelled_navigation_without_fetch() {
        interrupted_reload("ok");
    }

    fn interrupted_reload(health: &str) {
        use super::recovery::{Mode, Request, Update};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };
        use std::time::Duration;
        let root = crate::test_support::TempDir::new("reload-interrupted");
        let (tx, rx) = mpsc::channel();
        let mut conn = test_connection(rx);
        conn.rust.missing = true;
        let client = super::hover::start(conn, root.to_path_buf(), &[]).unwrap();
        let mut index = crate::symbols::SymbolIndex::default();
        index.set_hover(super::AnalyzerKind::Rust, Some(Arc::clone(&client)));
        let (updates, changes) = mpsc::channel();
        let request = || Request::new(&Arc::downgrade(&client), client.generation(), Mode::Reload);
        let cancel = Arc::new(AtomicBool::default());
        let first = AtomicBool::new(true);
        let stop = health == "ok";
        assert!(request().unwrap().start(
            &Arc::new(index),
            Arc::clone(&cancel),
            updates,
            move || {
                if stop && !first.swap(false, Ordering::Relaxed) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        ));
        let next = || changes.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), Update::Reloading));
        tx.send(json!({"id":1,"result":null})).unwrap();
        tx.send(json!({"method":"experimental/serverStatus","params":{"quiescent":true,"health":health,"message":if stop {None} else {Some("failed to load workspace")}}})).unwrap();
        if stop {
            assert!(matches!(next(), Update::Refreshing));
        }
        assert!(matches!(next(), Update::Done(Err(_))));
        assert!(request().is_some(), "offline retry must remain available");
        if !stop {
            // A late healthy status can resolve types, but cannot repair navigation.
            tx.send(json!({"method":"experimental/serverStatus","params":{"quiescent":true,"health":"ok"}})).unwrap();
            let (wake, done) = mpsc::channel();
            let _ticket = client
                .request("lib.rs", 0, 0, move || wake.send(()).unwrap())
                .unwrap();
            tx.send(json!({"id":2,"result":{"contents":"let n: usize"}}))
                .unwrap();
            tx.send(json!({"id":3,"result":null})).unwrap();
            done.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        assert_eq!(
            client.dependency_offer(),
            Some(super::recovery::Offer::RetryNavigation)
        );
    }

    #[test]
    fn dependency_status_follows_late_workspace_events() {
        use std::sync::mpsc;
        let root = crate::test_support::TempDir::new("late-status");
        let (tx, rx) = mpsc::channel();
        let client = super::hover::start(test_connection(rx), root.to_path_buf(), &[]).unwrap();
        for (id, message, missing) in [
            (
                1,
                Some("cargo metadata: no matching package named egui found (--offline)"),
                true,
            ),
            (3, None, false),
        ] {
            tx.send(json!({"method":"experimental/serverStatus","params":{"quiescent":true,"message":message}})).unwrap();
            let (wake, done) = mpsc::channel();
            let _ticket = client
                .request("lib.rs", 0, 0, move || wake.send(()).unwrap())
                .unwrap();
            tx.send(json!({"id":id,"result":{"contents":"let n: usize"}}))
                .unwrap();
            tx.send(json!({"id":id+1,"result":null})).unwrap();
            done.recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(client.recovery.missing(), missing);
        }
    }

    #[test]
    fn dependency_recovery_rejects_a_new_head_with_identical_sources() {
        use super::recovery::{Job, Update};
        use crate::test_support::{TempDir, git};
        use std::sync::{Arc, mpsc};
        let root = TempDir::new("changed-head");
        let (_tx, rx) = mpsc::channel();
        let mut conn = test_connection(rx);
        conn.rust.missing = true;
        let client = super::hover::start(conn, root.to_path_buf(), &[]).unwrap();
        git(&root, &["init", "-q"]);
        git(&root, &["commit", "--allow-empty", "-m", "new"]);
        let mut index = crate::symbols::SymbolIndex::default();
        index.set_hover(super::AnalyzerKind::Rust, Some(Arc::clone(&client)));
        let (updates, changes) = mpsc::channel();
        assert!(client.recovery.submit(Job {
            index: Arc::new(index),
            mode: super::recovery::Mode::Reload,
            cancel: Arc::default(),
            updates,
            wake: Box::new(|| {})
        }));
        assert!(
            matches!(changes.recv_timeout(std::time::Duration::from_secs(3)),Ok(Update::Done(Err(reason))) if reason.contains("changed"))
        );
    }

    #[test]
    fn dependency_reload_reuses_the_live_client_and_retries_the_closure() {
        use super::recovery::{Job, Update};
        use std::sync::{Arc, atomic::AtomicBool, mpsc};
        use std::time::Duration;
        let path = "lib.rs";
        let src = "fn sample(ctx: &egui::Context) { ctx.input(|i| i.time); unknown().update(); }\nstruct A; impl A {\nfn update(&self) {} }";
        let root = crate::test_support::TempDir::with_files("closure", &[(path, src)]);
        let mut index = crate::symbols::index_repo(&root);
        let line = super::interaction::SourceLine {
            file: path,
            number: Some(1),
            diff_kind: None,
            text: src.lines().next().unwrap(),
            tokens: &[],
            index: Some(&index),
        };
        let target = line.target(src.find("i|").unwrap()).unwrap();
        assert_eq!(target.name, "i");
        assert!(target.actions.kind.supports_type());
        let (row, column) =
            super::hover::hover_position(&index, line.file, target.name, 1, target.byte_column)
                .unwrap();
        let (tx, rx) = mpsc::channel();
        let mut conn = test_connection(rx);
        conn.note(&json!({"method":"experimental/serverStatus","params":{
            "quiescent":true, "message":"cargo metadata: no matching package named egui found in offline mode (--offline)"
        }}));
        let client =
            super::hover::start(conn, root.to_path_buf(), &[(path.into(), src.into())]).unwrap();
        assert!(client.recovery.missing());

        index.set_hover(super::AnalyzerKind::Rust, Some(Arc::clone(&client)));
        index.replace_semantic(
            super::AnalyzerKind::Swift,
            vec![super::SemanticLink {
                file: "app.swift".into(),
                start: 0,
                end: 4,
                target_file: "lib.swift".into(),
                target_line: 1,
                target_utf16: None,
                target_name: "show".into(),
            }],
        );
        let (updates, changes) = mpsc::channel();
        let submit = |mode| {
            client.recovery.submit(Job {
                index: Arc::new(index.clone()),
                mode,
                cancel: Arc::new(AtomicBool::default()),
                updates: updates.clone(),
                wake: Box::new(|| {}),
            })
        };
        let next = || changes.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(submit(super::recovery::Mode::Fetch));
        assert!(matches!(next(),Update::Done(Err(reason)) if reason.contains("lockfile")));
        let request = super::recovery::Request::new(
            &Arc::downgrade(&client),
            client.generation(),
            super::recovery::Mode::Reload,
        )
        .unwrap();
        let mut replacement = index.clone();
        let (other, _) = super::hover::fixture();
        replacement.set_hover(super::AnalyzerKind::Rust, Some(other));
        assert!(!request.start(
            &Arc::new(replacement),
            Arc::default(),
            updates.clone(),
            || {}
        ));
        assert!(request.start(&Arc::new(index.clone()), Arc::default(), updates, || {}));
        assert!(matches!(next(), Update::Reloading));
        tx.send(json!({"id":1,"result":null})).unwrap();
        tx.send(json!({"method":"experimental/serverStatus","params":{"quiescent":false,"message":null}})).unwrap();
        tx.send(json!({"method":"experimental/serverStatus","params":{"quiescent":true,"message":null}})).unwrap();
        assert!(matches!(next(), Update::Refreshing));
        assert!(index.semantic_queries().iter().any(|q| q.name == "update"));
        let hover_id = 2 + index.semantic_queries().len();
        let uri = super::file_uri(&root.join(path)).unwrap();
        for id in 2..hover_id {
            tx.send(
                json!({"id":id,"result":{"uri":uri,"range":{"start":{"line":2,"character":3}}}}),
            )
            .unwrap();
        }
        assert!(!client.recovery.missing());
        assert_eq!(client.recovery.epoch(), 1);
        let Update::Done(Ok(refreshed)) = next() else {
            panic!("expected refreshed index");
        };
        assert!(refreshed.has_semantic(super::AnalyzerKind::Rust));
        assert!(refreshed.has_semantic(super::AnalyzerKind::Swift));
        let selected = super::hover::client_for(Some(&refreshed), None, path).unwrap();
        assert!(Arc::ptr_eq(selected, &client));
        let (wake, done) = mpsc::channel();
        let ticket = selected
            .request(path, row, column, move || wake.send(()).unwrap())
            .unwrap();
        tx.send(json!({"id":hover_id,"result":{"contents":{"kind":"markdown","value":"```rust\ni: &InputState\n```"}}})).unwrap();
        tx.send(json!({"id":hover_id+1,"result":null})).unwrap();
        tx.send(json!({"id":hover_id+2,"result":null})).unwrap();
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(ticket.text(), Some("i: &InputState"));
    }
    #[test]
    fn cold_hover_drain_preserves_only_pending_replies() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut conn = test_connection(rx);
        conn.deferred.insert(17, None);
        tx.send(json!({"id":17,"method":"workspace/configuration"}))
            .unwrap();
        tx.send(json!({"id":99,"result":null})).unwrap();
        let reply = json!({"id":17,"result":{"uri":"file:///example.rs"}});
        tx.send(reply.clone()).unwrap();
        drop(tx);
        assert!(!conn.drain(std::time::Duration::from_secs(1)));
        assert_eq!(conn.deferred.len(), 1);
        assert_eq!(conn.deferred[&17], Some(reply));
    }

    #[test]
    fn hierarchy_selection_column_uses_the_same_range_as_the_line() {
        let item = json!([{"range":{"start":{"line":1,"character":0}},
            "selectionRange":{"start":{"line":2,"character":9}}}]);
        assert_eq!(super::selection_column(&item), Some(9));
    }

    #[test]
    fn preempting_an_active_window_preserves_all_background_replies() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let root = crate::test_support::TempDir::new("preempt");
        let uri = super::file_uri(&root.join("lib.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        for id in 1..=16 {
            tx.send(json!({"id":id,"result":null})).unwrap();
        }
        // Request 17 finishes between the interactive hover and its type lookup.
        tx.send(json!({"id":18,"result":{"contents":"fn f()"}}))
            .unwrap();
        tx.send(json!({"id":17,"result":{"uri":uri,"range":{"start":{"line":8}}}}))
            .unwrap();
        tx.send(json!({"id":19,"result":null})).unwrap();
        drop(tx);
        let mut conn = test_connection(rx);
        let source = "f ".repeat(17);
        let inbox = super::hover::Inbox::new(vec![("lib.rs".into(), source.clone())]);
        let client = std::sync::Arc::clone(&inbox.client);
        conn.inbox = Some(inbox);
        let docs =
            std::collections::HashMap::from([("lib.rs", super::Document::new(&source, uri))]);
        let queries: Vec<_> = (0..17)
            .map(|i| super::AnalysisQuery {
                file: "lib.rs".into(),
                name: "f".into(),
                start: i * 2,
                end: i * 2 + 1,
                macro_call: false,
            })
            .collect();
        let mut ticket = None;
        let Ok(links) = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &AtomicBool::default(),
            &mut |p| {
                if p.completed == 16 {
                    ticket = client.request("lib.rs", 0, 0, || {});
                }
            },
            (2, None),
        ) else {
            panic!("lost reply")
        };
        assert_eq!(ticket.unwrap().text(), Some("fn f()"));
        assert_eq!(links.len(), 1);
        assert_eq!((links[0].start, links[0].target_line), (32, 9));
    }

    #[test]
    fn server_name_byte_distinguishes_the_method_from_its_parameter() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let source =
            "struct A; impl A { fn ui(&self, ui: u8) {} }\nfn caller(x: Unknown) { x.ui(0); }";
        let root = crate::test_support::TempDir::with_files("same-line", &[("lib.rs", source)]);
        let mut index = crate::symbols::index_repo(&root);
        let uri = super::file_uri(&root.join("lib.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        let column = source.find("ui(").unwrap();
        tx.send(
            json!({"id":1,"result":{"uri":uri,"range":{"start":{"line":0,"character":column}}}}),
        )
        .unwrap();
        drop(tx);
        let mut conn = test_connection(rx);
        let docs = std::collections::HashMap::from([("lib.rs", super::Document::new(source, uri))]);
        let start = u32::try_from(source.rfind("ui(").unwrap()).unwrap();
        let queries = [super::AnalysisQuery {
            file: "lib.rs".into(),
            name: "ui".into(),
            start,
            end: start + 2,
            macro_call: false,
        }];
        let Ok(links) = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &AtomicBool::default(),
            &mut |_| {},
            (2, None),
        ) else {
            panic!("lost reply")
        };
        index.replace_semantic(super::AnalyzerKind::Rust, links);
        let method = index
            .symbols
            .iter()
            .find(|s| s.name == "ui" && s.is_function())
            .unwrap();
        let path = index.call_path_for(&method.address);
        assert_eq!(path.chains.len(), 1);
        assert_eq!(path.chains[0][0].name, "caller");
    }
    #[test]
    fn cancelled_definition_retries_without_replaying_completed_positions() {
        use std::sync::{atomic::AtomicBool, mpsc};
        let root = crate::test_support::TempDir::new("replies");
        let uri = super::file_uri(&root.join("target.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(json!({"id":1,"error":{"code":-32801}})).unwrap();
        for (id, line) in [(2, 9), (3, 3)] {
            tx.send(json!({"id":id,"result":{"uri":uri,"range":{"start":{"line":line}}}}))
                .unwrap();
        }
        drop(tx);
        let mut conn = test_connection(rx);
        let doc = super::Document::new("a\r\n😀b", uri);
        assert_eq!(doc.position(7, Encoding::Utf16), (1, 2));
        assert_eq!(doc.position(7, Encoding::Utf8), (1, 4));
        let docs = std::collections::HashMap::from([("lib.rs", doc)]);
        let queries = [(0, "a"), (7, "b"), (7, "b")].map(|(start, name)| super::AnalysisQuery {
            macro_call: false,
            file: "lib.rs".into(),
            start,
            end: start + 1,
            name: name.into(),
        });
        let mut counts = Vec::new();
        let Ok(links) = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &AtomicBool::new(false),
            &mut |p| counts.push(p.completed),
            (2, None),
        ) else {
            panic!("lost a reply")
        };
        assert_eq!(counts.last(), Some(&2));
        assert_eq!(conn.next, 4);
        assert_eq!(
            links
                .iter()
                .map(|link| (link.start, link.target_line))
                .collect::<Vec<_>>(),
            [(0, 4), (7, 10)]
        );
    }

    #[test]
    fn publishes_a_partial_snapshot_and_honors_cancellation_before_refilling() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            mpsc,
        };
        let root = crate::test_support::TempDir::new("partial");
        let uri = super::file_uri(&root.join("lib.rs")).unwrap();
        let (tx, rx) = mpsc::channel();
        for id in 1..=5000 {
            tx.send(json!({"id":id,"result":{"uri":uri,"range":{"start":{"line":9}}}}))
                .unwrap();
        }
        drop(tx);
        let mut conn = test_connection(rx);
        let source = "f ".repeat(5000);
        let docs =
            std::collections::HashMap::from([("lib.rs", super::Document::new(&source, uri))]);
        let queries: Vec<_> = (0..5000)
            .map(|i| super::AnalysisQuery {
                file: "lib.rs".into(),
                name: "f".into(),
                start: i * 2,
                end: i * 2 + 1,
                macro_call: false,
            })
            .collect();
        let cancel = AtomicBool::default();
        let mut published = 0;
        let result = super::query_definitions(
            &mut conn,
            &root,
            &docs,
            &queries,
            &cancel,
            &mut |_| {},
            (
                6,
                Some(super::schedule::Sweep {
                    publish: &mut |links| {
                        published = links.len();
                        assert!(links.iter().all(|l| l.target_line == 10));
                        cancel.store(true, Ordering::Relaxed);
                        Ok(())
                    },
                }),
            ),
        );
        assert!(matches!(result, Err(super::DriveError::Cancelled)));
        assert!((1..5000).contains(&published));
        assert_eq!(usize::try_from(conn.next).unwrap(), published + 1);
    }

    #[test]
    fn trust_choice_round_trips_and_ignores_a_different_root() {
        let dir = crate::test_support::TempDir::new("trust");
        let root = crate::test_support::TempDir::new("trust-root");
        let other = crate::test_support::TempDir::new("trust-other");
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Ask);
        store_trust_at(&dir, &root, TrustChoice::Syntax).unwrap();
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Syntax);
        assert_eq!(load_trust_from(&dir, &other), TrustChoice::Ask);
        store_trust_at(&dir, &root, TrustChoice::Trusted).unwrap();
        assert_eq!(load_trust_from(&dir, &root), TrustChoice::Trusted);
    }

    #[test]
    fn store_trust_at_returns_an_error_when_target_dir_is_a_file() {
        let dir =
            crate::test_support::TempDir::with_files("trust-err", &[("blocked", "not a dir")]);
        let root = crate::test_support::TempDir::new("trust-err-root");
        let err = store_trust_at(&dir.join("blocked"), &root, TrustChoice::Trusted)
            .expect_err("writing trust into a regular file path must fail");
        assert!(err.contains("Could not save project trust choice"), "{err}");
    }

    #[test]
    fn missing_component_stderr_names_the_toolchain() {
        let text = "error: Unknown binary 'rust-analyzer' in official toolchain '1.83.0-x86_64-unknown-linux-gnu'.";
        let message = super::explain_analyzer_failure(text);
        assert!(
            message.contains("1.83.0-x86_64-unknown-linux-gnu"),
            "{message}"
        );
        assert!(
            message.contains("rustup component add rust-analyzer"),
            "{message}"
        );
        assert!(!message.to_lowercase().contains("exited"), "{message}");
    }

    #[test]
    fn windows_crash_reports_the_panic_not_the_thread_start() {
        let stderr = "\
thread 'main' panicked at crates/paths/src/lib.rs:90:5:
file URI is not a path: file://C%3A%5Crepo
stack backtrace:
   0: std::panicking::begin_panic
  12: RtlUserThreadStart
";
        let message = super::exited_message(stderr);
        assert!(message.contains("panicked at"), "{message}");
        assert!(message.contains("file URI is not a path"), "{message}");
        assert!(!message.contains("RtlUserThreadStart"), "{message}");
    }

    #[test]
    fn windows_project_path_is_a_file_uri_rust_analyzer_can_open() {
        assert_eq!(
            super::file_uri_from_absolute(r"C:\repo\src"),
            "file:///C:/repo/src"
        );
        assert_eq!(
            super::file_uri_from_absolute(r"\\?\C:\repo"),
            "file:///C:/repo"
        );
        assert_eq!(
            super::file_uri_from_absolute("/tmp/my repo"),
            "file:///tmp/my%20repo"
        );
        assert_eq!(
            super::file_uri_from_absolute(r"\\server\share\repo"),
            "file://server/share/repo"
        );
        let path = super::uri_path("file:///C:/repo/src/ui.rs").unwrap();
        assert_eq!(path, std::path::PathBuf::from("C:/repo/src/ui.rs"));
        let rel = super::rel_under(std::path::Path::new("C:/repo"), "file:///C:/repo/src/ui.rs");
        assert_eq!(rel.as_deref(), Some("src/ui.rs"));
    }

    #[test]
    fn stderr_keeps_the_panic_at_the_start() {
        let mut buf = String::new();
        super::remember_stderr(&mut buf, "thread 'main' panicked at src/lib.rs:1:1:\n");
        super::remember_stderr(&mut buf, &format!("{}\n", "x".repeat(5000)));
        assert!(buf.contains("panicked at"), "{buf}");
        assert!(buf.len() <= 4000, "{}", buf.len());
    }

    #[test]
    fn project_without_the_component_is_not_a_bare_exit() {
        let root = crate::test_support::TempDir::new("ra-toolchain");
        let listed = std::process::Command::new("rustup")
            .args(["toolchain", "list"])
            .output();
        let Ok(output) = listed else {
            let message = super::resolve_rust_analyzer(&root).unwrap_err();
            assert!(
                message.contains("not installed") || message.contains("Could not resolve names"),
                "{message}"
            );
            assert!(!message.contains("exited"), "{message}");
            return;
        };
        if !output.status.success() {
            return;
        }
        let list = String::from_utf8_lossy(&output.stdout);
        let mut missing = None;
        for line in list.lines() {
            let Some(name) = line.split_whitespace().next() else {
                continue;
            };
            if name == "no" {
                continue;
            }
            let present = std::process::Command::new("rustup")
                .args(["which", "--toolchain", name, "rust-analyzer"])
                .env_remove("RUSTUP_TOOLCHAIN")
                .output()
                .is_ok_and(|which| which.status.success());
            if !present {
                missing = Some(name.to_owned());
                break;
            }
        }
        let Some(missing) = missing else {
            assert!(
                super::resolve_rust_analyzer(&root).is_ok(),
                "an installed component should resolve"
            );
            return;
        };
        std::fs::write(
            root.join("rust-toolchain.toml"),
            format!("[toolchain]\nchannel = \"{missing}\"\n"),
        )
        .unwrap();
        let message = super::resolve_rust_analyzer(&root)
            .expect_err("a toolchain without the component must not look installed");
        assert!(
            message.contains(&missing) || message.contains("toolchain"),
            "{message}"
        );
        assert!(
            message.contains("rustup component add rust-analyzer"),
            "{message}"
        );
        assert!(!message.contains("exited"), "{message}");
    }

    #[test]
    fn definition_result_keeps_a_file_inside_the_repo() {
        let root = crate::test_support::TempDir::new("loc-root");
        let uri = format!("file://{}/src/ui.rs", root.display());
        let result = json!({
            "uri": uri,
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }
        });
        let (path, line) = first_location(Some(&result), &root).unwrap();
        assert_eq!(path, "src/ui.rs");
        assert_eq!(line, 1);
        let outside = json!({
            "uri": "file:///usr/lib/rustlib/src/lib.rs",
            "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 1 } }
        });
        assert!(first_location(Some(&outside), &root).is_none());
    }

    #[test]
    fn rust_and_swift_definition_arrays_must_be_unambiguous() {
        let root = crate::test_support::TempDir::new("loc-overloads");
        for extension in ["rs", "swift"] {
            let file = format!("src/main.{extension}");
            let uri = super::file_uri(&root.join(&file)).unwrap();
            let other = super::file_uri(&root.join(format!("src/other.{extension}"))).unwrap();
            let location = |uri: &str, column| {
                json!({
                    "uri": uri,
                    "range": {"start": {"line": 1, "character": column}}
                })
            };
            let first = location(&uri, 3);
            assert_eq!(
                first_location(Some(&json!([first])), &root),
                Some((file, 2))
            );
            for second in [location(&uri, 12), location(&other, 3)] {
                assert!(first_location(Some(&json!([first, second])), &root).is_none());
            }
            let link = |uri: &str| {
                json!({
                    "targetUri": uri,
                    "targetSelectionRange": {"start": {"line": 0, "character": 0}}
                })
            };
            assert!(first_location(Some(&json!([link(&uri), link(&other)])), &root).is_none());
        }
    }

    #[test]
    fn macro_hierarchy_requires_one_matching_callable_and_uses_its_name_line() {
        let root = crate::test_support::TempDir::new("hierarchy");
        let query = super::AnalysisQuery {
            file: "src/lib.rs".into(),
            start: 0,
            end: 5,
            name: "click".into(),
            macro_call: true,
        };
        let mut method = json!({
            "uri": super::file_uri(&root.join("src/ui.rs")).unwrap(),
            "name": "click", "kind": 6,
            "range": {"start": {"line": 1}},
            "selectionRange": {"start": {"line": 3}}
        });
        let target = |items| super::query_location(&query, Some(&items), &root);
        assert_eq!(target(json!([method])), Some(("src/ui.rs".to_owned(), 4)));
        assert_eq!(target(json!([method, method])), None);
        method["kind"] = json!(13);
        assert_eq!(target(json!([method])), None);
        method["kind"] = json!(12);
        method["name"] = json!("other");
        assert_eq!(target(json!([method])), None);
    }

    #[test]
    #[ignore = "requires rust-analyzer, Cargo and rust-src"]
    fn real_analyzer_distinguishes_expanded_and_quoted_calls() {
        let src = "macro_rules! verify { ($e:expr) => { assert!($e) } }
macro_rules! quote_only { ($e:expr) => { stringify!($e) } }
fn click() -> bool { true }
#[test] fn menu() { verify!(click()); }
fn quoted() { quote_only!(click()); }
";
        let root = crate::test_support::TempDir::with_files(
            "ra-macros",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname='demo'\nversion='0.1.0'\nedition='2021'\n",
                ),
                ("src/lib.rs", src),
            ],
        );
        let mut index = crate::symbols::index_repo_cached(&root, None);
        let outcome = super::index_with_rust_analyzer_with_progress(
            &root,
            &index.rust_sources(),
            index.semantic_queries(),
            &std::sync::atomic::AtomicBool::new(false),
            super::Launch::default(),
            |_| {},
            drop,
        );
        let super::AnalysisOutcome::Ready(links) = outcome else {
            panic!("rust-analyzer failed: {outcome:?}");
        };
        index.replace_semantic(super::AnalyzerKind::Rust, links);
        let path = index.textual_call_path("click");
        assert_eq!(path.chains.len(), 1, "{path:?}");
        assert_eq!(path.chains[0][0].name, "menu");
    }

    #[test]
    fn pre_cancelled_analysis_returns_cancelled_without_spawning() {
        use std::sync::atomic::AtomicBool;

        let root = crate::test_support::TempDir::new("ra-pre-cancel");
        let cancel = AtomicBool::new(true);
        let mut stages = Vec::new();
        let outcome = super::index_with_rust_analyzer_with_progress(
            &root,
            &[],
            &[],
            &cancel,
            super::Launch::default(),
            |progress| {
                stages.push(progress.stage);
            },
            |_| unreachable!(),
        );
        assert!(matches!(outcome, super::AnalysisOutcome::Cancelled));
        assert_eq!(stages, []);
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_interrupts_blocked_analyzer_writes() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let root = crate::test_support::TempDir::new("blocked-analyzer");
        let bin = root.join("server");
        // Accept initialization, then keep the pipe open without reading.
        let response = r#"{"id":1,"result":{}}"#;
        root.write(
            "server",
            &format!(
                "#!/bin/sh\nprintf 'Content-Length: {}\\r\\n\\r\\n{}'\nexec sleep 4\n",
                response.len(),
                response
            ),
        );
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let files = [("src/lib.rs".to_owned(), " ".repeat(2 * 1024 * 1024))];
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::Relaxed);
            });
            super::drive(
                &bin,
                &root,
                &files,
                &[],
                &cancel,
                &mut |_| {},
                super::Launch::default(),
            )
        });
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "write blocked until the server exited"
        );
        assert!(matches!(result, Err(super::DriveError::Cancelled)));
    }

    #[cfg(unix)]
    #[test]
    fn cancellable_command_terminates_child_when_cancelled() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        use std::sync::atomic::Ordering;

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
