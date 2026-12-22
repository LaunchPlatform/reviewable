//! Background symbol index, language providers, CLI installer, and repository jobs.

use super::session::LoadRepoOutcome;
use super::session::ViewLoadOutcome;
use crate::diagnostics::{Level, event, scope};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

/// Branch for the wheel when the job is a branch compare.
/// A different job clears the branch. The wheel then shows the session branch.
fn branch_preview_target(
    job: &super::session::ViewJob,
    current_branch: Option<&str>,
) -> Option<String> {
    let super::session::ViewJob::Compare(req) = job else {
        return None;
    };
    if req.compare_kind != crate::git::CompareKind::Branches {
        return None;
    }
    if current_branch == Some(req.review_branch.as_str()) {
        return None;
    }
    Some(req.review_branch.clone())
}

pub(super) fn wake_ui(notify: &OnceLock<egui::Context>) {
    if let Some(ctx) = notify.get() {
        ctx.request_repaint();
    }
}

fn report_git(
    tx: &mpsc::Sender<crate::ui::GitUpdate>,
    notify: &OnceLock<egui::Context>,
    detail: &str,
) {
    let _ = tx.send(crate::ui::GitUpdate::Progress {
        detail: detail.to_owned(),
    });
    wake_ui(notify);
}

fn run_git_read(
    update_claimed: &AtomicBool,
    root: &std::path::Path,
    kind: crate::ui::GitReadKind,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<crate::ui::GitUpdate>,
    notify: &OnceLock<egui::Context>,
) -> crate::ui::GitFinish {
    if cancel.load(Ordering::Relaxed) {
        return crate::ui::GitFinish::Cancelled;
    }
    match kind {
        crate::ui::GitReadKind::Fetch => fetch_then_read(root, cancel, tx, notify),
        crate::ui::GitReadKind::Pull => pull_then_reload(update_claimed, root, cancel, tx, notify),
    }
}

