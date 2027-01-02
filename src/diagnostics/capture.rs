//! One TRACE-level JSON Lines file, independent of rolling log levels and retention.
use super::Record;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, mpsc};
use std::thread;

const LIMIT: usize = 4 * 1024 * 1024;
static CHANNEL: OnceLock<mpsc::SyncSender<Option<Record>>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Keep this alive through the event loop to drain pending lines on exit.
#[derive(Debug)]
pub struct Capture(thread::JoinHandle<()>);

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(tx) = CHANNEL.get() {
            super::drain(&self.0, || tx.try_send(None).is_ok());
        }
    }
}

pub(super) fn enqueue(mut record: Record) {
    if let Some(fields) = &mut record.github {
        fields.omit_identifiers();
    }
    if let Some(tx) = CHANNEL.get()
        && tx.try_send(Some(record)).is_err()
    {
        DROPPED.fetch_add(1, Relaxed);
    }
}

pub(crate) fn enabled() -> bool {
    CHANNEL.get().is_some()
}

#[derive(Clone, serde::Serialize)]
#[serde(untagged)]
pub(super) enum Detail {
    Protocol(String),
    Models(Models),
}

fn protocol(line: String) {
    super::record(
        super::Trace,
        "codex",
        "protocol",
        None,
        Some(Detail::Protocol(line)),
    );
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Models {
    pub signed_in: bool,
    pub saved: usize,
    pub active: usize,
    pub login_saved: bool,
}

impl Models {
    pub(crate) fn record(self) {
        super::record(
            super::Debug,
            "codex",
            "models",
            None,
            Some(Detail::Models(self)),
        );
    }
}

fn create_file(path: &Path, rolling_dir: Option<&Path>) -> io::Result<File> {
    // The normal writer can create and rotate its files after this one opens.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if let Some(dir) = rolling_dir
        && let Ok(rolling) = dir.canonicalize()
        && parent.canonicalize()? == rolling
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a location outside Reviewable’s logs folder.",
        ));
    }
    let mut options = File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Open a new private file before launching the GUI. Never append to a previous run.
///
/// # Errors
/// Returns an error if the file, writer or process-wide trace cannot be initialized.
pub fn start(path: &Path) -> io::Result<Capture> {
    let mut file = create_file(path, super::storage::directory().as_deref())?;
    let header = format!(
        "{}\n",
        serde_json::json!({"event":"capture_start", "build":super::build(), "format":1, "level":"TRACE"})
    );
    file.write_all(header.as_bytes())?;
    let (tx, rx) = mpsc::sync_channel(512);
    let handle = thread::Builder::new()
        .name("session-log".into())
        .spawn(move || {
            if write_events(&mut file, &rx, LIMIT - header.len()).is_err() {
                let _ = writeln!(
                    io::stderr(),
                    "Writing the diagnostic log failed. The file is incomplete."
                );
            }
        })?;
    if CHANNEL.set(tx).is_err() || !reviewable_ai::codex::set_trace_sink(protocol) {
        return Err(io::Error::other("Session log already initialized."));
    }
    Ok(Capture(handle))
}

