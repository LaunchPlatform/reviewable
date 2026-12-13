//! Opening a repository, choosing branches, and loading diffs and files.

use std::path::Path;
use std::sync::mpsc;

use crate::diff::LineKind;
use crate::symbols::NameRole;
use crate::symbols::SymbolIndex;
use crate::ui::Center;
use crate::ui::CursorInfo;
use crate::ui::IndexWait;
use crate::ui::Session;
use crate::ui::commits::CommitClick;
use crate::ui::commits::CommitSelection;

/// Initial number of commits loaded for a branch in the Git sidebar tab.
const INITIAL_COMMITS_LIMIT: usize = 200;

/// Additional commits fetched per incremental scroll or Load more page.
const MORE_COMMITS_PAGE: usize = 250;

pub(in crate::ui) fn branch_diff_endpoints(
    root: &Path,
    base: &str,
    review: &str,
) -> (Option<String>, Option<String>) {
    if base == review {
        return (None, None);
    }
    let review_oid = crate::git::commit_id(root, review);
    let merge_base = crate::git::merge_base_commit(root, base, review);
    (review_oid, merge_base)
}

#[derive(Clone, Copy)]
pub(super) enum AutoOpenDiff {
    IfDiffOrNone,
    Always,
}

enum CompareTarget {
    Branches { base: String, review: String },
    Commits { base: String, review: String },
}

/// Path open in the center pane, if any.
pub(in crate::ui) fn selected_path(session: &Session) -> Option<&str> {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => Some(path.as_str()),
        Center::None => None,
    }
}

#[derive(Clone, Copy)]
pub(super) enum IndexStatus {
    Ready,
    Pending,
}

pub(super) fn empty_cursor(name: &str, file: &str, status: IndexStatus) -> CursorInfo {
    CursorInfo {
        query: name.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: file.to_owned(),
        pending_index: matches!(status, IndexStatus::Pending),
    }
}

pub(super) fn ensure_jump_diff(root: &Path, review: &str, path: &str, raw: &str) -> String {
    let parsed = crate::diff::parse_unified(raw);
    let has_text = parsed.lines.iter().any(|line| line.kind != LineKind::Hunk);
    if parsed.binary || has_text {
        return raw.to_owned();
    }
    if let Some(text) = crate::git::show_blob(root, review, path) {
        return crate::git::identical_unified(&text);
    }
    raw.to_owned()
}

pub(super) enum LoadRepoOutcome {
    Ready(Box<crate::ui::PreparedRepo>),
    Error(String),
    Cancelled,
}

