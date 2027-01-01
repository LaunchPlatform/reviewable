//! Warm full files while the overview is visible. A separate slot lets a cached PR
//! refresh its metadata without cancelling the file the user is reading.
use super::{Changes, Failure, SourceDocument, State, Worker};
use crate::ui::worker::Priority;
use std::sync::Arc;

const FILE_LIMIT: usize = 4;

#[derive(Default)]
pub(super) struct Load {
    file: Option<usize>,
    visible: bool,
    started: Option<std::time::Instant>,
    worker: Option<Worker<Result<(SourceDocument, String), Failure>>>,

    pub(super) error: Option<String>,
}

impl Drop for Load {
    fn drop(&mut self) {
        if self.worker.is_some()
            && let Some(start) = self.started
        {
            crate::timing::record(
                if self.visible {
                    "document-superseded"
                } else {
                    "prefetch-cancelled"
                },
                start,
            );
        }
    }
}

impl Load {
    pub(super) fn measure_selection(
        &self,
        i: usize,
        changes: Option<&Changes>,
        predicted: Option<usize>,
    ) {
        let now = std::time::Instant::now();
        if predicted.is_some_and(|p| p != i) {
            crate::timing::record("prediction-miss", now);
        }
        let label = if changes.is_some_and(|c| c.prefetched.contains(&i)) {
            "prefetch-hit"
        } else if !self.visible && self.started_for(i).is_some() {
            "prefetch-in-flight"
        } else if changes.is_some_and(|c| c.recent.contains(&i)) {
            "document-hit"
        } else {
            "document-miss"
        };
        crate::timing::record(label, now);
    }

    pub(super) fn started_for(&self, i: usize) -> Option<std::time::Instant> {
        self.started
            .filter(|_| self.file == Some(i) && self.worker.is_some())
    }
    pub(super) fn select(&mut self, i: usize) {
        // Foreground navigation must never wait for speculative coloring.
        if !self.visible || self.file != Some(i) || self.error.is_some() {
            *self = Self::default();
        }
    }
}

impl Changes {
    fn window(selected: Option<usize>, direction: isize) -> [Option<usize>; 4] {
        let Some(i) = selected else {
            return [Some(0), Some(1), Some(2), None];
        };
        let dir = if direction < 0 { -1 } else { 1 };
        [
            Some(i),
            i.checked_add_signed(dir),
            i.checked_add_signed(dir * 2),
            i.checked_add_signed(-dir),
        ]
    }

    fn targets(
        &self,
        selected: Option<usize>,
        predicted: Option<usize>,
    ) -> [Option<usize>; FILE_LIMIT] {
        let mut window = Self::window(selected, self.direction);
        // Bring the predicted row forward without duplicating it, or
        // displace only the last speculative slot on a distant jump.
        if let Some(i) = predicted.filter(|&i| Some(i) != selected && i < self.files.len()) {
            let first = usize::from(selected.is_some());
            let end = window
                .iter()
                .position(|&j| j == Some(i))
                .or_else(|| {
                    window
                        .iter()
                        .position(|j| j.is_none_or(|n| n >= self.files.len()))
                })
                .unwrap_or(FILE_LIMIT - 1);
            window[first..=end].rotate_right(1);
            window[first] = Some(i);
        }
        window
    }

    fn next_file(&self, selected: Option<usize>, predicted: Option<usize>) -> Option<usize> {
        self.targets(selected, predicted)
            .into_iter()
            .flatten()
            .find(|&i| matches!(self.patches.get(i), Some(SourceDocument::None)))
    }

    #[cfg(test)]
    pub(super) fn index_file(&mut self, patch: Option<&str>) {
        let i = self.patches.len();
        let parsed = patch.map(crate::diff::parse_unified);
        let slot = Arc::make_mut(&mut self.review_ranges);
        slot.get_or_init(Default::default);
        let ranges = slot.get_mut().unwrap();
        if let Some(p) = parsed.as_ref().filter(|p| !p.lines.is_empty()) {
            ranges.insert(
                self.files[i].path.clone(),
                super::ranges::Ranges::from_patch(&p.lines),
            );
        }
        let count = parsed.map_or(1, |p| crate::diff::hunk_marks(&p.lines).len().max(1));
        self.files[i].hunk_count = count;
        self.hunks.extend((0..count).map(|h| (i, h)));
        self.patches.push(SourceDocument::None);
    }

