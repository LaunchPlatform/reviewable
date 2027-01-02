//! One explicit Cargo operation for the verified Cargo workspace owned by a live Rust server.
mod fetch;
use super::{
    AnalyzerKind, Conn, Document, DriveError, file_uri, hover::Client, providers::Provider,
};
use crate::symbols::SymbolIndex;
use std::{
    collections::BTreeMap,
    path::Path,
    process::Command,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

#[derive(Default, Debug)]
pub(super) struct Control {
    missing: AtomicBool,
    retry_navigation: AtomicBool,
    locked: AtomicBool,
    epoch: AtomicU64,
    sender: OnceLock<mpsc::SyncSender<Job>>,
}

impl Control {
    pub(super) fn missing(&self) -> bool {
        self.missing.load(Ordering::Acquire)
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub(super) fn offer(&self) -> Option<Offer> {
        if !self.missing() {
            return self
                .retry_navigation
                .load(Ordering::Acquire)
                .then_some(Offer::RetryNavigation);
        }
        Some(if self.locked.load(Ordering::Acquire) {
            Offer::Download
        } else {
            Offer::ReloadOnly
        })
    }

    pub(super) fn status(&self, workspace: &CargoWorkspace) {
        if workspace.unhealthy && !workspace.missing {
            return;
        }
        let missing = workspace.missing;
        if self.missing.swap(missing, Ordering::AcqRel) && !missing {
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(super) fn set_offer(&self, offer: Offer) {
        self.locked
            .store(offer == Offer::Download, Ordering::Release);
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

    pub(super) fn submit(&self, job: Job) -> bool {
        self.offer().is_some() && self.sender.get().is_some_and(|tx| tx.try_send(job).is_ok())
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Mode {
    Fetch,
    Reload,
}

pub(crate) const FETCH_COMMAND: &str = "cargo fetch --locked";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Offer {
    Download,
    ReloadOnly,
    RetryNavigation,
}

/// Bind consent to the service selected for the original source position.
/// A queued action cannot be retargeted to a replacement service or revision.
#[derive(Clone)]
pub(crate) struct Request {
    client: Weak<Client>,
    generation: u64,
    pub(crate) mode: Mode,
}

impl Request {
    pub(crate) fn new(client: &Weak<Client>, generation: u64, mode: Mode) -> Option<Self> {
        let service = client.upgrade()?;
        let offer = service.dependency_offer()?;
        if generation != service.generation() || (mode == Mode::Fetch && offer != Offer::Download) {
            return None;
        }
        Some(Self {
            client: Weak::clone(client),
            generation,
            mode,
        })
    }

    pub(crate) fn start(
        &self,
        index: &Arc<SymbolIndex>,
        cancel: Arc<AtomicBool>,
        updates: mpsc::Sender<Update>,
        wake: impl Fn() + Send + 'static,
    ) -> bool {
        let Some(client) = index.rust_hover.as_ref() else {
            return false;
        };
        self.client.ptr_eq(&Arc::downgrade(client))
            && self.generation == client.generation()
            && client.recovery.submit(Job {
                index: Arc::clone(index),
                mode: self.mode,
                cancel,
                updates,
                wake: Box::new(wake),
            })
    }
}

pub(crate) enum Update {
    Reloading,
    Refreshing,
    Done(Result<Arc<SymbolIndex>, &'static str>),
}

pub(super) struct Job {
    pub(super) index: Arc<SymbolIndex>,
    pub(crate) mode: Mode,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) updates: mpsc::Sender<Update>,
    pub(super) wake: Box<dyn Fn() + Send>,
}

#[derive(Default)]
pub(super) struct CargoWorkspace {
    pub(super) config: Config,
    pub(super) head: Option<String>,
    pub(super) control: std::sync::Weak<Control>,
    pub(super) toolchain: Option<&'static str>,
    pub(super) missing: bool,
    pub(super) unhealthy: bool,
    pub(super) recovering: bool,
}

pub(super) type Config = BTreeMap<String, String>;

impl Job {
    fn send(&self, update: Update) {
        if self.updates.send(update).is_ok() {
            (self.wake)();
        }
    }

    pub(super) fn run(self, conn: &mut Conn, root: &Path) {
        conn.rust.recovering = true;
        let result = self.refresh(conn, root, Command::new("cargo"));
        conn.rust.recovering = false;
        // Interrupted definition requests no longer own slots on this connection.
        conn.deferred.clear();
        // A late healthy status can restore type hover after cancellation, but
        // navigation still needs a complete sweep before we retire its retry.
        if let Some(control) = conn.rust.control.upgrade() {
            control
                .retry_navigation
                .store(result.is_err(), Ordering::Release);
        }
        self.send(Update::Done(result));
    }

    fn refresh(
        &self,
        conn: &mut Conn,
        root: &Path,
        mut cmd: Command,
    ) -> Result<Arc<SymbolIndex>, &'static str> {
        let cancel = &self.cancel;
        let config = conn.rust.config.clone();
        let head = conn.rust.head.clone();
        let provider = Provider::rust(&self.index);
        let verify = || {
            if cancel.load(Ordering::Relaxed)
                || !provider.matches_checkout(root, cancel, &config, head.as_deref())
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
            cmd.args(["fetch", "--locked"])
                .current_dir(root)
                .env_remove("RUSTUP_TOOLCHAIN")
                .env("RUSTUP_AUTO_INSTALL", "0")
                .env("GIT_TERMINAL_PROMPT", "0");
            if let Some(toolchain) = conn.rust.toolchain {
                cmd.env("RUSTUP_TOOLCHAIN", toolchain);
            }
            if !matches!(
                fetch::run(&mut cmd, cancel, || conn.serve_hover(root)),
                Ok(true)
            ) {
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
        if conn.rust.unhealthy {
            return Err("Cargo workspace failed to load. Previous navigation retained.");
        }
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
            (
                super::definition_window(crate::parallel::workers("REVIEWABLE_RA_THREADS")),
                None,
            ),
        )
        .map_err(|_| "Could not refresh Rust navigation. Previous results retained.")?;
        verify()?;
        if conn.rust.unhealthy || conn.rust.missing || !conn.quiescent {
            return Err("Cargo workspace changed during analysis. Previous navigation retained.");
        }
        links.retain(|link| AnalyzerKind::Rust.source(&link.target_file));
        let mut updated = self.index.as_ref().clone();
        updated.replace_semantic_cancellable(AnalyzerKind::Rust, links, cancel);
        if cancel.load(Ordering::Relaxed) {
            return Err("Rust navigation refresh cancelled.");
        }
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

#[cfg(unix)]
#[test]
fn approved_fetch_runs_once_in_the_verified_checkout_and_retry_stays_offline() {
    use serde_json::json;
    let root = crate::test_support::TempDir::with_files(
        "locked",
        &[("Cargo.toml", ""), ("Cargo.lock", "")],
    );
    let (tx, rx) = mpsc::channel();
    let mut conn = super::tests::test_connection(rx);
    let mut index = SymbolIndex::default();
    let (client, _reply) = super::hover::fixture();
    index.set_hover(AnalyzerKind::Rust, Some(client));
    conn.rust.config = Provider::rust(&index)
        .checkout(&root, &AtomicBool::default())
        .unwrap();
    let index = Arc::new(index);
    for mode in [Mode::Fetch, Mode::Reload] {
        conn.rust.missing = true;
        let (updates, _rx) = mpsc::channel();
        let job = Job {
            index: Arc::clone(&index),
            mode,
            cancel: Arc::default(),
            updates,
            wake: Box::new(|| {}),
        };
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"echo "$@" >> invocations"#, "cargo"]);
        tx.send(json!({"id":conn.next,"result":null})).unwrap();
        tx.send(
            json!({"method":"experimental/serverStatus","params":{"quiescent":true,"health":"ok"}}),
        )
        .unwrap();
        job.refresh(&mut conn, &root, cmd).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("invocations")).unwrap(),
            "fetch --locked\n"
        );
    }
}
