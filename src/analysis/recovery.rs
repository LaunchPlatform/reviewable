//! One explicit Cargo operation for the verified Cargo workspace owned by a live Rust server.
use super::{AnalyzerKind, Conn, Document, DriveError, file_uri, providers::Provider};
use crate::symbols::SymbolIndex;
use std::{
    collections::BTreeMap,
    path::Path,
    process::Command,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

#[derive(Default, Debug)]
pub(crate) struct Control {
    missing: AtomicBool,
    locked: AtomicBool,
    epoch: AtomicU64,
    sender: OnceLock<mpsc::SyncSender<Job>>,
}

impl Control {
    pub(crate) fn missing(&self) -> bool {
        self.missing.load(Ordering::Acquire)
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(crate) fn locked(&self) -> bool {
        self.locked.load(Ordering::Acquire)
    }

    pub(super) fn status(&self, workspace: &CargoWorkspace) {
        let missing = workspace.missing;
        if self.missing.swap(missing, Ordering::AcqRel) && !missing {
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(crate) fn missing_fixture(&self, lockfile: Option<&str>) {
        self.locked.store(lockfile.is_some(), Ordering::Release);
        self.missing.store(true, Ordering::Release);
    }

    pub(super) fn connect(&self, workspace: &CargoWorkspace) -> mpsc::Receiver<Job> {
        let (tx, rx) = mpsc::sync_channel(1);
        let _ = self.sender.set(tx);
        self.locked.store(
            workspace.config.contains_key("Cargo.toml")
                && workspace.config.contains_key("Cargo.lock"),
            Ordering::Release,
        );
        self.status(workspace);
        rx
    }

    pub(crate) fn submit(&self, job: Job) -> bool {
        self.missing() && self.sender.get().is_some_and(|tx| tx.try_send(job).is_ok())
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Mode {
    Fetch,
    Reload,
}

pub(crate) enum Update {
    Reloading,
    Refreshing,
    Done(Result<Arc<SymbolIndex>, &'static str>),
}

pub(crate) struct Job {
    pub(crate) index: Arc<SymbolIndex>,
    pub(crate) mode: Mode,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) updates: mpsc::Sender<Update>,
    pub(crate) wake: Box<dyn Fn() + Send>,
}

#[derive(Default)]
pub(super) struct CargoWorkspace {
    pub(super) config: Config,
    pub(super) head: Option<String>,
    pub(super) control: std::sync::Weak<Control>,
    pub(super) toolchain: Option<&'static str>,
    pub(super) missing: bool,
}

pub(super) type Config = BTreeMap<String, String>;

impl Job {
    fn send(&self, update: Update) {
        if self.updates.send(update).is_ok() {
            (self.wake)();
        }
    }

    pub(super) fn run(self, conn: &mut Conn, root: &Path) {
        let result = self.refresh(conn, root);
        self.send(Update::Done(result));
    }

    fn refresh(&self, conn: &mut Conn, root: &Path) -> Result<Arc<SymbolIndex>, &'static str> {
        let cancel = &self.cancel;
        let config = conn.rust.config.clone();
        let head = conn.rust.head.clone();
        let provider = Provider::rust(&self.index);
        let verify = || {
            if cancel.load(Ordering::Relaxed)
                || provider.checkout(root, cancel).as_ref() != Some(&config)
                || crate::git::commit_id(root, "HEAD") != head
            {
                return Err("Cargo workspace changed. Reopen the project or PR.");
            }
            Ok(())
        };
        verify()?;
        let client = self
            .index
            .rust_hover
            .as_ref()
            .ok_or("Rust analysis stopped.")?;
        if self.mode == Mode::Fetch && conn.rust.missing {
            if !config.contains_key("Cargo.lock") || !config.contains_key("Cargo.toml") {
                return Err(
                    "A Cargo workspace manifest and lockfile are required for cargo fetch --locked.",
                );
            }
            let mut cmd = Command::new("cargo");
            cmd.args(["fetch", "--locked"])
                .current_dir(root)
                .env_remove("RUSTUP_TOOLCHAIN")
                .env("RUSTUP_AUTO_INSTALL", "0")
                .env("GIT_TERMINAL_PROMPT", "0");
            if let Some(toolchain) = conn.rust.toolchain {
                cmd.env("RUSTUP_TOOLCHAIN", toolchain);
            }
            if !matches!(super::run_command_interactive(&mut cmd, cancel, || conn.serve_hover(root)), Ok(super::CommandRun::Completed(output)) if output.status.success())
            {
                return Err(
                    "Cargo fetch failed. Run cargo fetch --locked in a matching trusted checkout for details.",
                );
            }
            verify()?;
        }
        self.send(Update::Reloading);
        reload(conn, cancel)
            .map_err(|_| "Cargo workspace reload failed. Retry or reopen the project or PR.")?;
        verify()?;
        if conn.rust.missing {
            return Err(
                "Rust dependencies are still unavailable. Check the Cargo cache and retry.",
            );
        }
        client.recovery.status(&conn.rust);
        self.send(Update::Refreshing);
        let docs = provider
            .files
            .iter()
            .map(|(file, text)| {
                let uri = file_uri(&root.join(file)).map_err(|_| "Invalid Rust document path.")?;
                Ok((file.as_str(), Document::new(text, uri)))
            })
            .collect::<Result<_, &'static str>>()?;
        let mut links = super::query_definitions(
            conn,
            root,
            &docs,
            &provider.queries,
            cancel,
            &mut |_| {},
            (8, None),
        )
        .map_err(|_| "Could not refresh Rust navigation. Previous results retained.")?;
        verify()?;
        links.retain(|link| AnalyzerKind::Rust.source(&link.target_file));
        let mut updated = self.index.as_ref().clone();
        updated.replace_semantic_cancellable(AnalyzerKind::Rust, links, cancel);
        Ok(Arc::new(updated))
    }
}

fn reload(conn: &mut Conn, cancel: &AtomicBool) -> Result<(), DriveError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DriveError::Cancelled);
    }
    conn.quiescent = false;
    let id = conn
        .request("rust-analyzer/reloadWorkspace", &serde_json::Value::Null)
        .map_err(DriveError::Failed)?;
    let response = conn.wait_id(id, cancel, Duration::from_secs(30))?;
    if response.get("error").is_some() {
        return Err(DriveError::Failed("Cargo workspace reload rejected".into()));
    }
    super::wait_quiescent(conn, cancel)?;
    if !conn.quiescent {
        return Err(DriveError::Failed(
            "Cargo workspace reload timed out".into(),
        ));
    }
    Ok(())
}

pub(super) fn missing_dependencies(message: &str) -> bool {
    message.contains("cargo metadata")
        && message.contains("--offline")
        && [
            "no matching package named",
            "failed to download",
            "attempting to make an HTTP request",
            "can't checkout from",
            "failed to select a version for the requirement",
        ]
        .iter()
        .any(|cause| message.contains(cause))
}

#[test]
fn offline_metadata_failure_distinguishes_missing_packages_from_other_errors() {
    let prefix = "Failed to read Cargo metadata with dependencies for `/tmp/checkhover/Cargo.toml`: `cargo metadata` exited with an error: ";
    for error in [
        "error: no matching package named `egui` found\nlocation searched: crates.io index\nnote: offline mode (via `--offline`) can sometimes cause surprising resolution failures",
        "error: failed to download `egui v0.37.0`\nCaused by:\n  attempting to make an HTTP request, but --offline was specified",
        "error: failed to get `foo`\ncan't checkout from 'https://example.invalid' in offline mode (--offline)",
    ] {
        assert!(missing_dependencies(&format!("{prefix}{error}")), "{error}");
    }
    for error in [
        "error: failed to parse manifest",
        "error: lock file needs to be updated but --locked was passed",
        "error: no matching package named `foo` found",
        "error: invalid version\nnote: offline mode (via `--offline`)",
    ] {
        assert!(!missing_dependencies(&format!("{prefix}{error}")));
    }
    assert!(!missing_dependencies("i: {unknown}"));
}