    fn install(
        &mut self,
        i: usize,
        center: SourceDocument,
        base: String,
        selected: Option<usize>,
        predicted: Option<usize>,
    ) -> std::ops::Range<usize> {
        self.revisions.before_oid = base;

        let count = match &center {
            SourceDocument::Diff { cache, .. } => cache.hunk_marks.len(),
            _ => 0,
        };
        let start = self.hunks.partition_point(|&(file, _)| file < i);
        let old = self.files[i].hunk_count;
        self.hunks
            .splice(start..start + old, (0..count).map(|h| (i, h)));
        self.files[i].hunk_count = count;
        if selected != Some(i) {
            self.prefetched.push(i);
        }
        self.patches[i] = center;
        self.recent.push_back(i);
        if self.recent.len() > FILE_LIMIT
            && let Some(slot) = self
                .recent
                .iter()
                .position(|&j| !self.targets(selected, predicted).contains(&Some(j)))
            && let Some(evicted) = self.recent.remove(slot)
        {
            self.prefetched.retain(|&j| j != evicted);
            self.patches[evicted] = SourceDocument::None;
        }
        start..start + count
    }
}

impl State {
    pub(super) fn poll_document(&mut self, ctx: &egui::Context) {
        if !self.one_time_access && !self.current().is_some_and(|p| p.trusted) {
            self.document = Load::default();
            self.warming = Warming::default();
            return;
        }
        self.poll_warming(ctx);
        let Some(i) = self
            .changes()
            .and_then(|c| c.next_file(self.file, self.predicted))
        else {
            self.document = Load::default();
            return;
        };
        if self.document.file != Some(i) {
            self.document = Load::default();
            let Some(changes) = self.changes() else {
                return;
            };
            let revisions = changes.revisions.clone();
            let file = changes.files[i].clone();
            self.document.file = Some(i);
            self.document.started = Some(std::time::Instant::now());
            ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            let visible = self.file == Some(i);
            self.document.visible = visible;
            let priority = if visible {
                Priority::Visible
            } else {
                Priority::Prefetch
            };
            match Worker::queued(priority, ctx.clone(), move |cancel| {
                document(revisions, &file, cancel)
            }) {
                Ok(job) => self.document.worker = Some(job),
                Err(err) => self.document.error = Some(err.to_string()),
            }
        }
        let Some(result) = Worker::poll(&mut self.document.worker) else {
            return;
        };
        match result {
            Ok(Ok((center, base))) => {
                // A missing blob can still arrive with the Git refresh. Leave the
                // slot unfilled until promotion resets the load and retries it.
                if self.preview.changes.is_some()
                    && matches!(&center, SourceDocument::Diff { parsed, .. } if parsed.sources.is_none())
                {
                    self.document.error = Some("Waiting for refreshed Git objects…".into());
                    return;
                }
                self.install_document(i, center, base);
                ctx.request_repaint();
            }
            Ok(Err(Failure::Message(msg))) => self.document.error = Some(msg),
            _ => {
                self.document.error =
                    Some("Could not read the pinned file from Git. Retry the review.".into());
            }
        }
    }

    // The Git comparison already pins the merge base before any file is opened.
    pub(super) fn install_threads(&mut self) {
        let Some(number) = self.number() else { return };
        let Some(details) = &mut self.details else {
            return;
        };
        let changes = &details.changes;
        let revisions = &changes.revisions;
        let Some(mut incoming) = details.inline.take() else {
            return;
        };
        let aliases: std::collections::HashMap<_, _> = changes
            .files
            .iter()
            .filter_map(|file| Some((file.path.as_str(), file.old_path.as_deref()?)))
            .collect();
        for (_, comment) in &mut incoming {
            if comment.source_side.is_before() {
                let before = aliases
                    .get(comment.path.as_str())
                    .copied()
                    .unwrap_or(&comment.path);
                comment.address = crate::symbols::line_note_address(
                    Some(&revisions.before_oid),
                    before,
                    comment.start_line,
                    comment.end_line,
                );
            }
        }
        self.viewer.get_mut().update_threads(
            number,
            &revisions.before_oid,
            &revisions.after_oid,
            details.viewer_handle.take(),
            incoming,
        );
    }