fn fetch_then_read(
    root: &std::path::Path,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<crate::ui::GitUpdate>,
    notify: &OnceLock<egui::Context>,
) -> crate::ui::GitFinish {
    report_git(tx, notify, "Downloading remote branch tips…");
    let report = match crate::git::fetch_remotes(root, cancel) {
        Ok(Some(report)) => report,
        Ok(None) => return crate::ui::GitFinish::Cancelled,
        Err(err) => {
            return crate::ui::GitFinish::Failed {
                message: err.to_string(),
            };
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return crate::ui::GitFinish::Cancelled;
    }
    crate::ui::GitFinish::Ready {
        root: root.to_path_buf(),
        message: report.summary(),
        reload: false,
    }
}

fn pull_then_reload(
    update_claimed: &AtomicBool,
    root: &std::path::Path,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<crate::ui::GitUpdate>,
    notify: &OnceLock<egui::Context>,
) -> crate::ui::GitFinish {
    report_git(tx, notify, "Downloading the upstream branch…");
    match crate::git::pull_upstream(
        root,
        || {
            if update_claimed.swap(true, Ordering::Relaxed) {
                return false;
            }
            report_git(tx, notify, "Updating the working tree…");
            true
        },
        cancel,
    ) {
        Ok(Some(report)) => crate::ui::GitFinish::Ready {
            root: root.to_path_buf(),
            message: report.summary,
            reload: report.reload,
        },
        Ok(None) => crate::ui::GitFinish::Cancelled,
        // A failed command or HEAD read can follow a partial worktree change.
        Err(err) if update_claimed.load(Ordering::Relaxed) => crate::ui::GitFinish::Ready {
            root: root.to_path_buf(),
            message: format!("Pull failed: {err}"),
            reload: true,
        },
        Err(err) => crate::ui::GitFinish::Failed {
            message: err.to_string(),
        },
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ViewLoadMode {
    Direct,
    TabRestore,
}

#[derive(Clone, Copy)]
pub(super) enum CliOp {
    Inspect,
    Install,
    Uninstall,
}

impl CliOp {
    fn title(self) -> &'static str {
        match self {
            Self::Inspect => "Checking 'revw'",
            Self::Install => "Installing 'revw'",
            Self::Uninstall => "Removing 'revw'",
        }
    }

    fn initial_detail(self) -> &'static str {
        match self {
            Self::Inspect => "Checking status…",
            Self::Install => "Writing launcher…",
            Self::Uninstall => "Removing launcher…",
        }
    }
}

fn apply_known_path_dir(status: &mut crate::cli::CliStatus, known_dir: Option<&std::path::Path>) {
    let Some(known) = known_dir else {
        return;
    };
    let matches_known = |install_path: &std::path::Path| install_path.parent() == Some(known);
    match status {
        crate::cli::CliStatus::NotInstalled {
            install_path,
            path_membership,
        }
        | crate::cli::CliStatus::Installed {
            install_path,
            path_membership,
            ..
        }
        | crate::cli::CliStatus::Outdated {
            install_path,
            path_membership,
            ..
        } if matches_known(install_path) => {
            *path_membership = crate::cli::PathMembership::OnPath;
        }
        _ => {}
    }
}

fn inspect_cli_status(
    known_on_path_dir: Option<&std::path::Path>,
    cancel: &AtomicBool,
) -> Option<Result<crate::cli::CliStatus, String>> {
    match crate::cli::inspect_cancellable(cancel) {
        crate::cli::CliOutcome::Ready(res) if !cancel.load(Ordering::Relaxed) => Some(
            res.map(|mut status| {
                apply_known_path_dir(&mut status, known_on_path_dir);
                status
            })
            .map_err(|err| err.to_string()),
        ),
        _ => None,
    }
}

fn run_cli_op_with_progress<F>(
    op: CliOp,
    known_on_path_dir: Option<std::path::PathBuf>,
    cancel: &AtomicBool,
    mut report: F,
) -> Option<crate::ui::CliJobDone>
where
    F: FnMut(&'static str, Option<f32>),
{
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    match op {
        CliOp::Inspect => {
            report("Checking status…", None);
            let status = inspect_cli_status(known_on_path_dir.as_deref(), cancel)?;
            Some(crate::ui::CliJobDone {
                status,
                feedback: None,
                path_dir_update: crate::ui::CliPathDirUpdate::Keep,
            })
        }
        CliOp::Install => {
            report("Writing launcher…", Some(0.25));
            let mut path_dir_update = crate::ui::CliPathDirUpdate::Keep;
            let mut effective_dir = known_on_path_dir;
            let feedback = match crate::cli::install_cancellable(cancel) {
                crate::cli::CliOutcome::Ready(Ok(outcome)) => {
                    let mut msg = format!(
                        "Installed '{}' at {}.",
                        crate::cli::COMMAND_NAME,
                        outcome.install_path.display()
                    );
                    if outcome.updated_user_path == crate::cli::PathUpdate::AddedToUserPath {
                        if let Some(dir) = outcome.install_path.parent() {
                            let dir_buf = dir.to_path_buf();
                            effective_dir = Some(dir_buf.clone());
                            path_dir_update = crate::ui::CliPathDirUpdate::Added(dir_buf);
                        }
                        msg.push_str(" Open a new terminal to use it.");
                    }
                    crate::ui::cli_install::CliFeedback::Success(msg)
                }
                crate::cli::CliOutcome::Ready(Err(err)) => {
                    crate::ui::cli_install::CliFeedback::Error(err.to_string())
                }
                crate::cli::CliOutcome::Cancelled => return None,
            };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            report("Refreshing status…", Some(0.75));
            let status = inspect_cli_status(effective_dir.as_deref(), cancel)?;
            Some(crate::ui::CliJobDone {
                status,
                feedback: Some(feedback),
                path_dir_update,
            })
        }
        CliOp::Uninstall => {
            report("Removing launcher…", Some(0.25));
            let mut path_dir_update = crate::ui::CliPathDirUpdate::Keep;
            let mut effective_dir = known_on_path_dir;
            let feedback = match crate::cli::uninstall_cancellable(cancel) {
                crate::cli::CliOutcome::Ready(Ok(removed)) => {
                    path_dir_update = crate::ui::CliPathDirUpdate::Cleared;
                    effective_dir = None;
                    crate::ui::cli_install::CliFeedback::Success(format!(
                        "Removed '{}' from {}.",
                        crate::cli::COMMAND_NAME,
                        removed.display()
                    ))
                }
                crate::cli::CliOutcome::Ready(Err(err)) => {
                    crate::ui::cli_install::CliFeedback::Error(err.to_string())
                }
                crate::cli::CliOutcome::Cancelled => return None,
            };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            report("Refreshing status…", Some(0.75));
            let status = inspect_cli_status(effective_dir.as_deref(), cancel)?;
            Some(crate::ui::CliJobDone {
                status,
                feedback: Some(feedback),
                path_dir_update,
            })
        }
    }
}

fn open_progress_title(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|name| !name.is_empty())
        .map_or_else(|| path.display().to_string(), str::to_owned);
    format!("Opening {name}")
}

fn format_index_progress(progress: crate::symbols::IndexProgress) -> (String, Option<f32>) {
    match progress.stage {
        crate::symbols::IndexStage::Collecting => ("Scanning files…".to_owned(), None),
        crate::symbols::IndexStage::Indexing => {
            let total = progress.total.unwrap_or(0);
            if total > 0 {
                let ratio = (crate::count_f32(progress.indexed) / crate::count_f32(total) * 0.90)
                    .clamp(0.0, 0.90);
                (format!("{} / {total} files", progress.indexed), Some(ratio))
            } else {
                ("Indexing files…".to_owned(), None)
            }
        }
        crate::symbols::IndexStage::BuildingTree => {
            ("Building symbol tree…".to_owned(), Some(0.95))
        }
        crate::symbols::IndexStage::ResolvingModules => {
            ("Resolving modules…".to_owned(), Some(0.98))
        }
    }
}

pub(in crate::ui) fn format_analysis_progress(
    progress: crate::analysis::AnalysisProgress,
) -> (String, Option<f32>) {
    let swift = progress.analyzer == crate::analysis::AnalyzerKind::Swift;
    match progress.stage {
        crate::analysis::AnalysisStage::Locating => {
            if swift {
                ("Finding sourcekit-lsp…".to_owned(), None)
            } else {
                ("Finding rust-analyzer…".to_owned(), None)
            }
        }
        crate::analysis::AnalysisStage::Starting => {
            if swift {
                ("Starting sourcekit-lsp…".to_owned(), None)
            } else {
                ("Starting rust-analyzer…".to_owned(), None)
            }
        }
        crate::analysis::AnalysisStage::LoadingWorkspace => {
            if swift {
                ("Indexing Swift…".to_owned(), None)
            } else {
                ("Loading workspace…".to_owned(), None)
            }
        }
        crate::analysis::AnalysisStage::Querying => {
            let total = progress.total.unwrap_or(0);
            if total > 0 {
                let ratio = (crate::count_f32(progress.completed) / crate::count_f32(total))
                    .clamp(0.0, 1.0);
                (
                    format!("Resolving references ({} / {total})…", progress.completed),
                    Some(ratio),
                )
            } else {
                ("Resolving references…".to_owned(), None)
            }
        }
    }
}

fn run_trust_persist_worker(
    req_rx: &mpsc::Receiver<crate::ui::TrustPersistRequest>,
    done_tx: &mpsc::Sender<crate::ui::TrustPersistDone>,
) {
    let mut pending: Option<crate::ui::TrustPersistRequest> = None;
    loop {
        let mut current = match pending.take() {
            Some(req) => req,
            None => match req_rx.recv() {
                Ok(req) => req,
                Err(_) => return,
            },
        };
        // Coalesce consecutive queued requests for the same (dir, root) so rapid toggles
        // skip superseded disk writes while preserving strict FIFO order across different roots.
        while let Ok(next) = req_rx.try_recv() {
            if next.dir == current.dir && next.root == current.root {
                current = next;
            } else {
                pending = Some(next);
                break;
            }
        }
        let result = match &current.dir {
            Some(dir) => crate::analysis::store_trust_at(dir, &current.root, current.choice),
            None => crate::analysis::store_trust(&current.root, current.choice),
        };
        let _ = done_tx.send(crate::ui::TrustPersistDone {
            generation: current.generation,
            result,
        });
        wake_ui(&current.notify);
    }
}

/// Each provider publishes its own complete set as soon as it finishes.
/// Results share the session cancellation token but never share link storage.
pub(in crate::ui) fn run_selected_analysis(
    index: Arc<crate::symbols::SymbolIndex>,
    choice: crate::analysis::TrustChoice,
    workspace: crate::analysis::providers::Workspace<'_>,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<crate::ui::AnalysisUpdate>,
    notify: &OnceLock<egui::Context>,
) -> String {
    use crate::analysis::AnalysisOutcome;
    use crate::ui::AnalysisUpdate;

    if cancel.load(Ordering::Relaxed) {
        return String::new();
    }
    let Some(kind) = choice.provider() else {
        return String::new();
    };
    let (root, oid) = workspace.checkout();
    let provider = crate::analysis::providers::Provider::new(kind, &index);
    let report = |progress| {
        let _ = tx.send(AnalysisUpdate::Progress(progress));
        wake_ui(notify);
    };
    let ready = |client| {
        let _ = tx.send(AnalysisUpdate::Interactive(client));
        wake_ui(notify);
    };
    let log = |line: &str| {
        let _ = tx.send(AnalysisUpdate::Log(line.to_owned()));
        wake_ui(notify);
    };
    let started = std::time::Instant::now();
    let (outcome, hover) = if choice.isolated() {
        provider.run_isolated(&index.cargo_files, cancel, &log, report, ready)
    } else {
        let result = provider.run_interactive(workspace, cancel, report, ready);
        if kind == crate::analysis::AnalyzerKind::Rust
            && let AnalysisOutcome::Ready(links) = &result.0
        {
            log(&format!(
                "Host Rust workspace: {} queries, {} resolved links, {:.1}s total.",
                index.semantic_queries().len(),
                links.len(),
                started.elapsed().as_secs_f32()
            ));
        }
        result
    };
    if cancel.load(Ordering::Relaxed) {
        return String::new();
    }
    let (links, note) = match outcome {
        AnalysisOutcome::Ready(found) => (found, String::new()),
        AnalysisOutcome::Cancelled => return String::new(),
        AnalysisOutcome::Failed(message) => (Vec::new(), message),
    };
    if !links.is_empty() || hover.is_some() || index.has_semantic(kind) {
        let mut index = index;
        if kind == crate::analysis::AnalyzerKind::Rust {
            Arc::make_mut(&mut index).rust_hover = hover;
        }
        Arc::make_mut(&mut index).replace_semantic_cancellable(kind, links, cancel);
        if !cancel.load(Ordering::Relaxed) {
            let _ = tx.send(AnalysisUpdate::Provider {
                root: root.to_path_buf(),
                oid: oid.map(str::to_owned),
                index,
            });
            wake_ui(notify);
        }
    }
    note
}

impl crate::ui::ReviewApp {
    pub(super) fn schedule_initial_progress_reveal(&self) {
        let delay = self.progress_show_delay();
        if let Some(ctx) = self.repaint_ctx.get() {
            if delay.is_zero() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    fn schedule_progress_reveal(&self, ctx: &egui::Context, started_at: std::time::Instant) {
        let remaining = self
            .progress_show_delay()
            .saturating_sub(started_at.elapsed());
        if !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
        }
    }

    pub(super) fn cancel_open_repo(&mut self) {
        if self.open_wait.as_ref().is_some_and(|w| w.reconciling) {
            return;
        }
        if let Some(wait) = self.open_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.open_generation = self.open_generation.saturating_add(1);
    }

    pub(super) fn start_open_repo(&mut self, path: std::path::PathBuf, kind: crate::ui::OpenKind) {
        if self.open_wait.as_ref().is_some_and(|w| w.reconciling) || !self.try_cancel_git() {
            self.error = Some("Wait for the working tree update to finish.".to_owned());
            return;
        }
        if let Some(previous) = self.open_wait.take() {
            previous.cancel.store(true, Ordering::Relaxed);
        }
        self.open_generation = self.open_generation.saturating_add(1);
        let generation = self.open_generation;
        let title = open_progress_title(&path);
        self.close_picker();
        self.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-open".to_owned())
            .spawn(move || {
                let _scope = scope("repository", "start");
                event(Level::Info, "repository", "open");
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let outcome = super::session::load_repo_bundle_with_progress(
                    &path,
                    kind,
                    &worker_cancel,
                    Arc::clone(&notify),
                    |stage, fraction| {
                        let _ =
                            progress_tx.send(crate::ui::OpenUpdate::Progress { stage, fraction });
                        wake_ui(&progress_notify);
                    },
                );
                match &outcome {
                    LoadRepoOutcome::Ready(_) => event(Level::Info, "repository", "ready"),
                    LoadRepoOutcome::Cancelled => event(Level::Debug, "repository", "cancelled"),
                    LoadRepoOutcome::Error(_) => event(Level::Error, "repository", "failed"),
                }
                let final_msg = match outcome {
                    super::session::LoadRepoOutcome::Ready(prepared) => {
                        crate::ui::OpenUpdate::Done(Ok(prepared))
                    }
                    super::session::LoadRepoOutcome::Error(err) => {
                        crate::ui::OpenUpdate::Done(Err(err))
                    }
                    super::session::LoadRepoOutcome::Cancelled => crate::ui::OpenUpdate::Cancelled,
                };
                if tx.send(final_msg).is_err() {
                    event(Level::Debug, "repository", "stale");
                }
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.open_wait = Some(crate::ui::OpenWait {
                    reconciling: kind == crate::ui::OpenKind::Reconcile,
                    generation,
                    started_at: std::time::Instant::now(),
                    title,
                    stage: "Starting…",
                    fraction: Some(0.05),
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                self.open_wait = None;
                event(Level::Error, "repository", "spawn_failed");
                self.error = Some(format!("Could not start repository loader: {err}"));
            }
        }
    }

    pub(super) fn poll_open(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.open_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        for update in updates {
            match update {
                crate::ui::OpenUpdate::Progress { stage, fraction } => {
                    if let Some(wait) = &mut self.open_wait
                        && wait.generation == generation
                    {
                        wait.stage = stage;
                        wait.fraction = Some(fraction);
                    }
                }
                crate::ui::OpenUpdate::Done(result) => {
                    self.open_wait = None;
                    if generation == self.open_generation {
                        match result {
                            Ok(prepared) => self.install_prepared(*prepared),
                            Err(err) => self.error = Some(err),
                        }
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::OpenUpdate::Cancelled => {
                    self.open_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.open_wait = None;
            if generation == self.open_generation {
                event(Level::Error, "repository", "disconnected");
                self.error = Some("Repository loader stopped unexpectedly.".to_owned());
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.open_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
        }
    }

    pub(in crate::ui) fn ensure_tabs_rollback(&mut self) {
        if self.pending_tabs_rollback.is_none() {
            self.pending_tabs_rollback = Some(crate::ui::TabsRollback {
                tabs: self.tabs.clone(),
                selections: self.selections.clone(),
            });
        }
    }

    pub(in crate::ui) fn rollback_pending_tabs(&mut self) {
        if let Some(rollback) = self.pending_tabs_rollback.take() {
            self.tabs = rollback.tabs;
            self.selections = rollback.selections;
            self.tab_sync = None;
        }
    }

    /// Stops the active compare or file open. The selected row does not change.
    pub(in crate::ui) fn drop_in_flight_view_load(&mut self) {
        let Some(wait) = self.view_wait.take() else {
            return;
        };
        wait.cancel.store(true, Ordering::Relaxed);
        self.view_generation = self.view_generation.saturating_add(1);
    }

    pub(in crate::ui) fn cancel_view_load(&mut self) {
        if let Some(wait) = self.view_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.view_generation = self.view_generation.saturating_add(1);
        self.deferred_nav = None;
        self.nav.clear_list_cursors();
        self.rollback_pending_tabs();
    }

    /// Clears the selected rows when the load fails.
    /// If `deferred_nav` has a row, keep that row.
    fn note_view_load_failed(&mut self) {
        if self.deferred_nav.is_some() {
            return;
        }
        self.nav.clear_list_cursors();
    }

    fn apply_branch_preview(&mut self, branch: Option<String>) {
        match branch {
            Some(branch) => self.nav.preview_branch(&branch),
            None => self.nav.clear_branch_preview(),
        }
    }

    pub(in crate::ui) fn start_view_load(
        &mut self,
        title: String,
        mode: ViewLoadMode,
        pending_selection: Option<crate::ui::commits::CommitSelection>,
        job: super::session::ViewJob,
    ) {
        if let Some(previous) = self.view_wait.take() {
            previous
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if matches!(mode, ViewLoadMode::Direct) {
            self.rollback_pending_tabs();
        }
        self.view_generation = self.view_generation.saturating_add(1);
        let generation = self.view_generation;
        let cancel_ui = job.cancel_ui();
        let branch_preview = branch_preview_target(
            &job,
            self.session
                .as_ref()
                .map(|session| session.review_branch.as_str()),
        );
        self.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-view".to_owned())
            .spawn(move || {
                let _scope = scope("view", "prepare_view");
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let outcome = super::session::run_view_job_with_progress(
                    job,
                    &worker_cancel,
                    Arc::clone(&notify),
                    |stage, fraction| {
                        let _ =
                            progress_tx.send(crate::ui::ViewUpdate::Progress { stage, fraction });
                        wake_ui(&progress_notify);
                    },
                );
                match &outcome {
                    ViewLoadOutcome::Ready(_) => event(Level::Debug, "view", "ready"),
                    ViewLoadOutcome::Cancelled => event(Level::Debug, "view", "cancelled"),
                    ViewLoadOutcome::Error(_) => event(Level::Error, "view", "failed"),
                }
                let final_msg = match outcome {
                    super::session::ViewLoadOutcome::Ready(prepared) => {
                        crate::ui::ViewUpdate::Done(Ok(prepared))
                    }
                    super::session::ViewLoadOutcome::Error(err) => {
                        crate::ui::ViewUpdate::Done(Err(err))
                    }
                    super::session::ViewLoadOutcome::Cancelled => crate::ui::ViewUpdate::Cancelled,
                };
                if tx.send(final_msg).is_err() {
                    event(Level::Debug, "view", "stale");
                }
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.view_wait = Some(crate::ui::ViewWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    title,
                    stage: "Starting…",
                    fraction: Some(0.05),
                    cancel_ui,
                    pending_selection,
                    pending_file_landing: None,
                    cancel,
                    rx,
                });
                self.apply_branch_preview(branch_preview);
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                self.view_wait = None;
                self.note_view_load_failed();
                self.rollback_pending_tabs();
                event(Level::Error, "view", "spawn_failed");
                self.error = Some(format!("Could not start view loader: {err}"));
            }
        }
    }

    pub(super) fn poll_view(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.view_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        for update in updates {
            match update {
                crate::ui::ViewUpdate::Progress { stage, fraction } => {
                    if let Some(wait) = &mut self.view_wait
                        && wait.generation == generation
                    {
                        wait.stage = stage;
                        wait.fraction = Some(fraction);
                    }
                }
                crate::ui::ViewUpdate::Done(result) => {
                    let pending_landing = self
                        .view_wait
                        .take()
                        .and_then(|wait| wait.pending_file_landing);
                    if generation == self.view_generation {
                        match result {
                            Ok(prepared) => {
                                self.install_prepared_view(*prepared);
                                if let Some(pending) = pending_landing {
                                    self.apply_pending_file_landing(pending);
                                }
                            }
                            Err(err) => {
                                self.rollback_pending_tabs();
                                self.error = Some(err);
                                self.note_view_load_failed();
                            }
                        }
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::ViewUpdate::Cancelled => {
                    self.view_wait = None;
                    if generation == self.view_generation {
                        self.rollback_pending_tabs();
                        self.note_view_load_failed();
                    }
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.view_wait = None;
            if generation == self.view_generation {
                self.rollback_pending_tabs();
                self.note_view_load_failed();
                event(Level::Error, "view", "disconnected");
                self.error = Some("View loader stopped unexpectedly.".to_owned());
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn start_hover_probe(&mut self, path: std::path::PathBuf) {
        self.hover_probe_generation = self.hover_probe_generation.saturating_add(1);
        let generation = self.hover_probe_generation;
        let probe_path = path.clone();
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-drop-probe".to_owned())
            .spawn(move || {
                let is_dir = probe_path.is_dir();
                let _ = tx.send(is_dir);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.hover_probe = Some(crate::ui::HoverProbeWait {
                    generation,
                    path,
                    rx,
                });
            }
            Err(_) => {
                self.hover_probe = None;
            }
        }
    }

    pub(super) fn poll_hover_probe(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.hover_probe else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok(is_dir)) => {
                let Some(wait) = self.hover_probe.take() else {
                    return;
                };
                if generation != self.hover_probe_generation {
                    return;
                }
                if let Some(cache) = &mut self.hover_drop {
                    let matches_path = matches!(
                        &cache.preview,
                        crate::ui::drop_overlay::DropPreview::Folder(cached)
                            | crate::ui::drop_overlay::DropPreview::NotAFolder(cached)
                            if cached == &wait.path
                    );
                    if matches_path {
                        cache.preview = if is_dir {
                            crate::ui::drop_overlay::DropPreview::Folder(wait.path)
                        } else {
                            crate::ui::drop_overlay::DropPreview::NotAFolder(wait.path)
                        };
                    }
                }
                ctx.request_repaint();
            }
            (_, Err(mpsc::TryRecvError::Empty)) => {}
            (_, Err(mpsc::TryRecvError::Disconnected)) => {
                self.hover_probe = None;
            }
        }
    }

    pub(super) fn cancel_picker_load(&mut self) {
        if let Some(wait) = self.picker_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.picker_generation = self.picker_generation.saturating_add(1);
        if self
            .picker
            .as_ref()
            .is_some_and(|state| state.browse.is_none())
        {
            self.picker = None;
        }
    }

    pub(super) fn close_picker(&mut self) {
        if let Some(wait) = self.picker_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.picker_generation = self.picker_generation.saturating_add(1);
        self.picker = None;
    }

    pub(super) fn start_picker_load(
        &mut self,
        target: super::picker::PickerTarget,
        title: &'static str,
    ) {
        if let Some(previous) = self.picker_wait.take() {
            previous
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.picker_generation = self.picker_generation.saturating_add(1);
        let generation = self.picker_generation;
        let initial_detail = match &target {
            super::picker::PickerTarget::FromInput(_) => "Finding folder…".to_owned(),
            super::picker::PickerTarget::Directory(_) => "Reading folders…".to_owned(),
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-picker".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let outcome = super::picker::load_folder_listing_with_progress(
                    &target,
                    &worker_cancel,
                    |detail| {
                        let _ = progress_tx.send(crate::ui::PickerUpdate::Progress(detail));
                        wake_ui(&progress_notify);
                    },
                );
                let final_msg = match outcome {
                    super::picker::PickerOutcome::Ready(browse) => {
                        crate::ui::PickerUpdate::Done(browse)
                    }
                    super::picker::PickerOutcome::Cancelled => crate::ui::PickerUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.picker_wait = Some(crate::ui::PickerWait {
                    generation,
                    title,
                    detail: initial_detail,
                    cancel,
                    rx,
                });
            }
            Err(err) => {
                self.picker_wait = None;
                if self
                    .picker
                    .as_ref()
                    .is_some_and(|state| state.browse.is_none())
                {
                    self.picker = None;
                }
                self.error = Some(format!("Could not start folder browser: {err}"));
            }
        }
    }

    pub(super) fn poll_picker(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.picker_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        for update in updates {
            match update {
                crate::ui::PickerUpdate::Progress(detail) => {
                    if let Some(wait) = &mut self.picker_wait
                        && wait.generation == generation
                    {
                        wait.detail = detail;
                    }
                }
                crate::ui::PickerUpdate::Done(browse) => {
                    self.picker_wait = None;
                    if generation == self.picker_generation
                        && let Some(state) = &mut self.picker
                    {
                        state.browse = Some(browse);
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::PickerUpdate::Cancelled => {
                    self.picker_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.picker_wait = None;
            if generation == self.picker_generation {
                if self
                    .picker
                    .as_ref()
                    .is_some_and(|state| state.browse.is_none())
                {
                    self.picker = None;
                }
                self.error = Some("Folder browser stopped unexpectedly.".to_owned());
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn poll_installation(&mut self) {
        if let Some(Ok(Some(line))) = crate::ui::worker::Worker::poll(&mut self.installation_probe)
        {
            self.analysis_logs.push(line);
            line.clone_into(&mut self.analysis_note);
        }
    }

    pub(super) fn apply_analysis_policy(&mut self) {
        use crate::analysis::TrustChoice;
        let prefs = self.preferences.settings();
        let Some(session) = self.session.as_ref().filter(|s| s.index_ready) else {
            return;
        };
        if session.trust == TrustChoice::Ask && prefs.lsp_trust == crate::settings::TrustPolicy::Ask
        {
            if prefs.lsp_mode == crate::settings::LspMode::Container
                && (session.index.has_rust_sources() || session.index.swift_sources_available())
                && let Some(ctx) = self.repaint_ctx.get()
            {
                self.installation_probe = crate::ui::worker::Worker::start(
                    "check-container-install",
                    ctx.clone(),
                    |_| crate::analysis::isolated::installation_hint(),
                )
                .ok();
            }
            return;
        }
        if !matches!(session.trust, TrustChoice::Ask | TrustChoice::Pending) {
            return;
        }
        let selected = crate::ui::trust::provider_for(
            prefs.lsp_mode,
            &session.index,
            session.swift_build_description,
        );
        if let Some(choice) = selected {
            self.choose_trust(choice);
        } else if let Some(session) = &mut self.session {
            session.trust = TrustChoice::Syntax;
            crate::ui::trust::UNSUPPORTED.clone_into(&mut self.analysis_note);
            self.analysis_logs.push(&self.analysis_note);
        }
    }

    pub(super) fn choose_trust(&mut self, choice: crate::analysis::TrustChoice) {
        if !self.preferences.settings().lsp_mode.allows(choice) {
            return;
        }
        #[cfg(test)]
        let dir = self.trust_dir_override.clone();
        #[cfg(not(test))]
        let dir = None;
        self.choose_trust_in(choice, dir);
    }

    pub(super) fn choose_trust_in(
        &mut self,
        choice: crate::analysis::TrustChoice,
        dir: Option<std::path::PathBuf>,
    ) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        if let Some(session) = &mut self.session {
            session.trust = choice;
        }
        self.cancel_analysis();
        self.restore_syntax_index();
        if choice == crate::analysis::TrustChoice::Syntax {
            self.trust_restrictions.insert(root.clone(), choice);
            self.enqueue_trust_persist(root, choice, dir);
        } else if choice == crate::analysis::TrustChoice::Pending {
            self.apply_analysis_policy();
        } else if choice.provider().is_some() {
            self.maybe_start_analysis();
        }
    }

    fn ensure_trust_worker(
        &mut self,
    ) -> Result<&mpsc::Sender<crate::ui::TrustPersistRequest>, String> {
        if self.trust_worker.is_none() {
            let (req_tx, req_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("reviewable-trust".to_owned())
                .spawn(move || run_trust_persist_worker(&req_rx, &done_tx))
                .map_err(|err| format!("Could not start project trust worker: {err}"))?;
            self.trust_worker = Some(crate::ui::TrustPersistWorker {
                tx: req_tx,
                rx: done_rx,
            });
        }
        Ok(&self
            .trust_worker
            .as_ref()
            .expect("trust worker was initialized")
            .tx)
    }

    fn enqueue_trust_persist(
        &mut self,
        root: std::path::PathBuf,
        choice: crate::analysis::TrustChoice,
        dir: Option<std::path::PathBuf>,
    ) {
        self.trust_generation = self.trust_generation.saturating_add(1);
        let generation = self.trust_generation;
        let notify = Arc::clone(&self.repaint_ctx);
        let request = crate::ui::TrustPersistRequest {
            generation,
            dir,
            root,
            choice,
            notify,
        };
        match self.ensure_trust_worker() {
            Ok(tx) => match tx.send(request) {
                Ok(()) => self.trust_pending = Some(generation),
                Err(mpsc::SendError(retry_req)) => {
                    self.trust_worker = None;
                    match self.ensure_trust_worker() {
                        Ok(tx) => {
                            if tx.send(retry_req).is_ok() {
                                self.trust_pending = Some(generation);
                            } else {
                                self.trust_worker = None;
                                self.trust_pending = None;
                                self.error =
                                    Some("Project trust worker stopped unexpectedly.".to_owned());
                            }
                        }
                        Err(err) => {
                            self.trust_pending = None;
                            self.error = Some(err);
                        }
                    }
                }
            },
            Err(err) => {
                self.trust_pending = None;
                self.error = Some(err);
            }
        }
    }

    pub(super) fn poll_trust(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        {
            let Some(worker) = &self.trust_worker else {
                return;
            };
            loop {
                match worker.rx.try_recv() {
                    Ok(done) => updates.push(done),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        let had_updates = !updates.is_empty();
        for done in updates {
            if done.generation == self.trust_generation {
                self.trust_pending = None;
                if let Err(err) = done.result {
                    self.error = Some(err);
                }
            }
        }

        if disconnected {
            self.trust_worker = None;
            if self.trust_pending.take().is_some() {
                self.error = Some("Project trust worker stopped unexpectedly.".to_owned());
            }
            ctx.request_repaint();
            return;
        }

        if had_updates {
            ctx.request_repaint();
        }
    }

    pub(in crate::ui) fn cancel_index(&mut self) {
        if let Some(wait) = self.index_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.index_generation = self.index_generation.saturating_add(1);
    }

    pub(super) fn cancel_analysis(&mut self) {
        self.installation_probe = None;
        if let Some(wait) = self.analysis_wait.take() {
            self.analysis_logs.push("Analysis cancelled.");
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.analysis_generation = self.analysis_generation.saturating_add(1);
        self.analysis_note.clear();
    }

    fn refresh_current_analysis(&mut self) {
        if let Some(session) = &mut self.session {
            crate::ui::context::panel::refresh_current(&mut session.context, &session.index);
        }
        self.edge_cursor = None;
        if self.hover.as_ref().and_then(|hover| hover.context_pane)
            != Some(crate::ui::context::panel::ContextPane::Before)
        {
            self.hover = None;
        }
    }

    fn restore_syntax_index(&mut self) {
        if let Some(session) = &mut self.session
            && let Some(syntax) = session.syntax_index.take()
        {
            session.index = syntax;
            self.refresh_current_analysis();
        }
    }

    pub(super) fn maybe_start_analysis(&mut self) {
        let ready = self
            .session
            .as_ref()
            .is_some_and(|session| session.trust.provider().is_some() && session.index_ready);
        if !ready || self.analysis_wait.is_some() {
            return;
        }
        // A provider that becomes unavailable must not retain its old links.
        self.restore_syntax_index();
        self.analysis_note.clear();
        let Some(session) = &self.session else {
            return;
        };
        let choice = session.trust;
        let Some(first) = choice.provider() else {
            return;
        };
        if !choice.eligible(&session.index, session.swift_build_description) {
            return;
        }
        let index = Arc::clone(&session.index);
        let initial = if choice.isolated() {
            "Finding Podman or Docker…".to_owned()
        } else {
            format!("Finding {}…", first.server())
        };
        let oid = session.index_oid().map(str::to_owned);
        let root = session.root.clone();
        self.analysis_generation = self.analysis_generation.saturating_add(1);
        let generation = self.analysis_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        self.analysis_logs.push(&initial);
        self.analysis_note.clone_from(&initial);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-analysis".to_owned())
            .spawn(move || {
                let outcome = run_selected_analysis(
                    index,
                    choice,
                    crate::analysis::providers::Workspace::Checkout(&root, oid.as_deref()),
                    &worker_cancel,
                    &tx,
                    &notify,
                );
                let _ = tx.send(crate::ui::AnalysisUpdate::Done(outcome));
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.analysis_wait = Some(crate::ui::AnalysisWait {
                    interactive: None,
                    analyzer: first,
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: initial,
                    fraction: None,
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                if let Some(session) = &mut self.session {
                    session.trust = crate::analysis::TrustChoice::Syntax;
                }
                self.analysis_note = format!("Could not resolve names: {err}");
                self.analysis_logs.push(&self.analysis_note);
            }
        }
    }

    pub(super) fn poll_analysis(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.analysis_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        if generation != self.analysis_generation
            || !self
                .session
                .as_ref()
                .is_some_and(|session| session.trust.provider().is_some() && session.index_ready)
        {
            if let Some(wait) = self.analysis_wait.take() {
                wait.cancel.store(true, Ordering::Relaxed);
            }
            return;
        }

        for update in updates {
            match update {
                crate::ui::AnalysisUpdate::Interactive(client) => {
                    if let Some(wait) = &mut self.analysis_wait {
                        wait.interactive = Some(client);
                    }
                }
                crate::ui::AnalysisUpdate::Log(line) => {
                    if let Some(wait) = &mut self.analysis_wait {
                        wait.detail.clone_from(&line);
                    }
                    self.analysis_logs.push(&line);
                    ctx.request_repaint();
                }
                crate::ui::AnalysisUpdate::Progress(progress) => {
                    if let Some(wait) = &mut self.analysis_wait
                        && wait.generation == generation
                    {
                        wait.analyzer = progress.analyzer;
                        let (detail, fraction) = format_analysis_progress(progress);
                        self.analysis_note.clone_from(&detail);
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::AnalysisUpdate::Provider { root, oid, index } => {
                    if let Some(session) = &mut self.session
                        && session.root == root
                        && session.index_oid() == oid.as_deref()
                    {
                        if session.syntax_index.is_none() {
                            session.syntax_index = Some(Arc::clone(&session.index));
                        }
                        session.index = index;
                        self.refresh_current_analysis();
                    }
                }
                crate::ui::AnalysisUpdate::Done(note) => {
                    self.analysis_wait = None;
                    if !note.is_empty()
                        && let Some(session) = &mut self.session
                        && session.trust.provider().is_some()
                    {
                        session.trust = crate::analysis::TrustChoice::Syntax;
                    }
                    self.analysis_logs.push(if note.is_empty() {
                        "Analysis complete."
                    } else {
                        &note
                    });
                    self.analysis_note = note;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.analysis_wait = None;
            if generation == self.analysis_generation {
                "Name resolution stopped.".clone_into(&mut self.analysis_note);
                self.analysis_logs.push(&self.analysis_note);
                if let Some(session) = &mut self.session {
                    session.trust = crate::analysis::TrustChoice::Syntax;
                }
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.analysis_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
        }
    }

    pub(super) fn index_unavailable(&mut self, message: &str) {
        self.analysis_logs.push(message);
        self.error = Some(message.to_owned());
        if let Some(session) = &mut self.session
            && !session.index_ready
        {
            session.trust = crate::analysis::TrustChoice::Syntax;
        }
    }

    pub(super) fn poll_index(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.index_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        if generation != self.index_generation {
            self.index_wait = None;
            return;
        }
        for update in updates {
            match update {
                crate::ui::IndexUpdate::Progress(progress) => {
                    if let Some(wait) = &mut self.index_wait
                        && wait.generation == generation
                    {
                        let (detail, fraction) = format_index_progress(progress);
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::IndexUpdate::Current(index) => {
                    if let Some(session) = &mut self.session {
                        session.index = Arc::from(index);
                        session.index_ready = true;
                    }
                    self.apply_analysis_policy();
                    ctx.request_repaint();
                }
                crate::ui::IndexUpdate::Before(index) => {
                    self.index_wait = None;
                    if let Some(session) = &mut self.session {
                        session.before_index = Some(index);
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::IndexUpdate::Failed(error) => {
                    self.index_wait = None;
                    self.index_unavailable(&format!("Revision index unavailable: {error}"));
                    ctx.request_repaint();
                    return;
                }
                crate::ui::IndexUpdate::Done(index) => {
                    self.index_wait = None;
                    if let Some(session) = &mut self.session {
                        if session.worktree_changed(&index) {
                            session.index_ready = false;
                            self.index_unavailable(
                                "The open file changed during indexing. Reopen the file.",
                            );
                        } else {
                            session.index = Arc::from(index);
                            session.index_ready = true;
                        }
                    }
                    self.apply_analysis_policy();
                    ctx.request_repaint();
                    return;
                }
                crate::ui::IndexUpdate::Cancelled => {
                    self.index_wait = None;
                    if self.session.as_ref().is_some_and(|s| !s.index_ready) {
                        self.index_unavailable("Indexing stopped. Using syntax only.");
                    }
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.index_wait = None;
            if self.session.as_ref().is_some_and(|s| !s.index_ready) {
                self.index_unavailable("Indexing stopped. Using syntax only.");
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.index_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
        }
    }

    pub(super) fn cancel_cli_job(&mut self) {
        if let Some(wait) = self.cli_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.cli_generation = self.cli_generation.saturating_add(1);
    }

    pub(super) fn poll_cli(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.cli_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        for update in updates {
            match update {
                crate::ui::CliUpdate::Progress { detail, fraction } => {
                    if let Some(wait) = &mut self.cli_wait
                        && wait.generation == generation
                    {
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::CliUpdate::Done(done) => {
                    self.cli_wait = None;
                    if generation == self.cli_generation {
                        match done.path_dir_update {
                            crate::ui::CliPathDirUpdate::Keep => {}
                            crate::ui::CliPathDirUpdate::Added(dir) => {
                                self.cli_added_path_dir = Some(dir);
                            }
                            crate::ui::CliPathDirUpdate::Cleared => {
                                self.cli_added_path_dir = None;
                            }
                        }
                        self.cli.status = Some(done.status);
                        self.cli.feedback = done.feedback;
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::CliUpdate::Cancelled => {
                    self.cli_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.cli_wait = None;
            if generation == self.cli_generation {
                self.cli.feedback = Some(crate::ui::cli_install::CliFeedback::Error(
                    "CLI installer worker stopped unexpectedly.".to_owned(),
                ));
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.cli_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
        }
    }

    pub(in crate::ui) fn restore_cli_page(&mut self) {
        // An install may have finished while another tab was active. Keep its
        // result visible until the user chooses Re-check or runs a new action.
        if self.cli.feedback.is_none() {
            self.start_cli_job(CliOp::Inspect);
        }
    }

    pub(super) fn start_cli_job(&mut self, op: CliOp) {
        if self.cli_wait.is_some() {
            return;
        }
        self.cli_generation = self.cli_generation.saturating_add(1);
        let generation = self.cli_generation;
        let title = op.title();
        let detail = op.initial_detail();
        let known_dir = self.cli_added_path_dir.clone();
        if matches!(op, CliOp::Inspect) {
            self.cli.feedback = None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-cli".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let outcome =
                    run_cli_op_with_progress(op, known_dir, &worker_cancel, |detail, fraction| {
                        let _ =
                            progress_tx.send(crate::ui::CliUpdate::Progress { detail, fraction });
                        wake_ui(&progress_notify);
                    });
                let final_msg = match outcome {
                    Some(done) => crate::ui::CliUpdate::Done(done),
                    None => crate::ui::CliUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.cli_wait = Some(crate::ui::CliWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    title,
                    detail,
                    fraction: None,
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                self.cli.feedback = Some(crate::ui::cli_install::CliFeedback::Error(format!(
                    "Could not start CLI installer thread: {err}"
                )));
            }
        }
    }

    pub(super) fn cancel_git_read(&mut self) {
        self.try_cancel_git();
    }

    fn try_cancel_git(&mut self) -> bool {
        // Cancellation and the worker contend for a single decision. If the
        // worker wins, retain its receiver until reconciliation is queued.
        if self
            .git_wait
            .as_ref()
            .is_some_and(|wait| wait.update_claimed.swap(true, Ordering::Relaxed))
        {
            return false;
        }
        if let Some(wait) = self.git_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.git_generation = self.git_generation.saturating_add(1);
        true
    }

    pub(super) fn start_git_read(&mut self, kind: crate::ui::GitReadKind) {
        let Some(session) = &self.session else {
            return;
        };
        if self.open_wait.is_some() {
            self.error = Some("The repository is still opening.".to_owned());
            return;
        }
        let root = session.root.clone();
        if !self.try_cancel_git() {
            return;
        }
        self.git_status = None;
        let update_claimed = Arc::new(AtomicBool::new(false));
        let worker_claim = Arc::clone(&update_claimed);
        let generation = self.git_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-git".to_owned())
            .spawn(move || {
                let _scope = scope("git", "start");
                event(
                    Level::Info,
                    "git",
                    match kind {
                        crate::ui::GitReadKind::Fetch => "fetch",
                        crate::ui::GitReadKind::Pull => "pull",
                    },
                );
                let finish = run_git_read(&worker_claim, &root, kind, &worker_cancel, &tx, &notify);
                match &finish {
                    crate::ui::GitFinish::Ready { .. } => event(Level::Info, "git", "complete"),
                    crate::ui::GitFinish::Failed { .. } => event(Level::Error, "git", "failed"),
                    crate::ui::GitFinish::Cancelled => event(Level::Debug, "git", "cancelled"),
                }
                if tx.send(crate::ui::GitUpdate::Finished(finish)).is_err() {
                    event(Level::Debug, "git", "stale");
                }
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.git_wait = Some(crate::ui::GitWait {
                    update_claimed,
                    generation,
                    started_at: std::time::Instant::now(),
                    title: kind.title(),
                    detail: kind.detail().to_owned(),
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                self.git_wait = None;
                event(Level::Error, "git", "spawn_failed");
                self.error = Some(format!("Could not start git worker: {err}"));
            }
        }
    }

    pub(super) fn poll_git(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.git_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };

        for update in updates {
            match update {
                crate::ui::GitUpdate::Progress { detail } => {
                    if let Some(wait) = &mut self.git_wait
                        && wait.generation == generation
                    {
                        wait.detail = detail;
                    }
                }
                crate::ui::GitUpdate::Finished(finish) => {
                    self.git_wait = None;
                    if generation == self.git_generation {
                        self.apply_git_finish(finish);
                    }
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.git_wait = None;
            if generation == self.git_generation {
                event(Level::Error, "git", "disconnected");
                self.error = Some("Git worker stopped unexpectedly.".to_owned());
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.git_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
        }
    }

    fn apply_git_finish(&mut self, finish: crate::ui::GitFinish) {
        match finish {
            crate::ui::GitFinish::Cancelled => {}
            crate::ui::GitFinish::Failed { message } => {
                self.git_status = None;
                self.error = Some(message);
            }
            crate::ui::GitFinish::Ready {
                root,
                message,
                reload,
            } => {
                let same_root = self
                    .session
                    .as_ref()
                    .is_some_and(|session| session.root == root);
                if !same_root {
                    return;
                }
                self.error = None;
                self.git_status = Some(message);
                if reload {
                    self.start_open_repo(root, crate::ui::OpenKind::Reconcile);
                }
            }
        }
    }

    pub(super) fn poll_commits(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(session) = &self.session else {
                return;
            };
            if session.history.tail != crate::ui::commits::HistoryTail::Loading {
                return;
            }
            let Some(stream) = &session.history.stream else {
                return;
            };
            stream.try_recv()
        };
        match received {
            Ok(Ok(page)) => {
                if let Some(session) = &mut self.session {
                    session.history.append_page(page);
                }
                ctx.request_repaint();
            }
            Ok(Err(err)) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    session.history.tail = crate::ui::commits::HistoryTail::Complete;
                    session.history.stream = None;
                }
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(session) = &mut self.session {
                    session.history.tail = crate::ui::commits::HistoryTail::Complete;
                    session.history.stream = None;
                }
                ctx.request_repaint();
            }
        }
    }

    /// Computes total `+added −removed` diff stats for each branch against `base_branch`
    /// on a background worker thread so the UI thread never blocks on Git I/O.
    pub(super) fn start_branch_stats(&mut self) {
        if let Some(previous) = self.branch_stats_wait.take() {
            previous
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.branch_stats_generation = self.branch_stats_generation.saturating_add(1);
        let generation = self.branch_stats_generation;

        let Some(session) = &self.session else {
            return;
        };
        let pending: Vec<String> = session
            .branches
            .iter()
            .filter(|branch| !session.branch_stats.contains_key(branch.as_str()))
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        let root = session.root.clone();
        let base = session.base_branch.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let notify = Arc::clone(&self.repaint_ctx);
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("reviewable-branch-stats".to_owned())
            .spawn(move || {
                for branch in pending {
                    if worker_cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let stat = crate::git::branch_diff_stat(&root, &base, &branch);
                    if worker_cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    if tx.send((branch, stat)).is_err() {
                        return;
                    }
                    wake_ui(&notify);
                }
            })
            .is_ok()
        {
            self.branch_stats_wait = Some(crate::ui::BranchStatsWait {
                generation,
                cancel,
                rx,
            });
        }
    }

    /// Drains completed background branch diff stats without blocking.
    pub(super) fn poll_branch_stats(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.branch_stats_wait else {
                return;
            };
            loop {
                match wait.rx.try_recv() {
                    Ok(item) => updates.push(item),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            wait.generation
        };
        if generation != self.branch_stats_generation {
            self.branch_stats_wait = None;
            return;
        }
        let changed = !updates.is_empty();
        if let Some(session) = &mut self.session {
            for (branch, stat) in updates {
                session.branch_stats.insert(branch, stat);
            }
        }
        if disconnected {
            self.branch_stats_wait = None;
        }
        if changed {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::test_support::TempDir;
    use crate::test_support::git;

    #[test]
    fn poll_index_drops_stale_generation_and_cancel_leaves_session_usable() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::symbols::SymbolIndex;
        use crate::ui::IndexUpdate;
        use crate::ui::IndexWait;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files("idx-gen", &[("src/lib.rs", "pub fn alpha() {}\n")]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "pub fn alpha() {}\n",
        ));
        app.session.as_mut().expect("session").index_ready = false;

        // Stale generation result is ignored.
        app.index_generation = 5;
        let (tx, rx) = mpsc::channel();
        app.index_wait = Some(IndexWait {
            generation: 4,
            started_at: std::time::Instant::now(),
            detail: "Scanning files…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        let fresh_index = crate::symbols::index_repo(&dir);
        tx.send(IndexUpdate::Done(Box::new(fresh_index))).unwrap();
        app.poll_index(&ctx);
        assert!(app.index_wait.is_none());
        assert!(
            !app.session.as_ref().expect("session").index_ready,
            "stale index generation must not overwrite session index"
        );

        // Cancelling sets the flag, bumps generation, clears index_wait, and keeps session open.
        let (_tx2, rx2) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.index_wait = Some(IndexWait {
            generation: app.index_generation,
            started_at: std::time::Instant::now(),
            detail: "1 / 10 files".to_owned(),
            fraction: Some(0.1),
            cancel: Arc::clone(&cancel_flag),
            rx: rx2,
        });
        let before_gen = app.index_generation;
        app.cancel_index();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.index_wait.is_none());
        assert!(app.index_generation > before_gen);
        assert!(app.session.is_some());
    }

    #[test]
    fn poll_cli_drops_stale_generation_and_cancel_preserves_prior_state() {
        use std::path::PathBuf;
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::cli::CliStatus;
        use crate::cli::PathMembership;
        use crate::ui::CliJobDone;
        use crate::ui::CliPathDirUpdate;
        use crate::ui::CliState;
        use crate::ui::CliUpdate;
        use crate::ui::CliWait;
        use crate::ui::ReviewApp;
        use crate::ui::cli_install::CliFeedback;

        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let original_status = CliStatus::NotInstalled {
            install_path: PathBuf::from("/usr/local/bin/revw"),
            path_membership: PathMembership::OnPath,
        };
        let original_feedback = CliFeedback::Success("Previous message".to_owned());
        app.cli = CliState {
            status: Some(Ok(original_status.clone())),
            feedback: Some(original_feedback.clone()),
        };
        app.cli_added_path_dir = Some(PathBuf::from("/keep/me"));

        // Stale CLI generation is dropped.
        app.cli_generation = 3;
        let (tx, rx) = mpsc::channel();
        app.cli_wait = Some(CliWait {
            generation: 2,
            started_at: std::time::Instant::now(),
            title: "Installing 'revw'",
            detail: "Writing launcher…",
            fraction: Some(0.25),
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(CliUpdate::Done(CliJobDone {
            status: Err("stale error".to_owned()),
            feedback: Some(CliFeedback::Error("stale feedback".to_owned())),
            path_dir_update: CliPathDirUpdate::Cleared,
        }))
        .unwrap();
        app.poll_cli(&ctx);
        assert!(app.cli_wait.is_none());
        assert_eq!(app.cli_added_path_dir, Some(PathBuf::from("/keep/me")));
        assert_eq!(app.cli.status, Some(Ok(original_status.clone())));
        assert_eq!(app.cli.feedback, Some(original_feedback.clone()));

        // Cancelling sets cancel flag, clears cli_wait, bumps generation, and keeps prior state.
        let (_tx2, rx2) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.cli_wait = Some(CliWait {
            generation: app.cli_generation,
            started_at: std::time::Instant::now(),
            title: "Installing 'revw'",
            detail: "Writing launcher…",
            fraction: Some(0.25),
            cancel: Arc::clone(&cancel_flag),
            rx: rx2,
        });
        let before_gen = app.cli_generation;
        app.cancel_cli_job();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.cli_wait.is_none());
        assert!(app.cli_generation > before_gen);
        assert_eq!(app.cli_added_path_dir, Some(PathBuf::from("/keep/me")));
        assert_eq!(app.cli.status, Some(Ok(original_status)));
        assert_eq!(app.cli.feedback, Some(original_feedback));
    }

    #[test]
    fn poll_analysis_drops_stale_generation_and_cancel_preserves_trust() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::analysis::TrustChoice;
        use crate::symbols::SymbolIndex;
        use crate::ui::AnalysisUpdate;
        use crate::ui::AnalysisWait;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files("ra-gen", &[("src/lib.rs", "pub fn alpha() {}\n")]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "pub fn alpha() {}\n",
        );
        session.trust = TrustChoice::HostRust;
        app.session = Some(session);

        // Stale analysis generation is ignored.
        app.analysis_generation = 4;
        let (tx, rx) = mpsc::channel();
        app.analysis_wait = Some(AnalysisWait {
            interactive: None,
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: 3,
            started_at: std::time::Instant::now(),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(AnalysisUpdate::Done("stale failure".to_owned()))
            .unwrap();
        app.poll_analysis(&ctx);
        assert!(app.analysis_wait.is_none());
        assert!(
            app.analysis_note.is_empty(),
            "stale analysis error must not overwrite analysis_note"
        );

        // Non-destructive cancel stops worker, clears progress, and preserves TrustChoice::HostRust.
        let (_tx2, rx2) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.analysis_wait = Some(AnalysisWait {
            interactive: None,
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: app.analysis_generation,
            started_at: std::time::Instant::now(),
            detail: "Resolving references (2 / 10)…".to_owned(),
            fraction: Some(0.2),
            cancel: Arc::clone(&cancel_flag),
            rx: rx2,
        });
        "Resolving references (2 / 10)…".clone_into(&mut app.analysis_note);
        let before_gen = app.analysis_generation;
        app.cancel_analysis();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.analysis_wait.is_none());
        assert!(app.analysis_generation > before_gen);
        assert_eq!(app.analysis_note, "");
        assert_eq!(
            app.session.as_ref().expect("session").trust,
            TrustChoice::HostRust,
            "cancelling in-flight analysis must not forcibly demote TrustChoice to Syntax"
        );
    }

    #[test]
    fn one_host_grant_only_updates_the_requested_provider() {
        use std::sync::OnceLock;
        use std::sync::mpsc;

        use crate::analysis::AnalyzerKind;
        use crate::ui::AnalysisUpdate;

        let dir = TempDir::with_files(
            "provider-cumulative",
            &[
                ("lib.rs", "fn ping() {}\nfn call() { ping(); }\n"),
                ("main.swift", "func ping() {}\nping()\n"),
            ],
        );
        let mut index = crate::symbols::index_repo(&dir);
        for (kind, file, start) in [
            (AnalyzerKind::Rust, "lib.rs", 25),
            (AnalyzerKind::Swift, "main.swift", 15),
        ] {
            index.replace_semantic(
                kind,
                vec![crate::symbols::SemanticLink {
                    file: file.to_owned(),
                    start,
                    end: start + 4,
                    target_file: file.to_owned(),
                    target_line: 1,
                    target_name: "ping".to_owned(),
                }],
            );
            // Both checks fail before any real server can run.
            dir.write(file, "// changed\n");
        }
        let original = Arc::new(index);
        let (tx, rx) = mpsc::channel();
        super::run_selected_analysis(
            Arc::clone(&original),
            crate::analysis::TrustChoice::HostRust,
            crate::analysis::providers::Workspace::Checkout(&dir, None),
            &AtomicBool::new(false),
            &tx,
            &OnceLock::new(),
        );
        let count = |index: &crate::symbols::SymbolIndex| {
            [AnalyzerKind::Rust, AnalyzerKind::Swift]
                .into_iter()
                .filter(|kind| index.has_semantic(*kind))
                .count()
        };
        assert_eq!(count(&original), 2);
        let publications = rx
            .try_iter()
            .filter_map(|update| match update {
                AnalysisUpdate::Provider { index, .. } => Some(count(&index)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(publications, [1]);
    }

    #[test]
    fn provider_updates_match_the_snapshot_and_stop_on_trust_revocation() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::analysis::AnalyzerKind;
        use crate::analysis::TrustChoice;
        use crate::ui::AnalysisUpdate;
        use crate::ui::AnalysisWait;
        use crate::ui::ReviewApp;

        let text = "func ping() {}\nping()\n";
        let dir = TempDir::with_files("provider-generation", &[("main.swift", text)]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            crate::symbols::index_repo(&dir),
            "main.swift",
            text,
        );
        session.trust = TrustChoice::HostRust;
        app.session = Some(session);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.analysis_wait = Some(AnalysisWait {
            interactive: None,
            analyzer: crate::analysis::AnalyzerKind::Rust,
            generation: app.analysis_generation,
            started_at: std::time::Instant::now(),
            detail: String::new(),
            fraction: None,
            cancel: Arc::clone(&cancel),
            rx,
        });
        let syntax = Arc::clone(&app.session.as_ref().expect("session").index);
        let mut enriched = Arc::clone(&syntax);
        Arc::make_mut(&mut enriched).replace_semantic(
            AnalyzerKind::Swift,
            vec![crate::symbols::SemanticLink {
                file: "main.swift".to_owned(),
                start: 15,
                end: 19,
                target_file: "main.swift".to_owned(),
                target_line: 1,
                target_name: "ping".to_owned(),
            }],
        );
        let update = |oid| AnalysisUpdate::Provider {
            root: dir.to_path_buf(),
            oid,
            index: Arc::clone(&enriched),
        };
        let linked = |app: &ReviewApp| {
            app.session
                .as_ref()
                .expect("session")
                .index
                .has_swift_links()
        };
        tx.send(update(Some("abc".to_owned()))).unwrap();
        app.poll_analysis(&ctx);
        assert!(!linked(&app), "a commit cannot enrich the worktree");
        tx.send(update(None)).unwrap();
        app.poll_analysis(&ctx);
        assert!(linked(&app));
        let cursor = app.cursor_pinned("ping", "main.swift", 1, None);
        assert!(cursor.best.is_some());
        let panes = &mut app.session.as_mut().unwrap().context;
        panes.current = Some(cursor);
        panes.before = Some(crate::ui::fixtures::cursor_named("old"));
        app.edge_cursor = Some(crate::ui::EdgeCursor {
            from: "caller".to_owned(),
            to: "ping".to_owned(),
            next: 1,
        });
        app.before_edge.clone_from(&app.edge_cursor);
        tx.send(update(None)).unwrap();
        app.choose_trust_in(TrustChoice::Syntax, Some(dir.join("trust")));
        app.poll_analysis(&ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(Arc::ptr_eq(
            &syntax,
            &app.session.as_ref().expect("session").index
        ));
        assert!(
            !linked(&app),
            "revocation discards queued and applied links"
        );
        let panes = &app.session.as_ref().unwrap().context;
        assert!(panes.current.is_none());
        assert!(panes.before.is_some());
        assert!(app.edge_cursor.is_none());
        assert!(app.before_edge.is_some());
    }

    #[test]
    fn git_read_keeps_prior_state_on_cancel_and_drops_a_stale_result() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;
        use std::time::Duration;
        use std::time::Instant;

        use crate::symbols::SymbolIndex;
        use crate::ui::GitFinish;
        use crate::ui::GitReadKind;
        use crate::ui::GitUpdate;
        use crate::ui::GitWait;
        use crate::ui::OpenWait;
        use crate::ui::ReviewApp;

        let ctx = egui::Context::default();
        let dir = TempDir::with_files("git-ui-stale", &[("file.txt", "keep\n")]);
        let mut app = ReviewApp::new(None);
        app.progress_show_delay = Duration::ZERO;
        app.start_git_read(GitReadKind::Fetch);
        assert!(
            app.git_wait.is_none(),
            "fetch does nothing without a session"
        );

        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "file.txt",
            "keep\n",
        ));
        app.git_status = Some("keep".to_owned());

        let (_open_tx, open_rx) = mpsc::channel();
        app.open_wait = Some(OpenWait {
            reconciling: false,
            generation: 1,
            started_at: Instant::now(),
            title: "Opening".to_owned(),
            stage: "Starting…",
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx: open_rx,
        });
        app.start_git_read(GitReadKind::Pull);
        assert!(app.git_wait.is_none());
        assert_eq!(
            app.error.as_deref(),
            Some("The repository is still opening.")
        );
        app.open_wait = None;
        app.error = None;

        app.git_generation = 5;
        let (tx, rx) = mpsc::channel();
        app.git_wait = Some(GitWait {
            update_claimed: Arc::new(AtomicBool::new(false)),
            generation: 4,
            started_at: Instant::now(),
            title: "Fetching",
            detail: "Downloading remote branch tips…".to_owned(),
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(GitUpdate::Finished(GitFinish::Ready {
            root: dir.to_path_buf(),
            message: "Fetched origin.".to_owned(),
            reload: false,
        }))
        .unwrap();
        app.poll_git(&ctx);
        assert!(app.git_wait.is_none());
        assert_eq!(app.git_status.as_deref(), Some("keep"));

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel::<GitUpdate>();
        app.git_generation = 7;
        app.git_wait = Some(GitWait {
            update_claimed: Arc::new(AtomicBool::new(false)),
            generation: 7,
            started_at: Instant::now(),
            title: "Fetching",
            detail: "Downloading remote branch tips…".to_owned(),
            cancel: Arc::clone(&cancel_flag),
            rx,
        });
        let gate = Arc::clone(&app.git_wait.as_ref().expect("git").update_claimed);
        gate.store(true, Ordering::Relaxed);
        app.cancel_git_read();
        app.start_git_read(GitReadKind::Fetch);
        assert!(app.git_wait.is_some());
        assert_eq!(app.git_generation, 7);
        assert!(!cancel_flag.load(Ordering::Relaxed));
        gate.store(false, Ordering::Relaxed);
        app.cancel_git_read();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.git_wait.is_none());
        assert!(app.git_generation > 7);
        assert_eq!(app.git_status.as_deref(), Some("keep"));
    }

    #[test]
    fn fetch_from_the_panel_updates_upstream_without_touching_the_worktree() {
        use std::time::Duration;
        use std::time::Instant;

        use crate::ui::GitReadKind;
        use crate::ui::ReviewApp;

        let ctx = egui::Context::default();
        let origin_work = TempDir::new("git-ui-seed");
        git(&origin_work, &["init", "-b", "main"]);
        git(&origin_work, &["config", "user.email", "test@example.com"]);
        git(&origin_work, &["config", "user.name", "Test"]);
        std::fs::write(origin_work.join("file.txt"), "one\n").unwrap();
        git(&origin_work, &["add", "file.txt"]);
        git(&origin_work, &["commit", "-m", "one"]);
        let bare = TempDir::new("git-ui-bare");
        git(
            &bare,
            &["clone", "--bare", origin_work.to_str().unwrap(), "."],
        );
        let local = TempDir::new("git-ui-local");
        git(&local, &["clone", bare.to_str().unwrap(), "."]);
        let other = TempDir::new("git-ui-other");
        git(&other, &["clone", bare.to_str().unwrap(), "."]);
        std::fs::write(other.join("file.txt"), "two\n").unwrap();
        git(&other, &["add", "file.txt"]);
        git(&other, &["commit", "-m", "two"]);
        git(&other, &["push"]);

        let mut app = ReviewApp::new(None);
        app.progress_show_delay = Duration::ZERO;
        app.path_input = local.to_str().expect("utf-8 path").to_owned();
        app.open_input_sync();
        assert!(app.error.is_none(), "open: {:?}", app.error);
        app.start_git_read(GitReadKind::Fetch);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.git_wait.is_some() {
            app.poll_git(&ctx);
            assert!(Instant::now() < deadline, "fetch did not finish");
            if app.git_wait.is_some() {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        assert!(app.error.is_none(), "fetch: {:?}", app.error);
        assert_eq!(app.git_status.as_deref(), Some("Fetched origin."));
        assert_eq!(
            std::fs::read_to_string(local.join("file.txt")).unwrap(),
            "one\n"
        );
    }

    #[test]
    fn trusted_swift_package_without_sourcekit_shows_the_missing_server_sentence() {
        use std::time::Duration;
        use std::time::Instant;

        use crate::analysis::TrustChoice;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files(
            "sk-missing",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func ping() {}\n"),
            ],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "Sources/Demo/main.swift",
            "func ping() {}\n",
        );
        session.trust = TrustChoice::HostSwift;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Present;
        app.session = Some(session);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        if crate::sourcekit::resolve_sourcekit_on_host(&cancel).is_some() {
            return;
        }
        app.maybe_start_analysis();
        let deadline = Instant::now() + Duration::from_secs(8);
        while app.analysis_wait.is_some() {
            app.poll_analysis(&ctx);
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            app.analysis_note.contains("was not found"),
            "missing server note: {}",
            app.analysis_note
        );
        assert!(
            app.analysis_note.contains("File names still work"),
            "{}",
            app.analysis_note
        );
        assert!(
            app.session
                .as_ref()
                .expect("session")
                .index
                .symbols
                .iter()
                .any(|symbol| symbol.name == "ping"),
            "syntax index stays in place"
        );
    }

    #[test]
    fn names_only_does_not_show_the_missing_sourcekit_sentence() {
        use crate::analysis::TrustChoice;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files(
            "sk-names-only",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func ping() {}\n"),
            ],
        );
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "Sources/Demo/main.swift",
            "func ping() {}\n",
        );
        session.trust = TrustChoice::Syntax;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Present;
        app.session = Some(session);
        app.maybe_start_analysis();
        assert!(app.analysis_wait.is_none());
        assert!(
            !app.analysis_note.contains("sourcekit-lsp"),
            "{}",
            app.analysis_note
        );
    }

    #[test]
    fn cancel_sourcekit_leaves_the_syntax_index() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        use std::time::Instant;

        use crate::analysis::TrustChoice;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files(
            "sk-cancel-ui",
            &[
                ("Package.swift", "// swift-tools-version: 6.1\n"),
                ("Sources/Demo/main.swift", "func ping() {}\n"),
            ],
        );
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let before = index.symbols.len();
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "Sources/Demo/main.swift",
            "func ping() {}\n",
        );
        session.trust = TrustChoice::HostSwift;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Present;
        app.session = Some(session);
        app.maybe_start_analysis();
        if let Some(wait) = &app.analysis_wait {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        app.cancel_analysis();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.analysis_wait.is_some() && Instant::now() < deadline {
            app.poll_analysis(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.analysis_wait.is_none());
        assert_eq!(
            app.session.as_ref().expect("session").index.symbols.len(),
            before
        );
        assert_eq!(
            app.session.as_ref().expect("session").trust,
            TrustChoice::HostSwift
        );
    }

    #[test]
    fn trusted_lone_swift_file_does_not_start_sourcekit() {
        use crate::analysis::TrustChoice;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files(
            "sk-lone-ui",
            &[
                ("main.swift", "func ping() {}\n"),
                ("App.xcodeproj/project.pbxproj", "// xcode\n"),
            ],
        );
        let mut app = ReviewApp::new(None);
        let index = crate::symbols::index_repo(&dir);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "main.swift",
            "func ping() {}\n",
        );
        session.trust = TrustChoice::HostSwift;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Absent;
        // The previous run had a provider. A restart without one must
        // return to the original syntax snapshot even if no worker starts.
        let syntax = Arc::clone(&session.index);
        session.syntax_index = Some(Arc::clone(&syntax));
        session.index = Arc::new((*syntax).clone());
        app.session = Some(session);
        app.maybe_start_analysis();
        let session = app.session.as_ref().unwrap();
        assert!(Arc::ptr_eq(&syntax, &session.index));
        assert!(session.syntax_index.is_none());
        assert!(app.analysis_wait.is_none());
        assert!(
            !app.analysis_note.contains("sourcekit-lsp"),
            "{}",
            app.analysis_note
        );
    }
}
