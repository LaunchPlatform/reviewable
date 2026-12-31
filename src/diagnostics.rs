//! Local, best-effort diagnostics. Only fixed labels and reviewed metadata cross
//! this boundary. No global log facade or third-party events.
pub mod capture;
pub(crate) mod github;
mod storage;

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, SyncSender};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}
use Level::{Debug, Error, Info, Trace, Warn};

fn configured(value: &str) -> Level {
    match value
        .trim()
        .strip_prefix("reviewable=")
        .unwrap_or(value.trim())
        .to_ascii_lowercase()
        .as_str()
    {
        "error" => Error,
        "warn" => Warn,
        "debug" => Debug,
        "trace" => Trace,
        _ => Info,
    }
}

static BASE: OnceLock<Level> = OnceLock::new();
static VERBOSE: AtomicBool = AtomicBool::new(false);
static AVAILABLE: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static CHANNEL: OnceLock<SyncSender<Command>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) fn level() -> Level {
    #[cfg(test)]
    if CAPTURE.with_borrow(Option::is_some) {
        return Trace;
    }
    let base = BASE.get().copied().unwrap_or(Info);
    if verbose() { base.max(Debug) } else { base }
}
pub(crate) fn verbose() -> bool {
    VERBOSE.load(Relaxed)
}
pub(crate) fn toggle() {
    VERBOSE.fetch_xor(true, Relaxed);
}
fn build() -> String {
    format!(
        "Reviewable {} ({}, {}, {}-{})",
        env!("CARGO_PKG_VERSION"),
        env!("REVIEWABLE_BUILD_REVISION"),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}
pub(crate) fn summary() -> String {
    format!(
        "{} • {} • {} • {} dropped",
        build(),
        match level() {
            Error => "ERROR",
            Warn => "WARN",
            Info => "INFO",
            Debug => "DEBUG",
            Trace => "TRACE",
        },
        if AVAILABLE.load(Relaxed) {
            "local logs"
        } else {
            "logs unavailable"
        },
        DROPPED.load(Relaxed)
    )
}

thread_local! {
    static CURRENT: Cell<Option<(u64,Instant)>> = const {Cell::new(None)};
}

#[derive(Clone, serde::Serialize)]
struct Record {
    unix_ms: u128,
    pid: u32,
    operation: u64,
    elapsed_ms: u128,
    level: Level,
    component: &'static str,
    event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<github::Fields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<capture::Detail>,
}
enum Command {
    Write(Box<Record>),
    Manage(Action, Reply),
    Stop,
}

fn enqueue(command: Command) {
    if let Some(tx) = CHANNEL.get()
        && tx.try_send(command).is_err()
    {
        DROPPED.fetch_add(1, Relaxed);
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Action {
    Open,
    Clear,
}
impl Action {
    pub(crate) fn failure(self) -> &'static str {
        match self {
            Self::Open => "Could not open the logs folder.",
            Self::Clear => "Could not clear logs. Check storage and try again.",
        }
    }
    pub(crate) fn submit(self, notify: Option<egui::Context>) -> Option<mpsc::Receiver<bool>> {
        let (tx, rx) = mpsc::channel();
        CHANNEL
            .get()?
            .try_send(Command::Manage(self, Reply { tx, notify }))
            .ok()?;
        Some(rx)
    }
}

struct Reply {
    tx: mpsc::Sender<bool>,
    notify: Option<egui::Context>,
}
impl Reply {
    fn finish(self, result: &std::io::Result<()>) {
        let _ = self.tx.send(result.is_ok());
        if let Some(ctx) = self.notify {
            ctx.request_repaint();
        }
    }
}

pub(crate) fn event(level: Level, component: &'static str, event: &'static str) {
    emit(level, component, event, None);
}
fn enabled(severity: Level) -> bool {
    severity <= level() || capture::enabled()
}

fn emit(
    severity: Level,
    component: &'static str,
    event: &'static str,
    github: Option<github::Fields>,
) {
    record(severity, component, event, github, None);
}

fn record(
    severity: Level,
    component: &'static str,
    event: &'static str,
    github: Option<github::Fields>,
    detail: Option<capture::Detail>,
) {
    let rolling = detail.is_none() && severity <= level();
    if !rolling && !capture::enabled() {
        return;
    }
    #[cfg(not(test))]
    if !capture::enabled() && CHANNEL.get().is_none() {
        return;
    }
    let (operation, start) = CURRENT
        .get()
        .unwrap_or_else(|| (NEXT.fetch_add(1, Relaxed), Instant::now()));
    let record = Record {
        unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
        pid: std::process::id(),
        operation,
        elapsed_ms: start.elapsed().as_millis(),
        level: severity,
        component,
        event,
        build: (event == "startup").then(build),
        github,
        detail,
    };
    #[cfg(test)]
    CAPTURE.with_borrow_mut(|lines| {
        if let Some(lines) = lines {
            lines.push(serde_json::to_string(&record).unwrap());
        }
    });
    if rolling {
        if capture::enabled() {
            capture::enqueue(record.clone());
        }
        enqueue(Command::Write(Box::new(record)));
    } else {
        capture::enqueue(record);
    }
}

#[cfg(test)]
thread_local! {pub(crate) static CAPTURE:std::cell::RefCell<Option<Vec<String>>>=const{std::cell::RefCell::new(None)};}

/// Nested calls share the enclosing job's ID. Restore the caller on unwind.
pub(crate) struct Scope(Option<(u64, Instant)>);
pub(crate) fn scope(component: &'static str, name: &'static str) -> Scope {
    let previous = CURRENT.get();
    if previous.is_none() {
        CURRENT.set(Some((NEXT.fetch_add(1, Relaxed), Instant::now())));
    }
    event(Debug, component, name);
    Scope(previous)
}
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Keep alive through the native event loop so shutdown drains queued records.
#[derive(Debug)]
pub struct Guard(Option<std::thread::JoinHandle<()>>);
impl Guard {
    /// Record a native event loop failure without rendering the underlying error.
    pub fn startup_failed(&self) {
        event(Error, "app", "native_failed");
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        event(Info, "app", "shutdown");
        if let Some(handle) = self.0.take()
            && let Some(tx) = CHANNEL.get()
        {
            drain(&handle, || tx.try_send(Command::Stop).is_ok());
        }
    }
}

fn drain(handle: &std::thread::JoinHandle<()>, stop: impl Fn() -> bool) {
    // The event loop has exited. Bound both queue admission and the
    // drain itself, even when the filesystem stops responding.
    let deadline = Instant::now() + std::time::Duration::from_millis(250);
    let mut stopping = false;
    while !handle.is_finished() && Instant::now() < deadline {
        if !stopping {
            stopping = stop();
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Initialize once at GUI startup. Missing storage never prevents launch.
pub fn start() -> Guard {
    let _ = BASE.set(configured(&std::env::var("RUST_LOG").unwrap_or_default()));
    let (tx, rx) = mpsc::sync_channel(512);
    if CHANNEL.set(tx).is_err() {
        return Guard(None);
    }
    let handle = std::thread::Builder::new()
        .name("diagnostics".into())
        .spawn(move || storage::run(&rx))
        .ok();
    // Panic payloads can contain source text or credentials.
    std::panic::set_hook(Box::new(|_| {
        event(Error, "app", "panic");
    }));
    event(Info, "app", "startup");
    Guard(handle)
}

#[cfg(test)]
mod tests {
    use super::{Debug, Info, Trace, configured};

    #[test]
    fn stalled_writer_cannot_block_exit() {
        if std::env::var_os("REVIEWABLE_STALL_TEST").is_some() {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            assert!(super::CHANNEL.set(tx).is_ok());
            let handle = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(2));
                drop(rx);
            });
            let now = std::time::Instant::now();
            super::event(Info, "app", "startup");
            assert!(super::Action::Clear.submit(None).is_none());
            drop(super::Guard(Some(handle)));
            assert!(now.elapsed() < std::time::Duration::from_secs(1));
            return;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "diagnostics::tests::stalled_writer_cannot_block_exit",
            ])
            .env("REVIEWABLE_STALL_TEST", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn developer_filter_accepts_only_a_single_level() {
        assert!(configured("") == Info);
        assert!(configured("other=trace") == Info);
        assert!(configured("reviewable=DEBUG") == Debug);
        assert!(configured("trace") == Trace);
    }

    // Run the real global hook and writer in a fresh process with isolated storage.
    #[test]
    #[cfg(target_os = "linux")]
    fn isolated_lifecycle() {
        if std::env::var_os("REVIEWABLE_LOG_TEST_CHILD").is_some() {
            let _guard = super::start();
            super::event(Debug, "worker", "filtered");
            super::toggle();
            super::event(Debug, "worker", "visible");
            super::event(Trace, "worker", "filtered");
            super::toggle();
            super::event(Debug, "worker", "filtered");
            let _ = std::panic::catch_unwind(|| panic!("PRIVATE /home/user ghp_PRIVATE"));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let run = |path: &std::path::Path| {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::tests::isolated_lifecycle"])
                .env("REVIEWABLE_LOG_TEST_CHILD", "1")
                .env("RUST_LOG", "info")
                .env("XDG_STATE_HOME", path)
                .output()
                .unwrap();
            assert!(output.status.success());
        };
        run(temp.path());
        let file = temp.path().join("reviewable/logs/reviewable-0.jsonl");
        let records = std::fs::read_to_string(&file).unwrap();
        assert!(!records.contains("PRIVATE"));
        let events: Vec<_> = records
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["event"].clone())
            .collect();
        assert_eq!(events, ["startup", "visible", "panic", "shutdown"]);
        run(&file);
    }
}
