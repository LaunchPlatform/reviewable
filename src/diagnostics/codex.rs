//! A single foreground reproduction, isolated from rolling application logs.
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, mpsc};
use std::thread;

const LIMIT: usize = 4 * 1024 * 1024;
static CHANNEL: OnceLock<mpsc::SyncSender<Option<String>>> = OnceLock::new();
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

fn enqueue(line: String) {
    if let Some(tx) = CHANNEL.get()
        && tx.try_send(Some(line)).is_err()
    {
        DROPPED.fetch_add(1, Relaxed);
    }
}

pub(crate) fn enabled() -> bool {
    CHANNEL.get().is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Models {
    pub signed_in: bool,
    pub saved: usize,
    pub active: usize,
}

impl Models {
    pub(crate) fn record(self) {
        let Self {
            signed_in,
            saved,
            active,
        } = self;
        enqueue(format!(
            "models signed_in={signed_in} saved={saved} active={active}"
        ));
    }
}

/// Open a new private file before launching the GUI. Never append to a previous run.
///
/// # Errors
/// Returns an error if the file, writer or process-wide trace cannot be initialized.
pub fn start(path: &Path) -> io::Result<Capture> {
    let mut options = File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    let header = format!("{} Codex diagnostics v1\n", super::build());
    file.write_all(header.as_bytes())?;
    let (tx, rx) = mpsc::sync_channel(512);
    let handle = thread::Builder::new()
        .name("codex-log".into())
        .spawn(move || {
            if write_events(&mut file, &rx, LIMIT - header.len()).is_err() {
                let _ = writeln!(
                    io::stderr(),
                    "Writing the Codex log failed. The file is incomplete."
                );
            }
        })?;
    if CHANNEL.set(tx).is_err() || !reviewable_ai::codex::set_trace_sink(enqueue) {
        return Err(io::Error::other("Codex diagnostics already initialized."));
    }
    Ok(Capture(handle))
}

fn write_events(
    out: &mut impl Write,
    rx: &mpsc::Receiver<Option<String>>,
    mut remaining: usize,
) -> io::Result<()> {
    // Reserve space for a final marker, including the largest u64 count.
    while let Ok(Some(line)) = rx.recv() {
        if line.len() + 1 + 64 > remaining {
            return writeln!(out, "truncated size_limit");
        }
        writeln!(out, "{line}")?;
        remaining -= line.len() + 1;
    }
    writeln!(out, "end dropped={}", DROPPED.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_keeps_complete_lines_and_marks_truncation() {
        let (tx, rx) = mpsc::channel();
        tx.send(Some("first".into())).unwrap();
        tx.send(Some("later".into())).unwrap();
        drop(tx);
        let mut bytes = Vec::new();
        write_events(&mut bytes, &rx, 70).unwrap();
        assert_eq!(bytes, b"first\ntruncated size_limit\n");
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

    #[cfg(unix)]
    #[test]
    fn file_contains_dispatch_decisions_without_wire_values() {
        use reviewable_ai::{Agent, codex::Codex, worker::Process};
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::AtomicBool;
        const CHILD: &str = "REVIEWABLE_CODEX_LOG_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::codex::tests::file_contains_dispatch_decisions_without_wire_values"])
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
        let process = Process::launch(Agent::Codex, &cli, &repo, &cancel).unwrap();
        assert!(Codex::probe(process, &cancel).is_err());
        Models {
            signed_in: false,
            saved: 2,
            active: 0,
        }
        .record();
        drop(guard);
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(log.contains("out request initialize"));
        assert!(log.contains("in notification unknown") && log.contains(" reject\n"));
        assert!(log.contains("models signed_in=false saved=2 active=0"));
        assert!(log.ends_with("end dropped=0\n"));
        assert!(!log.contains("PRIVATE"));
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}