/// Loads repository metadata, initial comparison, first page of commits, trust state,
/// and the first changed file's diff while reporting stage progress and checking `cancel`.
pub(super) fn load_repo_bundle_with_progress<F>(
    path: &Path,
    kind: crate::ui::OpenKind,
    cancel: &std::sync::atomic::AtomicBool,
    mut report: F,
) -> LoadRepoOutcome
where
    F: FnMut(&'static str, f32),
{
    let is_cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    if kind == crate::ui::OpenKind::DroppedFolder {
        report("Checking folder…", 0.08);
        if let Err(err) = crate::ui::drop_overlay::validate_dropped_folder(path) {
            return LoadRepoOutcome::Error(err);
        }
    }
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    report("Scanning repository…", 0.20);
    let repo = match crate::git::open_repo(path) {
        Ok(repo) => repo,
        Err(err) => return LoadRepoOutcome::Error(err.to_string()),
    };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let root = repo.root.clone();
    let base = repo.default_branch.clone();
    let review = repo.review_branch.clone();
    report("Comparing branches…", 0.45);
    let (changes, three_dot, compare_note, compare_error) =
        match crate::git::compare(&root, &base, &review) {
            Ok(compared) => (compared.files, compared.three_dot, compared.note, None),
            Err(err) => (Vec::new(), false, String::new(), Some(err.to_string())),
        };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    report("Loading commit history…", 0.70);
    let history = match crate::git::CommitStream::open(&root, &review, INITIAL_COMMITS_LIMIT) {
        Ok((page, stream)) => crate::ui::CommitHistory::from_page(page, stream),
        Err(_) => crate::ui::CommitHistory::default(),
    };
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let review_oid = crate::git::commit_id(&root, &review).unwrap_or_default();
    let base_oid = crate::git::commit_id(&root, &base).unwrap_or_default();
    let (branch_review_oid, branch_merge_base_oid) = branch_diff_endpoints(&root, &base, &review);
    let trust = crate::analysis::load_trust(&root);
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    let initial_diff = changes.first().map(|first| {
        report("Loading initial diff…", 0.90);
        let range = if three_dot {
            crate::git::DiffRange::ThreeDot
        } else {
            crate::git::DiffRange::TwoDot
        };
        crate::git::file_diff(&root, &base, &review, &first.path, range)
            .map(|loaded| crate::ui::InitialDiff {
                path: first.path.clone(),
                parsed: crate::diff::parse_unified(&loaded.text),
                fallback: loaded.used_binary,
            })
            .map_err(|err| err.to_string())
    });
    if is_cancelled() {
        return LoadRepoOutcome::Cancelled;
    }
    LoadRepoOutcome::Ready(Box::new(crate::ui::PreparedRepo {
        repo,
        changes,
        three_dot,
        compare_note,
        compare_error,
        history,
        review_oid,
        base_oid,
        branch_review_oid,
        branch_merge_base_oid,
        trust,
        initial_diff,
    }))
}

#[cfg(test)]
pub(super) fn load_repo_bundle(
    path: &Path,
    kind: crate::ui::OpenKind,
) -> Result<crate::ui::PreparedRepo, String> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match load_repo_bundle_with_progress(path, kind, &cancel, |_, _| {}) {
        LoadRepoOutcome::Ready(prepared) => Ok(*prepared),
        LoadRepoOutcome::Error(err) => Err(err),
        LoadRepoOutcome::Cancelled => Err("Repository load cancelled.".to_owned()),
    }
}

fn build_session(prepared: crate::ui::PreparedRepo) -> (Session, Option<String>, Option<String>) {
    let crate::ui::PreparedRepo {
        repo,
        changes,
        three_dot,
        compare_note,
        compare_error,
        history,
        review_oid,
        base_oid,
        branch_review_oid,
        branch_merge_base_oid,
        trust,
        initial_diff,
    } = prepared;
    let review = repo.review_branch;
    let base = repo.default_branch.clone();
    let mut diff_error = None;
    let mut center = Center::None;
    let mut split_file = None;
    if let Some(loaded) = initial_diff {
        match loaded {
            Ok(diff) => {
                split_file = Some(diff.path.clone());
                let origin = if diff.fallback {
                    crate::ui::DiffOrigin::GitBinary
                } else {
                    crate::ui::DiffOrigin::Gitoxide
                };
                center = Center::diff(diff.path, diff.parsed, origin);
            }
            Err(err) => diff_error = Some(err),
        }
    }
    let mut branch_stats = std::collections::HashMap::new();
    branch_stats.insert(
        base.clone(),
        crate::git::FileStat::Lines {
            added: 0,
            removed: 0,
        },
    );
    if compare_error.is_none() {
        branch_stats.insert(review.clone(), crate::git::sum_file_stats(&changes));
    }
    let session = Session {
        root: repo.root,
        branches: repo.branches,
        branch_stats,
        checked_out_branch: repo.checked_out_branch,
        default_branch: repo.default_branch,
        review_branch: review.clone(),
        base_branch: base.clone(),
        diff_review: review,
        diff_base: base,
        review_oid,
        base_oid,
        branch_review_oid,
        branch_merge_base_oid,
        three_dot,
        compare_note,
        changes,
        history,
        tree: repo.tree,
        tree_truncated: repo.tree_truncated,
        index: SymbolIndex::default(),
        index_ready: false,
        trust,
        center,
        explain: crate::ui::explain::ExplainPanes::default(),
        highlights: None,
        highlight_line: None,
        highlight_side: None,
        scroll_line: None,
        scroll_row: None,
        scroll_policy: crate::ui::ScrollPolicy::IfOffscreen,
        scroll_name: String::new(),
        land_name: String::new(),
    };
    (session, split_file, compare_error.or(diff_error))
}

