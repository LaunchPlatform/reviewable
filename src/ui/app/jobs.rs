//! Background symbol index, rust-analyzer, CLI installer, and syntax highlight threads.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use crate::ui::Center;
use crate::ui::FileHighlights;
use crate::ui::HighlightDone;
use crate::ui::HighlightJob;
use crate::ui::HighlightWait;
use crate::ui::ScopeDone;
use crate::ui::ScopeJob;
use crate::ui::ScopeWait;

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
        crate::ui::GitReadKind::Pull => pull_then_reload(root, cancel, tx, notify),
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
    root: &std::path::Path,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<crate::ui::GitUpdate>,
    notify: &OnceLock<egui::Context>,
) -> crate::ui::GitFinish {
    report_git(tx, notify, "Downloading the upstream branch…");
    match crate::git::pull_upstream(root, cancel) {
        Ok(Some(report)) => crate::ui::GitFinish::Ready {
            root: root.to_path_buf(),
            message: report.summary,
            reload: report.reload,
        },
        Ok(None) => crate::ui::GitFinish::Cancelled,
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

pub(super) fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

pub(super) fn run_highlight(job: HighlightJob, cancel: &AtomicBool) -> Option<HighlightDone> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(lines) = job.file_lines {
        let text = join_lines(&lines);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let new_side = crate::highlight::highlight_source(&job.path, &text).map(Arc::new);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        return Some(HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_lines: Some(lines),
            new_side,
            old_side: None,
        });
    }
    let new_blob = crate::git::show_blob(&job.root, &job.review, &job.path);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let new_side = new_blob
        .filter(|_| !cancel.load(Ordering::Relaxed))
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text))
        .map(Arc::new);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_blob = crate::git::show_blob(&job.root, &old_rev, &job.path);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_side = old_blob
        .filter(|_| !cancel.load(Ordering::Relaxed))
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text))
        .map(Arc::new);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_lines: None,
        new_side,
        old_side,
    })
}

pub(super) fn run_scopes(job: ScopeJob, cancel: &AtomicBool) -> Option<ScopeDone> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(lines) = job.file_lines {
        let text = join_lines(&lines);
        let file = crate::scope_headers::scan_file_with(&job.path, &text, cancel)?;
        return Some(ScopeDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_lines: Some(lines),
            scopes: crate::scope_headers::SideScopes {
                file,
                ..crate::scope_headers::SideScopes::default()
            },
        });
    }
    let new_blob = crate::git::show_blob(&job.root, &job.review, &job.path);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let new_scopes = match new_blob.as_deref() {
        Some(text) => crate::scope_headers::scan_file_with(&job.path, text, cancel)?,
        None => Vec::new(),
    };
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_blob = crate::git::show_blob(&job.root, &old_rev, &job.path);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_scopes = match old_blob.as_deref() {
        Some(text) => crate::scope_headers::scan_file_with(&job.path, text, cancel)?,
        None => Vec::new(),
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(ScopeDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_lines: None,
        scopes: crate::scope_headers::SideScopes {
            new: new_scopes,
            old: old_scopes,
            ..crate::scope_headers::SideScopes::default()
        },
    })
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