    fn install_document(&mut self, i: usize, center: SourceDocument, base: String) {
        let changes = if let Some((_, changes)) = &mut self.commit {
            changes
        } else if let Some(details) = &mut self.details {
            Arc::make_mut(&mut details.changes)
        } else if let Some(changes) = &mut self.preview.changes {
            changes
        } else {
            return;
        };
        let local = self
            .hunk
            .and_then(|h| changes.hunks.get(h))
            .map_or(0, |&(_, h)| h);
        let range = changes.install(i, center, base, self.file, self.predicted);
        if self.file != Some(i) {
            if let Some(selected) = self.file
                && i < selected
            {
                self.hunk = self.hunk.and_then(|_| {
                    changes
                        .hunks
                        .iter()
                        .position(|&pair| pair == (selected, local))
                });
            }
            return;
        }
        let requested = self.visit.requested_hunk.take();
        let local = self
            .viewer
            .get_mut()
            .initial_hunk(&changes.patches[i])
            .or(requested)
            .unwrap_or(local);
        self.hunk = (!range.is_empty()).then(|| range.start + local.min(range.len() - 1));
        self.visit.changed = true;
        self.viewer.get_mut().reveal = self.hunk.is_some();
    }
}

pub(super) fn document(
    revisions: super::Revisions,
    file: &crate::git::ChangedFile,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(SourceDocument, String), Failure> {
    let store = revisions.store.ok_or(Failure::NoRemote)?;
    let parsed = crate::git::document::load(
        &store.root,
        &revisions.before_oid,
        &revisions.after_oid,
        file.diff_paths(),
        Some(file),
        store.retention(),
        cancel,
    )
    .map_err(|e| Failure::Message(e.to_string()))?
    .unwrap_or_else(|| {
        let mut diff = crate::diff::parse_unified("");
        diff.note = Some("Binary, oversized or unavailable Git object.");
        diff
    });
    Ok((
        SourceDocument::prepare_diff(file.path.clone(), parsed, super::DiffOrigin::GitHub, cancel),
        revisions.before_oid,
    ))
}

#[test]
fn commit_review_reopens_with_code_on_the_first_frame() {
    use super::{CommitSelection, Event, PrTab};
    let mut state = State::sample();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    let selection = CommitSelection::One {
        oid: "f0f0abc".into(),
    };
    state.commit = Some((selection.clone(), state.changes().unwrap().clone()));
    state.select_file(0);
    let id = state.review_document().unwrap().id();
    state.handle(Event::SelectPrTab(PrTab::Commits), &ctx, root);
    state.load_commit(0, selection, &ctx);
    assert_eq!(state.review_document().map(SourceDocument::id), Some(id));
}

#[test]
fn selecting_prefetch_requeues_visible_diff_without_waiting_for_both_colors() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut load = Load {
        file: Some(1),
        worker: Some(Worker::fixture(Arc::default(), rx)),
        visible: false,
        started: None,
        error: None,
    };
    load.select(1);
    assert!(
        load.worker.is_none(),
        "a visible file must leave the speculative queue"
    );
}

#[test]
fn stepping_back_reverses_the_prefetch_window() {
    let mut state = State::sample();
    state.select_file(1);
    state.step(super::NavKey::K);
    assert_eq!(state.file, Some(0));
    assert!(state.changes().unwrap().direction < 0);
}

