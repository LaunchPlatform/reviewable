//! Background symbol index and syntax highlight threads.

use std::sync::mpsc;
use std::time::Duration;

use crate::ui::Center;
use crate::ui::FileHighlights;
use crate::ui::HighlightDone;
use crate::ui::HighlightJob;
use crate::ui::HighlightWait;

#[derive(Clone, Copy)]
pub(super) enum CliOp {
    Inspect,
    Install,
    Uninstall,
}

impl CliOp {
    fn busy_label(self) -> &'static str {
        match self {
            Self::Inspect => "Checking 'revw' status…",
            Self::Install => "Installing 'revw'…",
            Self::Uninstall => "Removing 'revw'…",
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

fn run_cli_op(op: CliOp, known_on_path_dir: Option<std::path::PathBuf>) -> crate::ui::CliJobDone {
    match op {
        CliOp::Inspect => {
            let status = crate::cli::inspect()
                .map(|mut status| {
                    apply_known_path_dir(&mut status, known_on_path_dir.as_deref());
                    status
                })
                .map_err(|err| err.to_string());
            crate::ui::CliJobDone {
                status,
                feedback: None,
                path_dir_update: crate::ui::CliPathDirUpdate::Keep,
            }
        }
        CliOp::Install => {
            let mut path_dir_update = crate::ui::CliPathDirUpdate::Keep;
            let mut effective_dir = known_on_path_dir;
            let feedback = match crate::cli::install() {
                Ok(outcome) => {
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
                Err(err) => crate::ui::cli_install::CliFeedback::Error(err.to_string()),
            };
            let status = crate::cli::inspect()
                .map(|mut status| {
                    apply_known_path_dir(&mut status, effective_dir.as_deref());
                    status
                })
                .map_err(|err| err.to_string());
            crate::ui::CliJobDone {
                status,
                feedback: Some(feedback),
                path_dir_update,
            }
        }
        CliOp::Uninstall => {
            let mut path_dir_update = crate::ui::CliPathDirUpdate::Keep;
            let mut effective_dir = known_on_path_dir;
            let feedback = match crate::cli::uninstall() {
                Ok(removed) => {
                    path_dir_update = crate::ui::CliPathDirUpdate::Cleared;
                    effective_dir = None;
                    crate::ui::cli_install::CliFeedback::Success(format!(
                        "Removed '{}' from {}.",
                        crate::cli::COMMAND_NAME,
                        removed.display()
                    ))
                }
                Err(err) => crate::ui::cli_install::CliFeedback::Error(err.to_string()),
            };
            let status = crate::cli::inspect()
                .map(|mut status| {
                    apply_known_path_dir(&mut status, effective_dir.as_deref());
                    status
                })
                .map_err(|err| err.to_string());
            crate::ui::CliJobDone {
                status,
                feedback: Some(feedback),
                path_dir_update,
            }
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

pub(super) fn content_hash(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hash;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn run_highlight(job: HighlightJob) -> HighlightDone {
    if let Some(text) = &job.file_text {
        let file_hash = content_hash(text);
        let new_side = crate::highlight::highlight_source(&job.path, text);
        return HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_hash: Some(file_hash),
            new_side,
            old_side: None,
        };
    }
    let new_side = crate::git::show_blob(&job.root, &job.review, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    let old_side = crate::git::show_blob(&job.root, &old_rev, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_hash: None,
        new_side,
        old_side,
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
        if let Some(ctx) = current.notify {
            ctx.request_repaint();
        }
    }
}

impl crate::ui::ReviewApp {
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
        if let Some(ctx) = &self.repaint_ctx {
            ctx.request_repaint_after(super::SEARCH_DEBOUNCE);
        }
    }

    pub(super) fn start_global_search(&mut self) {
        self.search_debounce = None;
        if let Some(previous) = self.search_wait.take() {
            previous
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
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
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = self.repaint_ctx.clone();
        match std::thread::Builder::new()
            .name("reviewable-search".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = notify.clone();
                let outcome = crate::search::search_project_with_progress(
                    &root,
                    &query,
                    &worker_cancel,
                    |progress| {
                        let _ = progress_tx.send(crate::ui::SearchUpdate::Progress(progress));
                        if let Some(ctx) = &progress_notify {
                            ctx.request_repaint();
                        }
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
                if let Some(ctx) = notify {
                    ctx.request_repaint();
                }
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
            let delay = if remaining.is_zero() {
                Duration::from_millis(40)
            } else {
                remaining.min(Duration::from_millis(40))
            };
            ctx.request_repaint_after(delay);
        }
    }

    pub(super) fn cancel_open_repo(&mut self) {
        if let Some(wait) = self.open_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.open_generation = self.open_generation.saturating_add(1);
    }

    pub(super) fn start_open_repo(&mut self, path: std::path::PathBuf, kind: crate::ui::OpenKind) {
        if let Some(previous) = self.open_wait.take() {
            previous
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.open_generation = self.open_generation.saturating_add(1);
        let generation = self.open_generation;
        let title = open_progress_title(&path);
        self.close_picker();
        self.error = None;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = self.repaint_ctx.clone();
        match std::thread::Builder::new()
            .name("reviewable-open".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = notify.clone();
                let outcome = super::session::load_repo_bundle_with_progress(
                    &path,
                    kind,
                    &worker_cancel,
                    |stage, fraction| {
                        let _ =
                            progress_tx.send(crate::ui::OpenUpdate::Progress { stage, fraction });
                        if let Some(ctx) = &progress_notify {
                            ctx.request_repaint();
                        }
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
                if let Some(ctx) = notify {
                    ctx.request_repaint();
                }
            }) {
            Ok(_) => {
                self.open_wait = Some(crate::ui::OpenWait {
                    generation,
                    title,
                    stage: "Starting…",
                    fraction: Some(0.05),
                    cancel,
                    rx,
                });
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

        if self.open_wait.is_some() {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }

    pub(super) fn start_hover_probe(&mut self, path: std::path::PathBuf) {
        self.hover_probe_generation = self.hover_probe_generation.saturating_add(1);
        let generation = self.hover_probe_generation;
        let probe_path = path.clone();
        let (tx, rx) = mpsc::channel();
        let notify = self.repaint_ctx.clone();
        match std::thread::Builder::new()
            .name("reviewable-drop-probe".to_owned())
            .spawn(move || {
                let is_dir = probe_path.is_dir();
                let _ = tx.send(is_dir);
                if let Some(ctx) = notify {
                    ctx.request_repaint();
                }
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
            (_, Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(20));
            }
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
        let notify = self.repaint_ctx.clone();
        match std::thread::Builder::new()
            .name("reviewable-picker".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = notify.clone();
                let outcome = super::picker::load_folder_listing_with_progress(
                    &target,
                    &worker_cancel,
                    |detail| {
                        let _ = progress_tx.send(crate::ui::PickerUpdate::Progress(detail));
                        if let Some(ctx) = &progress_notify {
                            ctx.request_repaint();
                        }
                    },
                );
                let final_msg = match outcome {
                    super::picker::PickerOutcome::Ready(browse) => {
                        crate::ui::PickerUpdate::Done(browse)
                    }
                    super::picker::PickerOutcome::Cancelled => crate::ui::PickerUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                if let Some(ctx) = notify {
                    ctx.request_repaint();
                }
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
            return;
        }

        if self.picker_wait.is_some() {
            ctx.request_repaint_after(Duration::from_millis(40));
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
        let notify = self.repaint_ctx.clone();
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
        if self.trust_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }

    pub(super) fn cancel_analysis(&mut self) {
        if let Some(flag) = self.analysis_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.analysis_wait = None;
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
        let queries = session.index.semantic_queries().to_vec();
        let files = session.index.rust_sources();
        let root = session.root.clone();
        let generation = self.generation;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.analysis_cancel = Some(std::sync::Arc::clone(&cancel));
        "Resolving names…".clone_into(&mut self.analysis_note);
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-rust-analyzer".to_owned())
            .spawn(move || {
                let outcome =
                    crate::analysis::index_with_rust_analyzer(&root, &files, &queries, &cancel);
                let _ = tx.send(outcome);
            }) {
            Ok(_) => {
                self.analysis_wait = Some(crate::ui::AnalysisWait { generation, rx });
            }
            Err(err) => {
                self.analysis_note = format!("Could not resolve names: {err}");
            }
        }
    }

    pub(super) fn poll_analysis(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.analysis_wait else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok(outcome)) => {
                self.analysis_wait = None;
                if generation != self.generation {
                    self.analysis_note.clear();
                    return;
                }
                match outcome {
                    crate::analysis::AnalysisOutcome::Ready(links) => {
                        if let Some(session) = &mut self.session {
                            session.index.set_semantic(links);
                        }
                        self.analysis_note.clear();
                    }
                    crate::analysis::AnalysisOutcome::Failed(message) => {
                        self.analysis_note = message;
                    }
                }
            }
            (_, Err(std::sync::mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            (_, Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.analysis_wait = None;
                "Name resolution stopped.".clone_into(&mut self.analysis_note);
            }
        }
    }

    pub(super) fn poll_index(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.index_wait else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok((ticket, index))) => {
                self.index_wait = None;
                if ticket == generation && self.session.is_some() {
                    if let Some(session) = &mut self.session {
                        session.index = index;
                        session.index_ready = true;
                    }
                    self.maybe_start_analysis();
                }
            }
            (_, Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            (_, Err(mpsc::TryRecvError::Disconnected)) => {
                self.index_wait = None;
            }
        }
    }

    pub(super) fn poll_cli(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.cli_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.cli_wait = None;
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
                    dialog.busy = None;
                }
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.cli_wait = None;
                if let Some(dialog) = &mut self.cli_dialog {
                    dialog.busy = None;
                    dialog.feedback = Some(crate::ui::cli_install::CliFeedback::Error(
                        "CLI installer worker stopped unexpectedly.".to_owned(),
                    ));
                }
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn start_cli_job(&mut self, op: CliOp) {
        if self.cli_wait.is_some() {
            return;
        }
        let busy_label = op.busy_label();
        let known_dir = self.cli_added_path_dir.clone();
        let dialog = self.cli_dialog.get_or_insert(crate::ui::CliDialog {
            status: None,
            feedback: None,
            busy: None,
        });
        dialog.busy = Some(busy_label);
        if matches!(op, CliOp::Inspect) {
            dialog.feedback = None;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-cli".to_owned())
            .spawn(move || {
                let _ = tx.send(run_cli_op(op, known_dir));
            }) {
            Ok(_) => {
                self.cli_wait = Some(crate::ui::CliWait { busy_label, rx });
            }
            Err(err) => {
                if let Some(dialog) = &mut self.cli_dialog {
                    dialog.busy = None;
                    dialog.feedback = Some(crate::ui::cli_install::CliFeedback::Error(format!(
                        "Could not start CLI installer thread: {err}"
                    )));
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
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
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
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(session) = &mut self.session {
                    session.history.tail = crate::ui::commits::HistoryTail::Complete;
                    session.history.stream = None;
                }
            }
        }
    }

    pub(super) fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let path_matches = match &session.center {
            Center::Diff { path, .. } | Center::File { path, .. } => path == &done.path,
            Center::None => false,
        };
        if !path_matches || session.diff_base != done.base || session.diff_review != done.review {
            return;
        }
        if let Some(expected) = done.file_hash
            && let Center::File { lines, .. } = &session.center
            && content_hash(&join_lines(lines)) != expected
        {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                new_side: done.new_side,
                old_side: done.old_side,
            });
        }
    }

    pub(super) fn start_highlight(&mut self) {
        let prepared = self.prepare_highlight();
        let Some(mut job) = prepared else {
            if let Some(session) = &mut self.session {
                session.highlights = None;
            }
            self.highlight_wait = None;
            return;
        };
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        self.highlight_generation = self.highlight_generation.saturating_add(1);
        job.generation = self.highlight_generation;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-highlight".to_owned())
            .spawn(move || {
                let _ = tx.send(run_highlight(job));
            }) {
            Ok(_) => {
                self.highlight_wait = Some(HighlightWait { rx });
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
                    file_text: None,
                })
            }
            Center::File {
                path,
                lines,
                truncated,
            } if !truncated && crate::highlight::can_highlight(path) => Some(HighlightJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.diff_base.clone(),
                review: session.diff_review.clone(),
                three_dot: session.three_dot,
                file_text: Some(join_lines(lines)),
            }),
            Center::None | Center::Diff { .. } | Center::File { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::git::DiffRange;
    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::HighlightJob;

    use super::run_highlight;

    const BASE: &str = "fn shared() {}\n";
    const MAIN_TIP: &str = "fn shared() {}\nfn main_only() {}\nfn more() {}\n";
    const FEATURE: &str = "fn shared() {}\nfn feature() {}\n";

    fn job(root: &Path, range: DiffRange, file_text: Option<String>) -> HighlightJob {
        HighlightJob {
            generation: 7,
            root: root.to_path_buf(),
            path: "lib.rs".to_owned(),
            base: "main".to_owned(),
            review: "feature".to_owned(),
            three_dot: matches!(range, DiffRange::ThreeDot),
            file_text,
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
        let highlight = |text| crate::highlight::highlight_source("lib.rs", text);
        let done = run_highlight(job(&temp, DiffRange::ThreeDot, None));
        assert_eq!(done.generation, 7);
        assert_eq!(done.file_hash, None);
        assert_eq!(done.new_side, highlight(FEATURE));
        assert_eq!(done.old_side, highlight(BASE));
        let two_dot = run_highlight(job(&temp, DiffRange::TwoDot, None));
        assert_eq!(two_dot.old_side, highlight(MAIN_TIP));
    }

    #[test]
    fn a_plain_file_is_colored_from_the_loaded_text_alone() {
        let temp = diverged();
        let text = "fn unsaved() {}\n".to_owned();
        let done = run_highlight(job(&temp, DiffRange::ThreeDot, Some(text.clone())));
        assert_eq!(done.old_side, None);
        assert_eq!(done.file_hash, Some(super::content_hash(&text)));
        assert_eq!(
            done.new_side,
            crate::highlight::highlight_source("lib.rs", &text)
        );
    }

    #[test]
    fn joined_lines_have_no_trailing_newline() {
        let lines = ["a".to_owned(), String::new(), "c".to_owned()];
        assert_eq!(super::join_lines(&lines), "a\n\nc");
        assert_eq!(super::join_lines(&[]), "");
    }
}