impl crate::ui::ReviewApp {
    #[cfg(test)]
    pub(super) fn open_input_sync(&mut self) {
        let text = self.path_input.trim().to_owned();
        if text.is_empty() {
            self.error = Some("Enter a path to a repository.".to_owned());
            return;
        }
        match load_repo_bundle(Path::new(&text), crate::ui::OpenKind::AnyPath) {
            Ok(prepared) => self.install_prepared(prepared),
            Err(err) => self.error = Some(err),
        }
    }

    pub(super) fn open_input(&mut self) {
        let text = self.path_input.trim().to_owned();
        if text.is_empty() {
            self.error = Some("Enter a path to a repository.".to_owned());
            return;
        }
        self.start_open_repo(std::path::PathBuf::from(text), crate::ui::OpenKind::AnyPath);
    }

    fn start_indexer(&mut self, root: &Path) -> Option<String> {
        self.cancel_index();
        let generation = self.index_generation;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = std::sync::Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let index_root = root.to_path_buf();
        let notify = std::sync::Arc::clone(&self.repaint_ctx);
        match std::thread::Builder::new()
            .name("reviewable-index".to_owned())
            .spawn(move || {
                let progress_tx = tx.clone();
                let progress_notify = std::sync::Arc::clone(&notify);
                let outcome = crate::symbols::index_repo_with_progress(
                    &index_root,
                    &worker_cancel,
                    |progress| {
                        let _ = progress_tx.send(crate::ui::IndexUpdate::Progress(progress));
                        super::jobs::wake_ui(&progress_notify);
                    },
                );
                let final_msg = match outcome {
                    crate::symbols::IndexOutcome::Ready(index) => {
                        crate::ui::IndexUpdate::Done(index)
                    }
                    crate::symbols::IndexOutcome::Cancelled => crate::ui::IndexUpdate::Cancelled,
                };
                let _ = tx.send(final_msg);
                super::jobs::wake_ui(&notify);
            }) {
            Ok(_) => {
                self.index_wait = Some(IndexWait {
                    generation,
                    started_at: std::time::Instant::now(),
                    detail: "Scanning files…".to_owned(),
                    fraction: None,
                    cancel,
                    rx,
                });
                self.schedule_initial_progress_reveal();
                None
            }
            Err(err) => {
                self.index_wait = None;
                Some(format!("Could not start the indexer: {err}"))
            }
        }
    }