fn format_analysis_progress(progress: crate::analysis::AnalysisProgress) -> (String, Option<f32>) {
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

fn format_search_progress(progress: crate::search::SearchProgress) -> (String, Option<f32>) {
    match progress.stage {
        crate::search::SearchStage::Collecting => ("Collecting files…".to_owned(), None),
        crate::search::SearchStage::Scanning => {
            let total = progress.total.unwrap_or(0);
            let detail = if total > 0 {
                let match_word = if progress.matches == 1 {
                    "match"
                } else {
                    "matches"
                };
                format!(
                    "{} / {total} files · {} {match_word}",
                    progress.scanned, progress.matches
                )
            } else {
                "Scanning files…".to_owned()
            };
            let fraction = if total > 0 {
                let ratio = crate::count_f32(progress.scanned) / crate::count_f32(total);
                Some(ratio.clamp(0.0, 1.0))
            } else {
                None
            };
            (detail, fraction)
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

struct AnalysisJob<'a> {
    root: &'a std::path::Path,
    start_rust: bool,
    start_swift: bool,
    rust_files: &'a [(String, String)],
    rust_queries: &'a [crate::symbols::AnalysisQuery],
    swift_files: &'a [(String, String)],
    swift_queries: &'a [crate::symbols::AnalysisQuery],
    cancel: &'a AtomicBool,
    tx: &'a mpsc::Sender<crate::ui::AnalysisUpdate>,
    notify: &'a Arc<OnceLock<egui::Context>>,
}

fn run_trusted_analysis(job: &AnalysisJob<'_>) -> crate::analysis::AnalysisOutcome {
    let mut links = Vec::new();
    let mut notes = Vec::new();
    if job.start_rust {
        match crate::analysis::index_with_rust_analyzer_with_progress(
            job.root,
            job.rust_files,
            job.rust_queries,
            job.cancel,
            |progress| {
                let _ = job.tx.send(crate::ui::AnalysisUpdate::Progress(progress));
                wake_ui(job.notify);
            },
        ) {
            crate::analysis::AnalysisOutcome::Ready(found) => links.extend(found),
            crate::analysis::AnalysisOutcome::ReadyNote { links: found, note } => {
                links.extend(found);
                notes.push(note);
            }
            crate::analysis::AnalysisOutcome::Cancelled => {
                return crate::analysis::AnalysisOutcome::Cancelled;
            }
            crate::analysis::AnalysisOutcome::Failed(message) => notes.push(message),
        }
    }
    if job.cancel.load(Ordering::Relaxed) {
        return crate::analysis::AnalysisOutcome::Cancelled;
    }
    if job.start_swift {
        match crate::sourcekit::index_with_sourcekit_with_progress(
            job.root,
            job.swift_files,
            job.swift_queries,
            job.cancel,
            |progress| {
                let _ = job.tx.send(crate::ui::AnalysisUpdate::Progress(progress));
                wake_ui(job.notify);
            },
        ) {
            crate::analysis::AnalysisOutcome::Ready(found) => links.extend(found),
            crate::analysis::AnalysisOutcome::ReadyNote { links: found, note } => {
                links.extend(found);
                notes.push(note);
            }
            crate::analysis::AnalysisOutcome::Cancelled => {
                return crate::analysis::AnalysisOutcome::Cancelled;
            }
            crate::analysis::AnalysisOutcome::Failed(message) => notes.push(message),
        }
    }
    if job.cancel.load(Ordering::Relaxed) {
        return crate::analysis::AnalysisOutcome::Cancelled;
    }
    if notes.is_empty() {
        crate::analysis::AnalysisOutcome::Ready(links)
    } else if links.is_empty() {
        crate::analysis::AnalysisOutcome::Failed(notes.join(" "))
    } else {
        crate::analysis::AnalysisOutcome::ReadyNote {
            links,
            note: notes.join(" "),
        }
    }
}

fn apply_semantic_links(app: &mut crate::ui::ReviewApp, links: Vec<crate::symbols::SemanticLink>) {
    if let Some(session) = &mut app.session {
        session.index.set_semantic(links);
        crate::ui::explain::refresh_call_paths(&mut session.explain, &session.index);
        crate::ui::explain::refresh_references(&mut session.explain, &session.index);
    }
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

    pub(super) fn cancel_global_search(&mut self) {
        self.search_debounce = None;
        if let Some(wait) = self.search_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.search_generation = self.search_generation.saturating_add(1);
    }

    /// Schedules a project search after a short debounce window while the user types.
    pub(super) fn schedule_global_search(&mut self) {
        self.cancel_global_search();
        if self.session.is_none() {
            return;
        }
        if self.global_search.query.is_empty() {
            self.global_search.clear_results();
            return;
        }
        self.search_debounce = Some(std::time::Instant::now() + super::SEARCH_DEBOUNCE);
        if let Some(ctx) = self.repaint_ctx.get() {
            ctx.request_repaint_after(super::SEARCH_DEBOUNCE);
        }
    }

    pub(super) fn start_global_search(&mut self) {
        self.search_debounce = None;
        if let Some(previous) = self.search_wait.take() {
            previous.cancel.store(true, Ordering::Relaxed);
        }
        self.search_generation = self.search_generation.saturating_add(1);
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        let query = self.global_search.search_query();
        if query.text.is_empty() {
            self.global_search.clear_results();
            return;
        }
        let generation = self.search_generation;
        let query_text = query.text.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-search".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let outcome = crate::search::search_project_with_progress(
                    &root,
                    &query,
                    &worker_cancel,
                    |progress| {
                        let _ = progress_tx.send(crate::ui::SearchUpdate::Progress(progress));
                        wake_ui(&progress_notify);
                    },
                );
                let final_msg = match outcome {
                    crate::search::SearchOutcome::Ready(results) => crate::ui::SearchUpdate::Done {
                        query: query_text,
                        results,
                    },
                    crate::search::SearchOutcome::Cancelled => crate::ui::SearchUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.search_wait = Some(crate::ui::SearchWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: "Collecting files…".to_owned(),
                    fraction: None,
                    cancel,
                    rx,
                });
            }
            Err(err) => {
                self.search_wait = None;
                self.error = Some(format!("Could not start project search: {err}"));
            }
        }
    }

    pub(super) fn poll_search(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.search_debounce {
            let now = std::time::Instant::now();
            if now >= deadline {
                self.search_debounce = None;
                self.start_global_search();
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(now));
            }
        }

        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.search_wait else {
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
                crate::ui::SearchUpdate::Progress(progress) => {
                    if let Some(wait) = &mut self.search_wait
                        && wait.generation == generation
                    {
                        let (detail, fraction) = format_search_progress(progress);
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::SearchUpdate::Done { query, results } => {
                    self.search_wait = None;
                    if generation == self.search_generation {
                        self.global_search.results = results;
                        self.global_search.searched_query = query;
                        self.global_search.collapsed.clear();
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::SearchUpdate::Cancelled => {
                    self.search_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.search_wait = None;
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.search_wait {
            let remaining = super::SEARCH_PROGRESS_DELAY.saturating_sub(wait.started_at.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
            }
        }
    }

    pub(super) fn cancel_open_repo(&mut self) {
        if let Some(wait) = self.open_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.open_generation = self.open_generation.saturating_add(1);
    }

    pub(super) fn start_open_repo(&mut self, path: std::path::PathBuf, kind: crate::ui::OpenKind) {
        self.cancel_git_read();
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
                let final_msg = match outcome {
                    super::session::LoadRepoOutcome::Ready(prepared) => {
                        crate::ui::OpenUpdate::Done(Ok(prepared))
                    }
                    super::session::LoadRepoOutcome::Error(err) => {
                        crate::ui::OpenUpdate::Done(Err(err))
                    }
                    super::session::LoadRepoOutcome::Cancelled => crate::ui::OpenUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.open_wait = Some(crate::ui::OpenWait {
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
                let final_msg = match outcome {
                    super::session::ViewLoadOutcome::Ready(prepared) => {
                        crate::ui::ViewUpdate::Done(Ok(prepared))
                    }
                    super::session::ViewLoadOutcome::Error(err) => {
                        crate::ui::ViewUpdate::Done(Err(err))
                    }
                    super::session::ViewLoadOutcome::Cancelled => crate::ui::ViewUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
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

    pub(super) fn choose_trust(&mut self, choice: crate::analysis::TrustChoice) {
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
        self.enqueue_trust_persist(root, choice, dir);
        match choice {
            crate::analysis::TrustChoice::Trusted => self.maybe_start_analysis(),
            crate::analysis::TrustChoice::Syntax | crate::analysis::TrustChoice::Ask => {
                self.cancel_analysis();
                if let Some(session) = &mut self.session {
                    session.index.clear_semantic();
                    super::super::explain::refresh_call_paths(&mut session.explain, &session.index);
                    super::super::explain::refresh_references(&mut session.explain, &session.index);
                }
                self.analysis_note.clear();
            }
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

    pub(super) fn cancel_index(&mut self) {
        if let Some(wait) = self.index_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.index_generation = self.index_generation.saturating_add(1);
    }

    pub(super) fn cancel_analysis(&mut self) {
        if let Some(wait) = self.analysis_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.analysis_generation = self.analysis_generation.saturating_add(1);
        self.analysis_note.clear();
    }

    pub(super) fn maybe_start_analysis(&mut self) {
        let ready = self.session.as_ref().is_some_and(|session| {
            session.trust == crate::analysis::TrustChoice::Trusted && session.index_ready
        });
        if !ready || self.analysis_wait.is_some() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let rust_queries = session.index.semantic_queries().to_vec();
        let rust_files = session.index.rust_sources();
        let swift_queries = session.index.swift_queries().to_vec();
        let swift_files = session.index.swift_sources();
        let start_rust = !rust_files.is_empty() || swift_files.is_empty();
        let start_swift = session.swift_build_description
            == crate::ui::trust::SwiftBuildDescription::Present
            && !swift_files.is_empty();
        if !start_rust && !start_swift {
            return;
        }
        let root = session.root.clone();
        if let Some(session) = &mut self.session {
            session.index.clear_semantic();
        }
        self.analysis_generation = self.analysis_generation.saturating_add(1);
        let generation = self.analysis_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let initial = if start_rust {
            "Finding rust-analyzer…"
        } else {
            "Finding sourcekit-lsp…"
        };
        initial.clone_into(&mut self.analysis_note);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-analysis".to_owned())
            .spawn(move || {
                let outcome = run_trusted_analysis(&AnalysisJob {
                    root: &root,
                    start_rust,
                    start_swift,
                    rust_files: &rust_files,
                    rust_queries: &rust_queries,
                    swift_files: &swift_files,
                    swift_queries: &swift_queries,
                    cancel: &worker_cancel,
                    tx: &tx,
                    notify: &notify,
                });
                let _ = tx.send(crate::ui::AnalysisUpdate::Done(outcome));
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.analysis_wait = Some(crate::ui::AnalysisWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: initial.to_owned(),
                    fraction: None,
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
            }
            Err(err) => {
                self.analysis_note = format!("Could not resolve names: {err}");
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

        for update in updates {
            match update {
                crate::ui::AnalysisUpdate::Progress(progress) => {
                    if let Some(wait) = &mut self.analysis_wait
                        && wait.generation == generation
                    {
                        let (detail, fraction) = format_analysis_progress(progress);
                        self.analysis_note.clone_from(&detail);
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::AnalysisUpdate::Done(outcome) => {
                    self.analysis_wait = None;
                    if generation != self.analysis_generation {
                        return;
                    }
                    match outcome {
                        crate::analysis::AnalysisOutcome::Ready(links) => {
                            apply_semantic_links(self, links);
                            self.analysis_note.clear();
                        }
                        crate::analysis::AnalysisOutcome::ReadyNote { links, note } => {
                            apply_semantic_links(self, links);
                            self.analysis_note = note;
                        }
                        crate::analysis::AnalysisOutcome::Cancelled => {
                            self.analysis_note.clear();
                        }
                        crate::analysis::AnalysisOutcome::Failed(message) => {
                            self.analysis_note = message;
                        }
                    }
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.analysis_wait = None;
            if generation == self.analysis_generation {
                "Name resolution stopped.".clone_into(&mut self.analysis_note);
            }
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.analysis_wait {
            self.schedule_progress_reveal(ctx, wait.started_at);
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
                crate::ui::IndexUpdate::Done(index) => {
                    self.index_wait = None;
                    if generation == self.index_generation && self.session.is_some() {
                        if let Some(session) = &mut self.session {
                            session.index = *index;
                            session.index_ready = true;
                        }
                        self.maybe_start_analysis();
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::IndexUpdate::Cancelled => {
                    self.index_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.index_wait = None;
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
                        if let Some(dialog) = &mut self.cli_dialog {
                            dialog.status = Some(done.status);
                            dialog.feedback = done.feedback;
                        }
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
            if generation == self.cli_generation
                && let Some(dialog) = &mut self.cli_dialog
            {
                dialog.feedback = Some(crate::ui::cli_install::CliFeedback::Error(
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

    pub(super) fn start_cli_job(&mut self, op: CliOp) {
        if self.cli_wait.is_some() {
            return;
        }
        self.cli_generation = self.cli_generation.saturating_add(1);
        let generation = self.cli_generation;
        let title = op.title();
        let detail = op.initial_detail();
        let known_dir = self.cli_added_path_dir.clone();
        let dialog = self.cli_dialog.get_or_insert(crate::ui::CliDialog {
            status: None,
            feedback: None,
        });
        if matches!(op, CliOp::Inspect) {
            dialog.feedback = None;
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
                if let Some(dialog) = &mut self.cli_dialog {
                    dialog.feedback = Some(crate::ui::cli_install::CliFeedback::Error(format!(
                        "Could not start CLI installer thread: {err}"
                    )));
                }
            }
        }
    }

    pub(super) fn cancel_git_read(&mut self) {
        if let Some(wait) = self.git_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.git_generation = self.git_generation.saturating_add(1);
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
        self.git_status = None;
        if let Some(previous) = self.git_wait.take() {
            previous.cancel.store(true, Ordering::Relaxed);
        }
        self.git_generation = self.git_generation.saturating_add(1);
        let generation = self.git_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-git".to_owned())
            .spawn(move || {
                let finish = run_git_read(&root, kind, &worker_cancel, &tx, &notify);
                let _ = tx.send(crate::ui::GitUpdate::Finished(finish));
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.git_wait = Some(crate::ui::GitWait {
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
                    self.open_input();
                }
            }
        }
    }

    pub(super) fn poll_highlight(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.highlight_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.highlight_wait = None;
                self.store_highlight(done);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.highlight_wait = None;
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

    pub(super) fn cancel_highlight(&mut self) {
        if let Some(wait) = self.highlight_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.highlight_generation = self.highlight_generation.saturating_add(1);
    }

    pub(super) fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let target_matches = match (&done.file_lines, &session.center) {
            (Some(expected_lines), Center::File { path, lines, .. }) => {
                path == &done.path && Arc::ptr_eq(lines, expected_lines)
            }
            (None, Center::Diff { path, .. }) => {
                path == &done.path
                    && session.diff_base == done.base
                    && session.diff_review == done.review
            }
            _ => false,
        };
        if !target_matches {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                new_side: done.new_side,
                old_side: done.old_side,
            });
        }
        self.sync_minimap();
    }

    pub(super) fn cancel_minimap(&mut self) {
        if let Some(wait) = self.minimap_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.minimap_generation = self.minimap_generation.saturating_add(1);
        self.minimap_source = None;
        self.minimap_cancelled_doc = None;
        if let Some(session) = &mut self.session {
            session.minimap = None;
        }
    }

    pub(super) fn cancel_minimap_by_user(&mut self) {
        if let Some(wait) = self.minimap_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.minimap_generation = self.minimap_generation.saturating_add(1);
        self.minimap_cancelled_doc = self
            .current_minimap_source()
            .or_else(|| self.minimap_source.clone());
    }

    fn current_minimap_source(&self) -> Option<crate::ui::MinimapSourceKey> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::None => None,
            Center::Diff { path, parsed, .. } => {
                if crate::diff::empty_diff_message(parsed).is_some() {
                    return None;
                }
                let layout = if self.paints_split() {
                    crate::diff::DiffLayout::Split
                } else {
                    crate::diff::DiffLayout::Unified
                };
                let (new_side, old_side) = session
                    .highlights
                    .as_ref()
                    .filter(|hl| hl.path == *path)
                    .map_or((None, None), |hl| {
                        (
                            hl.new_side.as_ref().map(Arc::clone),
                            hl.old_side.as_ref().map(Arc::clone),
                        )
                    });
                Some(crate::ui::MinimapSourceKey::Diff {
                    parsed: Arc::clone(parsed),
                    layout,
                    new_side,
                    old_side,
                })
            }
            Center::File { path, lines, .. } => {
                if lines.is_empty() {
                    return None;
                }
                let colored = session
                    .highlights
                    .as_ref()
                    .filter(|hl| hl.path == *path)
                    .and_then(|hl| hl.new_side.as_ref().map(Arc::clone));
                Some(crate::ui::MinimapSourceKey::File {
                    lines: Arc::clone(lines),
                    colored,
                })
            }
        }
    }

    pub(in crate::ui) fn sync_minimap(&mut self) {
        let Some(next) = self.current_minimap_source() else {
            self.cancel_minimap();
            return;
        };
        if self
            .minimap_cancelled_doc
            .as_ref()
            .is_some_and(|cancelled| cancelled.same_document(&next))
        {
            self.minimap_source = Some(next);
            return;
        }
        self.minimap_cancelled_doc = None;
        if self
            .minimap_source
            .as_ref()
            .is_some_and(|current| current.same_source(&next))
        {
            return;
        }
        let keep_existing = self
            .minimap_source
            .as_ref()
            .is_some_and(|current| current.same_body(&next));
        if !keep_existing && let Some(session) = &mut self.session {
            session.minimap = None;
        }
        self.minimap_source = Some(next.clone());
        self.start_minimap(next);
    }

    fn start_minimap(&mut self, source: crate::ui::MinimapSourceKey) {
        if let Some(previous) = self.minimap_wait.take() {
            previous.cancel.store(true, Ordering::Relaxed);
        }
        self.minimap_generation = self.minimap_generation.saturating_add(1);
        let generation = self.minimap_generation;
        let input = match source {
            crate::ui::MinimapSourceKey::Diff {
                parsed,
                layout,
                new_side,
                old_side,
            } => crate::ui::minimap::MinimapInput::Diff {
                parsed,
                layout,
                new_side,
                old_side,
            },
            crate::ui::MinimapSourceKey::File { lines, colored } => {
                crate::ui::minimap::MinimapInput::File { lines, colored }
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-minimap".to_owned())
            .spawn(move || {
                let started_at = std::time::Instant::now();
                let mut notified_slow = false;
                let progress_tx = tx.clone();
                let progress_notify = Arc::clone(&notify);
                let mut on_tick = || {
                    if !notified_slow && started_at.elapsed() >= super::MINIMAP_PROGRESS_DELAY {
                        notified_slow = true;
                        let _ = progress_tx.send(crate::ui::MinimapUpdate::Slow);
                        wake_ui(&progress_notify);
                    }
                };
                let msg = match crate::ui::minimap::build_minimap_with_tick(
                    generation,
                    &input,
                    &worker_cancel,
                    &mut on_tick,
                ) {
                    Some(data) => crate::ui::MinimapUpdate::Done(data),
                    None => crate::ui::MinimapUpdate::Cancelled,
                };
                let _ = tx.send(msg);
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.minimap_wait = Some(crate::ui::MinimapWait {
                    generation,
                    progress_visible: false,
                    cancel,
                    rx,
                });
            }
            Err(_) => {
                self.minimap_wait = None;
            }
        }
    }

    pub(in crate::ui) fn poll_minimap(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.minimap_wait else {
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

        let mut woke = false;
        for update in updates {
            match update {
                crate::ui::MinimapUpdate::Slow => {
                    if let Some(wait) = &mut self.minimap_wait
                        && wait.generation == generation
                    {
                        wait.progress_visible = true;
                        woke = true;
                    }
                }
                crate::ui::MinimapUpdate::Done(data) => {
                    self.minimap_wait = None;
                    if generation == self.minimap_generation
                        && let Some(session) = &mut self.session
                    {
                        session.minimap = Some(data);
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::MinimapUpdate::Cancelled => {
                    self.minimap_wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.minimap_wait = None;
            ctx.request_repaint();
            return;
        }

        if woke {
            ctx.request_repaint();
        }
    }

    pub(super) fn poll_scopes(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.scope_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.scope_wait = None;
                self.store_scopes(done);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.scope_wait = None;
            }
        }
    }

    pub(in crate::ui) fn stop_scope_scan(&mut self) {
        if let Some(wait) = self.scope_wait.take() {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.scope_generation = self.scope_generation.saturating_add(1);
        if let Some(session) = &mut self.session {
            session.scope_cache = None;
        }
    }

    pub(super) fn store_scopes(&mut self, done: ScopeDone) {
        if done.generation != self.scope_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let target_matches = match (&done.file_lines, &session.center) {
            (Some(expected_lines), Center::File { path, lines, .. }) => {
                path == &done.path && Arc::ptr_eq(lines, expected_lines)
            }
            (None, Center::Diff { path, .. }) => {
                path == &done.path
                    && session.diff_base == done.base
                    && session.diff_review == done.review
            }
            _ => false,
        };
        if !target_matches {
            return;
        }
        if let Some(session) = &mut self.session {
            session.scope_cache = Some(crate::ui::ScopeCache {
                path: done.path,
                scopes: done.scopes,
            });
        }
    }

    pub(super) fn start_scopes(&mut self) {
        self.stop_scope_scan();
        let Some(mut job) = self.prepare_scopes() else {
            return;
        };
        job.generation = self.scope_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-scopes".to_owned())
            .spawn(move || {
                if let Some(done) = run_scopes(job, &worker_cancel) {
                    let _ = tx.send(done);
                }
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.scope_wait = Some(ScopeWait { cancel, rx });
            }
            Err(err) => {
                self.scope_wait = None;
                self.error = Some(format!("Could not start scope scan: {err}"));
            }
        }
    }

    pub(super) fn prepare_scopes(&self) -> Option<ScopeJob> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::Diff { path, .. } => Some(ScopeJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.diff_base.clone(),
                review: session.diff_review.clone(),
                three_dot: session.three_dot,
                file_lines: None,
            }),
            Center::File { path, lines, .. } if !lines.is_empty() => Some(ScopeJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.diff_base.clone(),
                review: session.diff_review.clone(),
                three_dot: session.three_dot,
                file_lines: Some(Arc::clone(lines)),
            }),
            Center::None | Center::File { .. } => None,
        }
    }

    pub(super) fn start_highlight(&mut self) {
        self.cancel_highlight();
        self.start_scopes();
        let prepared = self.prepare_highlight();
        let Some(mut job) = prepared else {
            if let Some(session) = &mut self.session {
                session.highlights = None;
            }
            return;
        };
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        job.generation = self.highlight_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-highlight".to_owned())
            .spawn(move || {
                if let Some(done) = run_highlight(job, &worker_cancel) {
                    let _ = tx.send(done);
                }
                wake_ui(&notify);
            }) {
            Ok(_) => {
                self.highlight_wait = Some(HighlightWait { cancel, rx });
            }
            Err(err) => {
                self.highlight_wait = None;
                self.error = Some(format!("Could not start highlighting: {err}"));
            }
        }
    }

    pub(super) fn prepare_highlight(&self) -> Option<HighlightJob> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::Diff { path, .. } if crate::highlight::can_highlight(path) => {
                Some(HighlightJob {
                    generation: 0,
                    root: session.root.clone(),
                    path: path.clone(),
                    base: session.diff_base.clone(),
                    review: session.diff_review.clone(),
                    three_dot: session.three_dot,
                    file_lines: None,
                })
            }
            Center::File {
                path,
                lines,
                truncated,
                ..
            } if !truncated && crate::highlight::can_highlight(path) => Some(HighlightJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.diff_base.clone(),
                review: session.diff_review.clone(),
                three_dot: session.three_dot,
                file_lines: Some(Arc::clone(lines)),
            }),
            Center::None | Center::Diff { .. } | Center::File { .. } => None,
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
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::git::DiffRange;
    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::HighlightJob;
    use crate::ui::ScopeJob;

    use super::run_highlight;

    const BASE: &str = "fn shared() {}\n";
    const MAIN_TIP: &str = "fn shared() {}\nfn main_only() {}\nfn more() {}\n";
    const FEATURE: &str = "fn shared() {}\nfn feature() {}\n";

    fn job(root: &Path, range: DiffRange, file_lines: Option<Arc<[String]>>) -> HighlightJob {
        HighlightJob {
            generation: 7,
            root: root.to_path_buf(),
            path: "lib.rs".to_owned(),
            base: "main".to_owned(),
            review: "feature".to_owned(),
            three_dot: matches!(range, DiffRange::ThreeDot),
            file_lines,
        }
    }

    fn scope_job(root: &Path, range: DiffRange, file_lines: Option<Arc<[String]>>) -> ScopeJob {
        ScopeJob {
            generation: 7,
            root: root.to_path_buf(),
            path: "lib.rs".to_owned(),
            base: "main".to_owned(),
            review: "feature".to_owned(),
            three_dot: matches!(range, DiffRange::ThreeDot),
            file_lines,
        }
    }

    /// `main` moved on after `feature` branched, so the merge base and the tip of `main` differ.
    fn diverged() -> TempDir {
        let temp = TempDir::with_files("jobs", &[("lib.rs", BASE)]);
        git(&temp, &["init", "-q", "-b", "main"]);
        git(&temp, &["config", "user.email", "test@example.com"]);
        git(&temp, &["config", "user.name", "Test"]);
        git(&temp, &["add", "."]);
        git(&temp, &["commit", "-qm", "base"]);
        git(&temp, &["switch", "-qc", "feature"]);
        temp.write("lib.rs", FEATURE);
        git(&temp, &["commit", "-qam", "feature"]);
        git(&temp, &["switch", "-q", "main"]);
        temp.write("lib.rs", MAIN_TIP);
        git(&temp, &["commit", "-qam", "main"]);
        temp
    }

    #[test]
    fn a_three_dot_diff_colors_the_old_side_from_the_merge_base() {
        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let highlight = |text| crate::highlight::highlight_source("lib.rs", text);
        let done = run_highlight(job(&temp, DiffRange::ThreeDot, None), &cancel)
            .expect("un-cancelled highlight completes");
        assert_eq!(done.generation, 7);
        assert!(done.file_lines.is_none());
        assert_eq!(done.new_side.as_deref(), highlight(FEATURE).as_ref());
        assert_eq!(done.old_side.as_deref(), highlight(BASE).as_ref());
        let two_dot = run_highlight(job(&temp, DiffRange::TwoDot, None), &cancel)
            .expect("un-cancelled highlight completes");
        assert_eq!(two_dot.old_side.as_deref(), highlight(MAIN_TIP).as_ref());
    }

    #[test]
    fn a_plain_file_is_colored_from_the_loaded_lines_alone() {
        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let lines: Arc<[String]> = Arc::from(["fn unsaved() {}".to_owned()]);
        let done = run_highlight(
            job(&temp, DiffRange::ThreeDot, Some(Arc::clone(&lines))),
            &cancel,
        )
        .expect("un-cancelled highlight completes");
        assert!(done.old_side.is_none());
        assert!(
            done.file_lines
                .as_ref()
                .is_some_and(|returned| Arc::ptr_eq(returned, &lines))
        );
        assert_eq!(
            done.new_side.as_deref(),
            crate::highlight::highlight_source("lib.rs", "fn unsaved() {}").as_ref()
        );
    }

    #[test]
    fn a_scope_scan_is_not_gated_on_highlighting() {
        use crate::symbols::SymbolIndex;
        use crate::ui::Center;
        use crate::ui::ReviewApp;

        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let done = super::run_scopes(scope_job(&temp, DiffRange::ThreeDot, None), &cancel)
            .expect("un-cancelled scope scan completes");
        assert!(
            done.scopes
                .new
                .iter()
                .any(|scope| scope.label.contains("fn feature"))
        );
        assert!(
            done.scopes
                .old
                .iter()
                .any(|scope| scope.label.contains("fn shared"))
        );
        assert!(
            done.scopes
                .old
                .iter()
                .all(|scope| !scope.label.contains("fn feature"))
        );

        let lines: Arc<[String]> = Arc::from([
            "namespace company {".to_owned(),
            "void draw() {".to_owned(),
            "  int n = 1;".to_owned(),
            "}".to_owned(),
            "}".to_owned(),
        ]);
        let mut cpp = scope_job(&temp, DiffRange::ThreeDot, Some(Arc::clone(&lines)));
        cpp.path = "widget.cpp".to_owned();
        let scanned = super::run_scopes(cpp, &cancel).expect("cpp scopes");
        assert!(
            scanned
                .scopes
                .file
                .iter()
                .any(|scope| scope.label.contains("void draw")),
            "a language without a highlight query still gets pins, got {:?}",
            scanned.scopes.file
        );

        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            temp.to_path_buf(),
            SymbolIndex::default(),
            "widget.cpp",
            "void draw() {}\n",
        ));
        let session = app.session.as_mut().expect("session");
        session.center = Center::file(
            "widget.cpp".to_owned(),
            lines,
            crate::ui::FileExtent::Truncated,
        );
        assert!(
            app.prepare_highlight().is_none(),
            "truncated C++ is not highlighted"
        );
        let queued = app
            .prepare_scopes()
            .expect("truncated text still queues a scan");
        assert!(queued.file_lines.is_some());
        assert_eq!(queued.path, "widget.cpp");
    }

    #[test]
    fn cancelled_highlight_returns_none() {
        let temp = diverged();
        let cancel = AtomicBool::new(true);
        let lines: Arc<[String]> = Arc::from(["fn unsaved() {}".to_owned()]);
        assert!(run_highlight(job(&temp, DiffRange::ThreeDot, Some(lines)), &cancel).is_none());
        assert!(run_highlight(job(&temp, DiffRange::ThreeDot, None), &cancel).is_none());
    }

    #[test]
    fn joined_lines_have_no_trailing_newline() {
        let lines = ["a".to_owned(), String::new(), "c".to_owned()];
        assert_eq!(super::join_lines(&lines), "a\n\nc");
        assert_eq!(super::join_lines(&[]), "");
    }

    #[test]
    fn store_highlight_matches_arc_identity_and_drops_stale_generations() {
        use crate::symbols::SymbolIndex;
        use crate::ui::Center;
        use crate::ui::HighlightDone;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files("hl-match", &[("src/lib.rs", "fn a() {}\n")]);
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        ));
        let lines_v1 = match &app.session.as_ref().expect("session").center {
            Center::File { lines, .. } => Arc::clone(lines),
            _ => panic!("expected file center"),
        };
        app.highlight_generation = 4;
        let highlighted =
            crate::highlight::highlight_source("src/lib.rs", "fn a() {}").map(Arc::new);

        // Stale generation is dropped even if path and lines match.
        app.store_highlight(HighlightDone {
            generation: 3,
            path: "src/lib.rs".to_owned(),
            base: String::new(),
            review: String::new(),
            file_lines: Some(Arc::clone(&lines_v1)),
            new_side: highlighted.as_ref().map(Arc::clone),
            old_side: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_none(),
            "stale highlight generation must be dropped"
        );

        // Matching generation and Arc identity stores the highlight without re-hashing.
        app.store_highlight(HighlightDone {
            generation: 4,
            path: "src/lib.rs".to_owned(),
            base: String::new(),
            review: String::new(),
            file_lines: Some(Arc::clone(&lines_v1)),
            new_side: highlighted.as_ref().map(Arc::clone),
            old_side: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_some(),
            "matching highlight generation and Arc<[String]> must be stored"
        );

        // Replacing Center::File with a fresh Arc (same path/content) rejects the old Arc.
        let session = app.session.as_mut().expect("session");
        session.highlights = None;
        session.center = Center::file(
            "src/lib.rs".to_owned(),
            Arc::from(["fn a() {}".to_owned()]),
            crate::ui::FileExtent::Full,
        );
        app.store_highlight(HighlightDone {
            generation: 4,
            path: "src/lib.rs".to_owned(),
            base: String::new(),
            review: String::new(),
            file_lines: Some(lines_v1),
            new_side: highlighted,
            old_side: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_none(),
            "mismatched Arc<[String]> identity must be dropped"
        );
    }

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
        use crate::ui::CliDialog;
        use crate::ui::CliJobDone;
        use crate::ui::CliPathDirUpdate;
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
        app.cli_dialog = Some(CliDialog {
            status: Some(Ok(original_status.clone())),
            feedback: Some(original_feedback.clone()),
        });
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
        let dialog = app.cli_dialog.as_ref().expect("dialog");
        assert_eq!(dialog.status, Some(Ok(original_status.clone())));
        assert_eq!(dialog.feedback, Some(original_feedback.clone()));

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
        let dialog = app.cli_dialog.as_ref().expect("dialog");
        assert_eq!(dialog.status, Some(Ok(original_status)));
        assert_eq!(dialog.feedback, Some(original_feedback));
    }

    #[test]
    fn poll_analysis_drops_stale_generation_and_cancel_preserves_trust() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::analysis::AnalysisOutcome;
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
        session.trust = TrustChoice::Trusted;
        app.session = Some(session);

        // Stale analysis generation is ignored.
        app.analysis_generation = 4;
        let (tx, rx) = mpsc::channel();
        app.analysis_wait = Some(AnalysisWait {
            generation: 3,
            started_at: std::time::Instant::now(),
            detail: "Loading workspace…".to_owned(),
            fraction: None,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(AnalysisUpdate::Done(AnalysisOutcome::Failed(
            "stale failure".to_owned(),
        )))
        .unwrap();
        app.poll_analysis(&ctx);
        assert!(app.analysis_wait.is_none());
        assert!(
            app.analysis_note.is_empty(),
            "stale analysis error must not overwrite analysis_note"
        );

        // Non-destructive cancel stops worker, clears progress, and preserves TrustChoice::Trusted.
        let (_tx2, rx2) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.analysis_wait = Some(AnalysisWait {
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
            TrustChoice::Trusted,
            "cancelling in-flight analysis must not forcibly demote TrustChoice to Syntax"
        );
    }

    #[test]
    fn poll_minimap_delivers_async_result_drops_stale_and_switches_single_to_split() {
        use std::sync::mpsc;
        use std::time::Duration;
        use std::time::Instant;

        use crate::symbols::SymbolIndex;
        use crate::ui::Center;
        use crate::ui::DiffMode;
        use crate::ui::MinimapUpdate;
        use crate::ui::MinimapWait;
        use crate::ui::ReviewApp;
        use crate::ui::minimap::MinimapMode;

        let dir = TempDir::with_files("mm-async", &[("src/lib.rs", "fn a() {}\n")]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        );
        let diff = "@@ -1,3 +1,3 @@\n fn keep() {}\n-let old = 1;\n+let new = 2;\n";
        session.center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.session = Some(session);

        // Unified mode spawns an async worker and delivers a 1-bar mini-map.
        app.diff_mode = DiffMode::Unified;
        app.sync_minimap();
        assert!(app.minimap_wait.is_some());
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.minimap_wait.is_some() && Instant::now() < deadline {
            app.poll_minimap(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let unified_mm = app
            .session
            .as_ref()
            .and_then(|s| s.minimap.as_ref())
            .expect("unified minimap completed");
        assert_eq!(unified_mm.mode, MinimapMode::Single);
        assert_eq!(unified_mm.bars.len(), 1);
        let unified_rev = unified_mm.revision;

        // Stale generation is ignored.
        app.minimap_generation = unified_rev + 10;
        let (tx, rx) = mpsc::channel();
        app.minimap_wait = Some(MinimapWait {
            generation: unified_rev + 9,
            progress_visible: false,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(MinimapUpdate::Done(unified_mm.clone())).unwrap();
        app.poll_minimap(&ctx);
        assert!(app.minimap_wait.is_none());
        assert_eq!(
            app.session
                .as_ref()
                .and_then(|s| s.minimap.as_ref())
                .map(|m| m.revision),
            Some(unified_rev),
            "stale minimap generation must be dropped"
        );

        // Switching to Split mode keeps the unified bitmap until the two-bar map arrives.
        app.diff_mode = DiffMode::Split;
        app.sync_minimap();
        assert!(app.minimap_wait.is_some());
        let held = app
            .session
            .as_ref()
            .and_then(|session| session.minimap.as_ref());
        assert_eq!(held.map(|map| map.mode), Some(MinimapMode::Single));
        assert_eq!(held.map(|map| map.revision), Some(unified_rev));
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.minimap_wait.is_some() && Instant::now() < deadline {
            app.poll_minimap(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let split_mm = app
            .session
            .as_ref()
            .and_then(|s| s.minimap.as_ref())
            .expect("split minimap completed");
        assert_eq!(split_mm.mode, MinimapMode::Split);
        assert_eq!(split_mm.bars.len(), 2);
    }

    #[test]
    fn manual_minimap_cancel_survives_late_highlights_until_layout_changes() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::symbols::SymbolIndex;
        use crate::ui::Center;
        use crate::ui::DiffMode;
        use crate::ui::MinimapWait;
        use crate::ui::ReviewApp;

        let dir = TempDir::with_files("mm-cancel", &[("src/lib.rs", "fn a() {}\n")]);
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        );
        let diff = "@@ -1,3 +1,3 @@\n fn keep() {}\n-let old = 1;\n+let new = 2;\n";
        session.center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.session = Some(session);
        app.diff_mode = DiffMode::Split;

        let (_tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.minimap_wait = Some(MinimapWait {
            generation: app.minimap_generation,
            progress_visible: false,
            cancel: Arc::clone(&cancel_flag),
            rx,
        });
        app.cancel_minimap_by_user();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.minimap_wait.is_none());
        app.sync_minimap();
        assert!(
            app.minimap_wait.is_none(),
            "manual cancel must not immediately respawn for the same unchanged source"
        );

        // Late-arriving syntax highlighting for the same document must not override a manual cancel.
        let hl = crate::highlight::highlight_source("src/lib.rs", "fn keep() {}\nlet new = 2;\n")
            .map(Arc::new);
        if let Some(session) = &mut app.session {
            session.highlights = Some(crate::ui::FileHighlights {
                path: "src/lib.rs".to_owned(),
                new_side: hl,
                old_side: None,
            });
        }
        app.sync_minimap();
        assert!(
            app.minimap_wait.is_none(),
            "late syntax highlighting must not respawn a user-cancelled mini-map on the same document"
        );

        // Switching layout clears the manual cancel marker and builds the new layout's mini-map.
        app.diff_mode = DiffMode::Unified;
        app.sync_minimap();
        assert!(
            app.minimap_wait.is_some(),
            "switching diff layout must clear manual cancel and spawn a fresh mini-map"
        );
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
            generation: 7,
            started_at: Instant::now(),
            title: "Fetching",
            detail: "Downloading remote branch tips…".to_owned(),
            cancel: Arc::clone(&cancel_flag),
            rx,
        });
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
        session.trust = TrustChoice::Trusted;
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
        session.trust = TrustChoice::Trusted;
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
            TrustChoice::Trusted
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
        session.trust = TrustChoice::Trusted;
        session.index_ready = true;
        session.swift_build_description = crate::ui::trust::SwiftBuildDescription::Absent;
        app.session = Some(session);
        app.maybe_start_analysis();
        assert!(app.analysis_wait.is_none());
        assert!(
            !app.analysis_note.contains("sourcekit-lsp"),
            "{}",
            app.analysis_note
        );
    }
}