fn write_events(
    out: &mut impl Write,
    rx: &mpsc::Receiver<Option<Record>>,
    mut remaining: usize,
) -> io::Result<()> {
    // Reserve space for a final marker, including the largest u64 count.
    while let Ok(Some(record)) = rx.recv() {
        let line = serde_json::to_string(&record)?;
        if line.len() + 1 + 64 > remaining {
            return writeln!(out, r#"{{"event":"truncated","reason":"size_limit"}}"#);
        }
        writeln!(out, "{line}")?;
        remaining -= line.len() + 1;
    }
    writeln!(
        out,
        r#"{{"event":"capture_end","dropped":{}}}"#,
        DROPPED.load(Relaxed)
    )
}

/// Where CLI approvals live when `HOME` and `XDG_DATA_HOME` both name `data`.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) fn approvals_in(data: &Path) -> std::path::PathBuf {
    data.join(if cfg!(target_os = "macos") {
        "Library/Application Support/io.amendable.Amendable.reviewable/cli-approvals"
    } else {
        "reviewable/cli-approvals"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_keeps_complete_lines_and_marks_truncation() {
        let (tx, rx) = mpsc::channel();
        let record = Record {
            unix_ms: 0,
            pid: 1,
            operation: 2,
            elapsed_ms: 3,
            level: super::super::Trace,
            component: "worker",
            event: "delivered",
            build: None,
            github: None,
            detail: None,
        };
        let line = serde_json::to_string(&record).unwrap();
        tx.send(Some(record.clone())).unwrap();
        tx.send(Some(record)).unwrap();
        drop(tx);
        let mut bytes = Vec::new();
        write_events(&mut bytes, &rx, line.len() + 65).unwrap();
        assert_eq!(
            String::from_utf8(bytes)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [
                line.as_str(),
                r#"{"event":"truncated","reason":"size_limit"}"#
            ]
        );
    }

    #[test]
    fn capture_still_works_when_rolling_storage_is_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let blocked = root.path().join("state");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let file = root.path().join("session.jsonl");
        create_file(&file, Some(&blocked.join("logs"))).unwrap();
        assert!(file.is_file());
    }

    #[test]
    fn capture_cannot_mix_with_rotating_application_logs() {
        let root = tempfile::tempdir().unwrap();
        let logs = root.path().join("logs");
        std::fs::create_dir(&logs).unwrap();
        let path = logs.join("../logs/reviewable-0.jsonl");
        assert_eq!(
            create_file(&path, Some(&logs)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!path.exists());
    }

    #[test]
    fn existing_destination_is_never_modified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing");
        std::fs::write(&path, "original").unwrap();
        assert_eq!(
            start(&path).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn trace_includes_app_and_worker_events_independently_of_rolling_level() {
        use crate::diagnostics as diag;
        const CHILD: &str = "REVIEWABLE_TEST_SESSION_CAPTURE";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::capture::tests::trace_includes_app_and_worker_events_independently_of_rolling_level"])
                .env(CHILD, "1")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session.jsonl");
        assert!(diag::BASE.set(diag::Warn).is_ok());
        let (tx, rx) = mpsc::sync_channel(32);
        assert!(diag::CHANNEL.set(tx).is_ok());
        let capture = start(&file).unwrap();
        diag::event(diag::Info, "app", "startup");
        {
            let _job = diag::scope("repository", "start");
            diag::event(diag::Trace, "worker", "delivered");
            let request =
                diag::github::Request::new("pulls.list", Some(88888), Some(&"a".repeat(40)));
            request.received_data();
        }
        diag::event(diag::Error, "settings", "save_failed");
        drop(capture);
        let log = std::fs::read_to_string(file).unwrap();
        let rows = log
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(rows[1]["event"], "startup");
        assert_eq!(rows[2]["component"], "repository");
        assert_eq!(rows[3]["event"], "delivered");
        assert_eq!(rows[3]["operation"], rows[2]["operation"]);
        assert!(rows.iter().any(|r| r["event"] == "send"
            && r["github"]["endpoint"] == "pulls.list"
            && r["github"]["pr"].is_null()
            && r["github"]["revision"].is_null()));
        assert!(rows.iter().any(|r| r["event"] == "save_failed"));
        let rolling = rx.try_iter().collect::<Vec<_>>();
        assert!(matches!(&rolling[..], [diag::Command::Write(r)] if r.event == "save_failed"));
    }

    #[cfg(unix)]
    #[test]
    fn file_contains_dispatch_decisions_without_wire_values() {
        use reviewable_ai::{CliProvider, codex::Codex, worker::Process};
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::AtomicBool;
        const CHILD: &str = "REVIEWABLE_CODEX_LOG_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let data = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::capture::tests::file_contains_dispatch_decisions_without_wire_values"])
                .env("XDG_DATA_HOME", data.path())
                .env("HOME", data.path())
                .env(CHILD, "1")
                .env_remove("REVIEWABLE_CODEX_TRACE")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let path = dir.path().join("capture.txt");
        let repo = dir.path().join("PRIVATE-repo");
        std::fs::create_dir(&repo).unwrap();
        let cli = dir.path().join("PRIVATE-cli");
        std::fs::write(&cli, r#"#!/bin/sh
read -r request
echo '{"method":"PRIVATE-method","params":{"threadId":"PRIVATE-id","delta":"PRIVATE-text","url":"https://PRIVATE"}}'
"#).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!enabled());
        let guard = start(&path).unwrap();
        let cancel = AtomicBool::new(false);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use reviewable_ai::installation::SavedLogin;
            let root = repo.as_path().into();
            assert!(SavedLogin::find(&root).is_none());
            let approvals = approvals_in(Path::new(&std::env::var_os("XDG_DATA_HOME").unwrap()));
            std::fs::create_dir_all(&approvals).unwrap();
            let mut file = tempfile::NamedTempFile::new_in(&approvals).unwrap();
            file.write_all(br#"{"provider":"codex","entry":"/missing/PRIVATE-cli","target":"/missing/PRIVATE-cli","identity":[0,0,0,0],"login":"PRIVATE-reference"}"#).unwrap();
            file.persist_noclobber(approvals.join("codex.json"))
                .unwrap();
            let login = SavedLogin::find(&root).unwrap();
            assert!(login.resume(&root, &cancel).is_err());
        }
        let process = Process::launch(CliProvider::Codex, &cli, &repo, &cancel).unwrap();
        assert!(Codex::probe(process, &cancel).is_err());
        Models {
            signed_in: false,
            saved: 2,
            active: 0,
            login_saved: false,
        }
        .record();
        drop(guard);
        let log = std::fs::read_to_string(&path).unwrap();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            assert!(log.contains("login approval_unavailable"));
            assert!(log.contains("login reference_found"));
            assert!(log.contains("login executable_unavailable"));
            assert!(log.contains("startup inspect duration_ms="));
        }
        for stage in ["prepare", "verify", "spawn"] {
            assert!(log.contains(&format!("startup {stage} duration_ms=")));
        }
        assert!(log.contains("out request initialize"));
        assert!(log.contains("in notification unknown") && log.contains(" reject"));
        assert!(log.contains(r#""signed_in":false,"saved":2,"active":0,"login_saved":false"#));
        assert!(log.ends_with("{\"event\":\"capture_end\",\"dropped\":0}\n"));
        assert!(!log.contains("PRIVATE"));
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}
