//! Project search input, background work and publication of matching results.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use super::jobs::wake_ui;
use crate::ui::tabs::JumpSource;
use crate::ui::tabs::TabTarget;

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

impl crate::ui::ProjectSearchState {
    fn cancel(&mut self) {
        self.debounce = None;
        if let Some(wait) = self.wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.generation = self.generation.saturating_add(1);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        let generation = {
            let Some(wait) = &self.wait else {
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
                    if let Some(wait) = &mut self.wait
                        && wait.generation == generation
                    {
                        let (detail, fraction) = format_search_progress(progress);
                        wait.detail = detail;
                        wait.fraction = fraction;
                    }
                }
                crate::ui::SearchUpdate::Done { query, results } => {
                    self.wait = None;
                    if generation == self.generation {
                        if self.searched_query != query {
                            self.active_hit = None;
                        }
                        self.results = results;
                        self.searched_query = query;
                        self.collapsed.clear();
                    }
                    ctx.request_repaint();
                    return;
                }
                crate::ui::SearchUpdate::Cancelled => {
                    self.wait = None;
                    ctx.request_repaint();
                    return;
                }
            }
        }

        if disconnected {
            self.wait = None;
            ctx.request_repaint();
            return;
        }

        if let Some(wait) = &self.wait {
            let remaining = super::SEARCH_PROGRESS_DELAY.saturating_sub(wait.started_at.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
            }
        }
    }
}

impl crate::ui::ReviewApp {
    pub(super) fn in_review(&self) -> bool {
        matches!(
            self.internal_page(),
            Some(crate::shell::InternalPage::PullRequest(_))
        )
    }

    pub(super) fn apply_project_search(&mut self, action: crate::ui::ProjectSearchCmd) {
        match action {
            crate::ui::ProjectSearchCmd::QueryChanged(query) => {
                self.project_search.query = query;
                if self.project_search.query.is_empty() {
                    self.cancel_project_search();
                    self.project_search.clear_results();
                } else {
                    self.schedule_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::ToggleCase => {
                self.project_search.case = self.project_search.case.toggled();
                if !self.project_search.query.is_empty() {
                    self.start_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::ToggleWord => {
                self.project_search.word = self.project_search.word.toggled();
                if !self.project_search.query.is_empty() {
                    self.start_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::ToggleFilters => {
                self.project_search.filters = self.project_search.filters.toggled();
            }
            crate::ui::ProjectSearchCmd::IncludeChanged(include) => {
                self.project_search.include = include;
                if !self.project_search.query.is_empty() {
                    self.schedule_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::ExcludeChanged(exclude) => {
                self.project_search.exclude = exclude;
                if !self.project_search.query.is_empty() {
                    self.schedule_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::Submit => {
                if !self.project_search.query.is_empty() {
                    self.start_project_search();
                }
            }
            crate::ui::ProjectSearchCmd::Clear => {
                self.cancel_project_search();
                self.project_search.query.clear();
                self.project_search.clear_results();
                self.project_search.focus = crate::ui::project_search::FocusRequest::Query;
            }
            crate::ui::ProjectSearchCmd::Cancel => {
                self.cancel_project_search();
            }
            crate::ui::ProjectSearchCmd::ToggleFileCollapsed(path) => {
                if !self.project_search.collapsed.remove(&path) {
                    self.project_search.collapsed.insert(path);
                }
            }
            crate::ui::ProjectSearchCmd::CollapseAll => {
                for file in &self.project_search.results.files {
                    self.project_search.collapsed.insert(file.path.clone());
                }
            }
            crate::ui::ProjectSearchCmd::ExpandAll => {
                self.project_search.collapsed.clear();
            }
            crate::ui::ProjectSearchCmd::OpenHit {
                path,
                line,
                start,
                end,
                new_tab,
            } => {
                self.project_search.active_hit = Some(crate::ui::ActiveSearchHit {
                    path: path.clone(),
                    line,
                    start,
                });
                if self.in_review() {
                    self.apply(crate::ui::Cmd::PullRequest(
                        crate::ui::pulls::Event::Browse(
                            crate::shell::PullFile {
                                path,
                                line,
                                span: Some((start, end)),
                            },
                            new_tab,
                        ),
                    ));
                    return;
                }
                let dest = self.jumped_view(&path, line, "", JumpSource::File);
                let span = Some((start, end));
                if new_tab {
                    self.navigate_with_span(&dest, TabTarget::NewTab, span);
                } else if self.tabs.active().view.same_place(&dest) {
                    self.show_file_with_span(&path, Some(line), "", span);
                } else {
                    self.navigate_with_span(&dest, TabTarget::Current, span);
                }
            }
        }
    }

    pub(super) fn cancel_project_search(&mut self) {
        self.project_search.cancel();
    }

    /// Schedules a project search after a short debounce window while the user types.
    pub(super) fn schedule_project_search(&mut self) {
        self.cancel_project_search();
        if self.session.is_none() {
            return;
        }
        if self.project_search.query.is_empty() {
            self.project_search.clear_results();
            return;
        }
        self.project_search.debounce = Some(std::time::Instant::now() + super::SEARCH_DEBOUNCE);
        if let Some(ctx) = self.repaint_ctx.get() {
            ctx.request_repaint_after(super::SEARCH_DEBOUNCE);
        }
    }

    pub(super) fn start_project_search(&mut self) {
        self.project_search.cancel();
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        let tree = if self.in_review() {
            let Some(tree) = self.pulls.snapshot_tree() else {
                self.project_search.clear_results();
                return;
            };
            Some(Arc::clone(tree))
        } else {
            None
        };
        let query = self.project_search.search_query();
        if query.text.is_empty() {
            self.project_search.clear_results();
            return;
        }
        let generation = self.project_search.generation;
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
                let report = |progress| {
                    let _ = progress_tx.send(crate::ui::SearchUpdate::Progress(progress));
                    wake_ui(&progress_notify);
                };
                let outcome = if let Some(tree) = tree {
                    crate::search::search_review(&tree.sources, &query, &worker_cancel, report)
                } else {
                    crate::search::search_project_with_progress(
                        &root,
                        &query,
                        &worker_cancel,
                        report,
                    )
                };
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
                self.project_search.wait = Some(crate::ui::SearchWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: "Collecting files…".to_owned(),
                    fraction: None,
                    cancel,
                    rx,
                });
            }
            Err(err) => {
                self.project_search.wait = None;
                self.error = Some(format!("Could not start project search: {err}"));
            }
        }
    }

    pub(super) fn poll_search(&mut self, ctx: &egui::Context) {
        let scope = self.in_review().then(|| {
            (
                self.pulls.number(),
                self.pulls.snapshot_oid().unwrap_or_default().to_owned(),
                self.pulls.snapshot_tree().is_some(),
            )
        });
        if self.project_search.scope != scope {
            self.project_search.scope = scope;
            self.project_search.clear_results();
            self.schedule_project_search();
        }
        if let Some(deadline) = self.project_search.debounce {
            let now = std::time::Instant::now();
            if now >= deadline {
                self.project_search.debounce = None;
                self.start_project_search();
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(now));
            }
        }

        self.project_search.poll(ctx);
    }
}