    pub(super) fn install_prepared(&mut self, prepared: crate::ui::PreparedRepo) {
        self.cancel_index();
        self.cancel_analysis();
        self.cancel_highlight();
        self.cancel_global_search();
        let (session, split_file, load_error) = build_session(prepared);
        let root = session.root.clone();
        self.path_input = root.display().to_string();
        self.close_picker();
        let index_error = self.start_indexer(&root);
        let same_root = self
            .session
            .as_ref()
            .is_some_and(|existing| existing.root == root);
        if !same_root {
            self.notes.clear();
            self.note_flags.open = false;
            self.pins.clear();
            self.hover = None;
            self.open_deletion = None;
            self.deletion_popup = None;
            self.global_search.clear_results();
        }
        self.session = Some(session);
        if same_root && !self.global_search.query.is_empty() {
            self.start_global_search();
        }
        self.tabs = crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank());
        self.selections = vec![None];
        self.gutter = None;
        self.occurrence = None;
        self.hunk_at = 0;
        self.hunk_index = None;
        self.jump = None;
        self.jump_span = None;
        self.draft = None;
        self.note_flags.draft_scroll = false;
        self.note_flags.draft_focus = false;
        self.nav = crate::ui::nav::NavState::new();
        self.nav.sync_diff_layout(self.diff_mode);
        self.nav_notice = None;
        self.error = load_error.or(index_error);
        if let Some(path) = split_file {
            self.note_split_file(&path);
            self.start_highlight();
        }
        self.start_branch_stats();
        self.sync_tab();
    }

    pub(super) fn select_branch(&mut self, branch: String) {
        let changed = self.session.as_ref().is_some_and(|session| {
            session.review_branch != branch
                || session.base_branch != session.default_branch
                || session.history.selection.is_active()
        });
        if !changed {
            return;
        }
        if let Some(session) = &mut self.session {
            session.review_branch = branch;
            session.base_branch.clone_from(&session.default_branch);
            session.history.selection = CommitSelection::None;
        }
        self.reload_commits();
        self.reload_compare(AutoOpenDiff::Always);
    }

    pub(super) fn click_commit(&mut self, oid: &str, click: CommitClick) {
        let Some(session) = &mut self.session else {
            return;
        };
        let next = std::mem::take(&mut session.history.selection).select(
            oid,
            click,
            &session.history.commits,
            Some(&session.history.index_by_oid),
        );
        session.history.selection = next;
        self.reload_compare(AutoOpenDiff::Always);
    }

    pub(super) fn select_commit_range(&mut self, anchor_oid: &str, target_oid: &str) {
        let Some(session) = &mut self.session else {
            return;
        };
        let seeded = CommitSelection::One {
            oid: anchor_oid.to_owned(),
        };
        session.history.selection = seeded.select(
            target_oid,
            CommitClick::RangeCompare,
            &session.history.commits,
            Some(&session.history.index_by_oid),
        );
        self.reload_compare(AutoOpenDiff::Always);
    }

    pub(super) fn swap_commit_selection(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let next = std::mem::take(&mut session.history.selection).swap();
        session.history.selection = next;
        self.reload_compare(AutoOpenDiff::Always);
    }

    pub(super) fn clear_commit_selection(&mut self) {
        let active = self
            .session
            .as_ref()
            .is_some_and(|session| session.history.selection.is_active());
        if !active {
            return;
        }
        if let Some(session) = &mut self.session {
            session.history.selection = CommitSelection::None;
        }
        self.reload_compare(AutoOpenDiff::IfDiffOrNone);
    }

    pub(super) fn load_more_commits(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.history.tail != crate::ui::commits::HistoryTail::HasMore {
            return;
        }
        let sent = session
            .history
            .stream
            .as_ref()
            .is_some_and(|stream| stream.request_more(MORE_COMMITS_PAGE));
        if sent {
            session.history.tail = crate::ui::commits::HistoryTail::Loading;
        } else {
            session.history.tail = crate::ui::commits::HistoryTail::Complete;
            session.history.stream = None;
        }
    }

    pub(in crate::ui) fn reload_commits(&mut self) {
        let (root, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (session.root.clone(), session.review_branch.clone())
        };
        match crate::git::CommitStream::open(&root, &review, INITIAL_COMMITS_LIMIT) {
            Ok((page, stream)) => {
                if let Some(session) = &mut self.session {
                    let selection = std::mem::take(&mut session.history.selection);
                    let mut history = crate::ui::CommitHistory::from_page(page, stream);
                    history.selection = selection;
                    session.history = history;
                }
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    let selection = std::mem::take(&mut session.history.selection);
                    session.history = crate::ui::CommitHistory {
                        selection,
                        ..crate::ui::CommitHistory::default()
                    };
                }
            }
        }
    }

    pub(super) fn reload_compare(&mut self, auto_open: AutoOpenDiff) {
        let (root, compare_target, previous, center_is_none) = {
            let Some(session) = &self.session else {
                return;
            };
            let previous = match &session.center {
                Center::Diff { path, .. } => Some(path.clone()),
                _ => None,
            };
            let center_is_none = matches!(session.center, Center::None);
            let target = match session.history.selection.diff_pair(
                &session.history.commits,
                Some(&session.history.index_by_oid),
            ) {
                Some((base_oid, review_oid)) => CompareTarget::Commits {
                    base: base_oid.to_owned(),
                    review: review_oid.to_owned(),
                },
                None => CompareTarget::Branches {
                    base: session.base_branch.clone(),
                    review: session.review_branch.clone(),
                },
            };
            (session.root.clone(), target, previous, center_is_none)
        };

        let is_branches = matches!(compare_target, CompareTarget::Branches { .. });
        let (diff_base, diff_review, result) = match compare_target {
            CompareTarget::Branches { base, review } => {
                let res = crate::git::compare(&root, &base, &review);
                (base, review, res)
            }
            CompareTarget::Commits { base, review } => {
                let res = crate::git::compare_commits(&root, &base, &review);
                (base, review, res)
            }
        };

        match result {
            Ok(compared) => {
                let keep = previous
                    .as_ref()
                    .filter(|path| compared.files.iter().any(|file| &file.path == *path))
                    .cloned();
                let first = compared.files.first().map(|file| file.path.clone());
                if let Some(session) = &mut self.session {
                    session.diff_base.clone_from(&diff_base);
                    session.diff_review.clone_from(&diff_review);
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
                    session.review_oid =
                        crate::git::commit_id(&root, &diff_review).unwrap_or_default();
                    session.base_oid = crate::git::commit_id(&root, &diff_base).unwrap_or_default();
                    if is_branches {
                        let (br, mb) = branch_diff_endpoints(&root, &diff_base, &diff_review);
                        session.branch_review_oid = br;
                        session.branch_merge_base_oid = mb;
                        if diff_base == session.base_branch {
                            session.branch_stats.insert(
                                diff_review.clone(),
                                crate::git::sum_file_stats(&session.changes),
                            );
                        }
                    }
                }
                self.error = None;
                let should_update_center = match auto_open {
                    AutoOpenDiff::Always => true,
                    AutoOpenDiff::IfDiffOrNone => previous.is_some() || center_is_none,
                };
                if should_update_center {
                    if let Some(path) = keep.or(first) {
                        self.show_diff(&path);
                    } else if let Some(session) = &mut self.session
                        && matches!(session.center, Center::Diff { .. })
                    {
                        session.center = Center::None;
                    }
                }
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    session.changes.clear();
                }
            }
        }
    }

    pub(in crate::ui) fn show_diff(&mut self, path: &str) {
        self.open_diff(path, None, "", crate::git::FULL_FILE_CONTEXT);
    }

    pub(in crate::ui) fn show_diff_at(&mut self, path: &str, line: u32, name: &str, context: u32) {
        self.open_diff(path, Some(line), name, context);
    }

    pub(super) fn open_diff(
        &mut self,
        path: &str,
        scroll_to: Option<u32>,
        name: &str,
        context: u32,
    ) {
        let Some(session) = &self.session else {
            return;
        };
        let root = session.root.clone();
        let base = session.diff_base.clone();
        let review = session.diff_review.clone();
        let range = if session.three_dot {
            crate::git::DiffRange::ThreeDot
        } else {
            crate::git::DiffRange::TwoDot
        };
        let loaded = if context == crate::git::FULL_FILE_CONTEXT {
            crate::git::file_diff(&root, &base, &review, path, range)
        } else {
            crate::git::file_diff_with_context(&root, &base, &review, path, range, context)
        };
        match loaded {
            Ok(loaded) => {
                let raw = if scroll_to.is_some() {
                    ensure_jump_diff(&root, &review, path, &loaded.text)
                } else {
                    loaded.text
                };
                let parsed = crate::diff::parse_unified(&raw);
                self.note_split_file(path);
                if let Some(session) = &mut self.session {
                    let origin = if loaded.used_binary {
                        crate::ui::DiffOrigin::GitBinary
                    } else {
                        crate::ui::DiffOrigin::Gitoxide
                    };
                    session.center = Center::diff(path.to_owned(), parsed, origin);
                    session.highlight_line = scroll_to;
                    session.highlight_side = None;
                    session.scroll_line = scroll_to;
                    session.scroll_row = None;
                    let landed = if scroll_to.is_some() {
                        name.to_owned()
                    } else {
                        String::new()
                    };
                    session.land_name.clone_from(&landed);
                    session.scroll_name = landed;
                }
                self.jump = None;
                self.nav_line_pulse = None;
                if scroll_to.is_some() && !self.restoring {
                    self.nav.sync_diff_layout_for_side(self.diff_mode, None);
                }
                if scroll_to.is_none() {
                    self.jump_span = None;
                    if !self.restoring {
                        self.hunk_at = 0;
                        self.hunk_index = None;
                    }
                }
                self.start_highlight();
            }
            Err(err) => {
                self.jump_span = None;
                self.error = Some(err.to_string());
            }
        }
    }

    pub(super) fn note_split_file(&mut self, path: &str) {
        if self.split_path != path {
            path.clone_into(&mut self.split_path);
            if !self.restoring {
                self.divider_drag = false;
                self.split_divider = None;
                self.split_track = None;
            }
        }
    }

    pub(in crate::ui) fn show_file(&mut self, rel: &str, scroll_to: Option<u32>, name: &str) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        match crate::worktree::read_worktree_file(&root, rel) {
            Ok(loaded) => {
                self.note_split_file(rel);
                if let Some(session) = &mut self.session {
                    let extent = if loaded.truncated {
                        crate::ui::FileExtent::Truncated
                    } else {
                        crate::ui::FileExtent::Full
                    };
                    session.center = Center::file(rel.to_owned(), loaded.lines, extent);
                    session.highlight_line = scroll_to;
                    session.highlight_side = None;
                    session.scroll_line = scroll_to;
                    session.scroll_row = None;
                    let landed = if scroll_to.is_some() {
                        name.to_owned()
                    } else {
                        String::new()
                    };
                    session.land_name.clone_from(&landed);
                    session.scroll_name = landed;
                }
                self.jump = None;
                self.nav_line_pulse = None;
                if scroll_to.is_none() {
                    self.jump_span = None;
                    if !self.restoring {
                        self.hunk_index = None;
                    }
                }
                self.error = None;
                self.start_highlight();
            }
            Err(err) => {
                self.jump_span = None;
                self.error = Some(err.to_string());
            }
        }
    }

    pub(in crate::ui) fn diff_commit_oid(&self, side: u8) -> Option<String> {
        let session = self.session.as_ref()?;
        if !matches!(session.center, crate::ui::Center::Diff { .. }) {
            return None;
        }
        let oid = if self.diff_mode == crate::ui::DiffMode::Split && side == 0 {
            &session.base_oid
        } else {
            &session.review_oid
        };
        if oid.is_empty() {
            None
        } else {
            Some(oid.clone())
        }
    }

    pub(super) fn cursor_from(
        &self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, file, IndexStatus::Ready);
        };
        if !session.index_ready {
            return empty_cursor(name, file, IndexStatus::Pending);
        }
        let resolved = session
            .index
            .resolve_at_column(name, file, line, column, role);
        let (best, alternatives) = match resolved {
            Some(item) if item.unique => (
                Some(item.best.clone()),
                item.alternatives.into_iter().cloned().collect(),
            ),
            Some(item) => {
                let mut all = vec![item.best.clone()];
                all.extend(item.alternatives.into_iter().cloned());
                (None, all)
            }
            None => (None, Vec::new()),
        };
        let enclosing = line.and_then(|line| session.index.enclosing_function(file, line).cloned());
        CursorInfo {
            query: name.to_owned(),
            best,
            alternatives,
            enclosing,
            from_file: file.to_owned(),
            pending_index: false,
        }
    }

    pub(super) fn cursor_pinned(&self, name: &str, path: &str, line: u32) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, path, IndexStatus::Ready);
        };
        if !session.index_ready {
            return empty_cursor(name, path, IndexStatus::Pending);
        }
        let Some(resolved) = session.index.pin(name, path, line) else {
            return self.cursor_from(name, path, Some(line), None, NameRole::Value);
        };
        let enclosing = session.index.enclosing_function(path, line).cloned();
        CursorInfo {
            query: name.to_owned(),
            best: Some(resolved.best.clone()),
            alternatives: resolved.alternatives.into_iter().cloned().collect(),
            enclosing,
            from_file: path.to_owned(),
            pending_index: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::Center;
    use crate::ui::Cmd;
    use crate::ui::ReviewApp;
    use crate::ui::commits::CommitClick;
    use crate::ui::commits::CommitSelection;

    fn repo_with_branches_and_commits() -> TempDir {
        let temp = TempDir::new("commits-session");
        git(&temp, &["init", "-b", "main"]);
        git(&temp, &["config", "user.email", "test@example.com"]);
        git(&temp, &["config", "user.name", "Test"]);
        fs::write(temp.join("app.rs"), "fn v1() {}\n").unwrap();
        git(&temp, &["add", "app.rs"]);
        git(&temp, &["commit", "-m", "c1: initial"]);
        fs::write(temp.join("app.rs"), "fn v1() {}\nfn v2() {}\n").unwrap();
        git(&temp, &["add", "app.rs"]);
        git(&temp, &["commit", "-m", "c2: add v2"]);
        git(&temp, &["switch", "-c", "feature"]);
        fs::write(temp.join("feat.rs"), "fn feature_fn() {}\n").unwrap();
        git(&temp, &["add", "feat.rs"]);
        git(&temp, &["commit", "-m", "c3: add feature"]);
        temp
    }

    #[test]
    fn switching_branches_and_comparing_commits_updates_diff_and_changes() {
        let dir = repo_with_branches_and_commits();
        let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
        let session = app.session.as_ref().expect("session opened");
        assert_eq!(session.review_branch, "feature");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.commits.len(), 3);
        let c3 = session.history.commits[0].oid.clone();
        let c2 = session.history.commits[1].oid.clone();
        let c1 = session.history.commits[2].oid.clone();
        assert_eq!(session.branch_review_oid.as_deref(), Some(c3.as_str()));
        assert_eq!(session.branch_merge_base_oid.as_deref(), Some(c2.as_str()));

        // Switch current branch to main: commits reload and main vs main has no branch diff.
        app.apply(Cmd::SelectBranch("main".to_owned()));
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.review_branch, "main");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.commits.len(), 2);
        assert_eq!(session.changes, Vec::new());
        assert_eq!(session.branch_review_oid, None);
        assert_eq!(session.branch_merge_base_oid, None);

        // Switch back to feature: defaults to feature HEAD vs default branch (main -> feat.rs).
        app.apply(Cmd::SelectBranch("feature".to_owned()));
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.review_branch, "feature");
        assert_eq!(session.base_branch, "main");
        assert_eq!(session.history.selection, CommitSelection::None);
        assert_eq!(session.branch_review_oid.as_deref(), Some(c3.as_str()));
        assert_eq!(session.branch_merge_base_oid.as_deref(), Some(c2.as_str()));
        assert_eq!(session.changes.len(), 1);
        assert_eq!(session.changes[0].path, "feat.rs");

        // Plain single click on c2 shows only c2's diff (app.rs).
        app.apply(Cmd::ClickCommit {
            oid: c2.clone(),
            click: CommitClick::Single,
        });
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.history.selection, CommitSelection::One { oid: c2 });
        assert_eq!(session.changes.len(), 1);
        assert_eq!(session.changes[0].path, "app.rs");

        // Plain single click on root commit c1 shows root commit diff (added app.rs).
        app.apply(Cmd::ClickCommit {
            oid: c1.clone(),
            click: CommitClick::Single,
        });
        let session = app.session.as_ref().expect("session");
        assert_eq!(
            session.history.selection,
            CommitSelection::One { oid: c1.clone() }
        );
        assert_eq!(session.changes.len(), 1);
        assert_eq!(session.changes[0].path, "app.rs");
        assert_eq!(session.changes[0].status, "A");

        // Plain click c3, then Ctrl/Cmd+click c1 -> two-commit diff c1..c3 (app.rs, feat.rs).
        app.apply(Cmd::ClickCommit {
            oid: c3.clone(),
            click: CommitClick::Single,
        });
        app.apply(Cmd::ClickCommit {
            oid: c1.clone(),
            click: CommitClick::ToggleCompare,
        });
        let session = app.session.as_ref().expect("session");
        assert_eq!(
            session.history.selection,
            CommitSelection::Pair {
                anchor_oid: c3.clone(),
                base_oid: c1,
                review_oid: c3,
            }
        );
        assert!(!session.three_dot);
        let paths: Vec<&str> = session
            .changes
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["app.rs", "feat.rs"]);
        assert!(matches!(session.center, Center::Diff { .. }));

        // Swapping reverses the two-dot diff so feat.rs becomes a deletion.
        app.apply(Cmd::SwapCommitSelection);
        let session = app.session.as_ref().expect("session");
        let feat = session
            .changes
            .iter()
            .find(|file| file.path == "feat.rs")
            .expect("feat.rs in swapped diff");
        assert_eq!(feat.status, "D");

        // Clearing returns to default branch comparison (feature vs main -> only feat.rs).
        app.apply(Cmd::ClearCommitSelection);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.history.selection, CommitSelection::None);
        let paths: Vec<&str> = session
            .changes
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["feat.rs"]);
    }
}