#[test]
fn review_once_keeps_git_store_between_commit_views_until_visit_ends() {
    let root = crate::test_support::TempDir::new("once-store");
    crate::test_support::git(&root, &["init"]);
    let store = Arc::new(
        crate::git::review::Store::open(&root, crate::git::review::Retention::Session).unwrap(),
    );
    let weak = Arc::downgrade(&store);
    let mut state = State::sample();
    state.list[0].trusted = false;
    state.one_time_access = true;
    state.details = None;
    state.commit = Some((
        super::CommitSelection::One { oid: "abc".into() },
        Changes::default(),
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    let mut changes = Changes::default();
    changes.revisions.store = Some(store);
    state.worker = Some(Worker::fixture(Arc::default(), rx));
    assert!(tx.send(Ok(super::Response::Commit(changes))).is_ok());
    state.poll_review(&egui::Context::default(), &[]);
    state.reset_page();
    assert!(
        weak.upgrade().is_some(),
        "changing comparisons lost the session object store"
    );
    state.end_visit();
    assert!(weak.upgrade().is_none());
}

#[test]
fn github_replies_attach_to_the_resolved_comparison() {
    use crate::diff::SourceSide;
    use crate::shell::InlineDraft;
    let mut state = State::sample();
    let details = state.details.as_mut().unwrap();
    let changes = Arc::make_mut(&mut details.changes);
    changes.revisions = super::Revisions {
        before_oid: "branch-point".into(),
        after_oid: "head".into(),
        store: None,
    };
    let path = changes.files[0].path.clone();
    changes.files[0].old_path = Some("old.rs".into());
    let comment = InlineDraft::from_lines(&path, 1, 1, SourceSide::Before).take_comment();
    details.inline = Some(vec![("root".into(), comment)]);
    state.install_threads();
    assert!(state.details.as_ref().unwrap().inline.is_none());
    let viewer = state.viewer.borrow();
    let root = viewer
        .review_root(state.number().unwrap(), "branch-point", "head")
        .unwrap();
    assert_eq!(root.path, path);
    assert_eq!(
        root.address,
        crate::symbols::line_note_address(Some("branch-point"), "old.rs", 1, 1)
    );
}

#[test]
fn a_missing_preview_blob_is_retried_after_fetch() {
    let ctx = egui::Context::default();
    let mut state = State::sample();
    let mut details = state.details.take().unwrap();
    let changes = Arc::make_mut(&mut details.changes);
    changes.patches[0] = SourceDocument::None;
    state.preview.changes = Some(changes.clone());
    state.select_file(0);
    let (tx, rx) = std::sync::mpsc::channel();
    state.document.file = Some(0);
    state.document.worker = Some(Worker::fixture(Arc::default(), rx));
    let unavailable = SourceDocument::diff(
        "src/nav.rs".into(),
        crate::diff::parse_unified(""),
        super::DiffOrigin::GitHub,
    );
    assert!(tx.send(Ok((unavailable, String::new()))).is_ok());
    state.poll_document(&ctx);
    state.install_details(&ctx, State::sample().list.remove(0), details);
    assert!(matches!(
        state.changes().unwrap().patches[0],
        SourceDocument::None
    ));
    assert!(state.document.file.is_none());
}

#[test]
fn prediction_respects_visible_work_and_four_document_limit() {
    let mut state = State::sample();
    let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    let ready = changes.patches[0].clone();
    changes.files.resize(10, changes.files[0].clone());
    changes.patches = (0..10).map(|_| SourceDocument::None).collect();
    changes.hunks.clear();
    for file in &mut changes.files {
        file.hunk_count = 0;
    }
    changes.recent.clear();
    let selected = Some(3);
    let predicted = Some(9);
    assert_eq!(changes.next_file(selected, predicted), selected);
    for i in [3, 4, 5, 2] {
        changes.install(i, ready.clone(), String::new(), selected, None);
    }
    assert_eq!(changes.next_file(selected, predicted), predicted);
    changes.install(9, ready, String::new(), selected, predicted);
    assert_eq!(changes.recent.len(), FILE_LIMIT);
    assert!(matches!(changes.patches[2], SourceDocument::None));
    assert_eq!(changes.next_file(selected, predicted), None);
    assert_eq!(
        changes.targets(selected, Some(5)),
        [Some(3), Some(5), Some(4), Some(2)]
    );
    state.handle(
        super::Event::Predict(9),
        &egui::Context::default(),
        std::path::Path::new("."),
    );
    assert_eq!(state.predicted, Some(9));
    assert!(state.file.is_none());
    state.select_file(9);
    assert!(state.predicted.is_none());
    assert!(state.review_document().is_some());
}

#[test]
fn predictions_fill_unused_slots_at_list_edges() {
    let mut changes = State::sample().changes().unwrap().clone();
    changes.files.resize(10, changes.files[0].clone());
    assert!(changes.targets(Some(9), Some(3)).contains(&Some(8)));
    changes.direction = -1;
    assert!(changes.targets(Some(0), Some(3)).contains(&Some(1)));
}

use std::time::{Duration, Instant};
const SETTLE: Duration = Duration::from_millis(160);

#[derive(Default)]
pub(super) struct Warming {
    selected: Option<Instant>,
    resume: Option<Instant>,
    active: Option<(u64, Instant)>,
    worker: Option<Worker<Outcome>>,
    finished: std::collections::VecDeque<u64>,
}

enum Outcome {
    Prepared,
    Skipped,
}

impl Warming {
    fn poll(&mut self) {
        if let Some(result) = Worker::poll(&mut self.worker)
            && let Some((id, start)) = self.active.take()
        {
            let label = match result {
                Ok(Outcome::Prepared) => "syntax-prefetch-finished",
                Ok(Outcome::Skipped) => "syntax-prefetch-skipped",
                Err(_) => "syntax-prefetch-failed",
            };
            crate::timing::record(label, start);
            if result.is_ok() {
                self.finished.push_front(id);
                self.finished.truncate(FILE_LIMIT);
            }
        }
    }

    fn stop(&mut self) {
        self.poll();
        if let Some((_, start)) = self.active.take() {
            crate::timing::record("syntax-prefetch-cancelled", start);
        }
        self.worker = None;
    }
    pub(super) fn navigate(&mut self, now: Instant) {
        self.stop();
        // A short burst should spend its budget on getting text ready.
        self.resume = self
            .selected
            .replace(now)
            .filter(|&previous| now.duration_since(previous) < SETTLE)
            .map(|_| now + SETTLE);
    }
}

impl State {
    fn poll_warming(&mut self, ctx: &egui::Context) {
        self.warming.poll();
        if let Some(wait) = self
            .warming
            .resume
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            ctx.request_repaint_after(wait);
            return;
        }
        let Some(changes) = self.changes() else {
            self.warming.stop();
            return;
        };
        if self
            .file
            .is_some_and(|i| matches!(changes.patches.get(i), None | Some(SourceDocument::None)))
        {
            self.warming.stop();
            return;
        }
        let target = changes
            .targets(self.file, self.predicted)
            .into_iter()
            .flatten()
            .filter(|&i| Some(i) != self.file)
            .find_map(|i| {
                let SourceDocument::Diff { id, parsed, .. } = changes.patches.get(i)? else {
                    return None;
                };
                if self.warming.active.is_some_and(|(active, _)| active == *id) {
                    return Some((*id, parsed, i));
                }
                let sources = parsed.sources.as_ref()?;
                if self.warming.finished.contains(id)
                    || [&sources.new, &sources.old]
                        .into_iter()
                        .flatten()
                        .all(|b| b.ready().is_some())
                {
                    return None;
                }
                Some((*id, parsed, i))
            });
        let Some((id, parsed, i)) = target else {
            self.warming.stop();
            return;
        };
        if self.warming.active.is_some_and(|(active, _)| active == id) {
            return;
        }
        let parsed = Arc::downgrade(parsed);
        let file = changes.files[i].clone();
        self.warming.stop();
        let worker = Worker::queued(Priority::Prefetch, ctx.clone(), move |cancel| {
            if std::thread::available_parallelism().is_ok_and(|cores| cores.get() <= 2) {
                return Outcome::Skipped;
            }
            let Some(parsed) = parsed.upgrade() else {
                return Outcome::Skipped;
            };
            let mut outcome = Outcome::Skipped;
            if let Some(s) = &parsed.sources {
                for (blob, path) in [
                    (&s.new, file.path.as_str()),
                    (&s.old, file.diff_paths().before),
                ] {
                    if let Some(b) = blob
                        && b.ready().is_none()
                    {
                        b.prefetch(path, cancel);
                        if b.ready().is_some() {
                            outcome = Outcome::Prepared;
                        }
                    }
                }
            }
            outcome
        });
        if let Ok(worker) = worker {
            self.warming.worker = Some(worker);
            self.warming.active = Some((id, Instant::now()));
        }
    }
}

#[test]
fn rapid_steps_cancel_warming_until_navigation_settles() {
    let start = Instant::now();
    let mut warming = Warming::default();
    warming.navigate(start);
    assert!(warming.resume.is_none());
    let cancel = Arc::default();
    let (_tx, rx) = std::sync::mpsc::channel();
    warming.worker = Some(Worker::fixture(Arc::clone(&cancel), rx));
    warming.navigate(start + Duration::from_millis(50));
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(
        warming.resume,
        Some(start + Duration::from_millis(50) + SETTLE)
    );
    warming.navigate(start + Duration::from_secs(1));
    assert!(warming.resume.is_none());
}

#[test]
fn disconnected_worker_is_not_successful_warming() {
    let (tx, rx) = std::sync::mpsc::channel();
    drop(tx);
    let mut state = State::default();
    state.warming.active = Some((123, Instant::now()));
    state.warming.worker = Some(Worker::fixture(Arc::default(), rx));
    state.poll_warming(&egui::Context::default());
    assert!(!state.warming.finished.contains(&123));
}

#[test]
fn before_path_for_annotations_is_available_without_symbol_indexing() {
    let mut state = State::sample();
    let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    changes.files[0].old_path = Some("src/old.rs".into());
    state.select_file(0);
    assert_eq!(state.before_path(), Some("src/old.rs"));
    state.select_file(1);
    assert_eq!(state.before_path(), Some("src/diff.rs"));
}
