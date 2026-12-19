//! Highlight, scope and minimap workers for the current document.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use super::jobs::wake_ui;
use crate::ui::Center;
use crate::ui::FileHighlights;
use crate::ui::HighlightDone;
use crate::ui::HighlightJob;
use crate::ui::HighlightWait;
use crate::ui::ScopeDone;
use crate::ui::ScopeJob;
use crate::ui::ScopeWait;

fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

fn run_highlight(job: HighlightJob, cancel: &AtomicBool) -> Option<HighlightDone> {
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

fn run_scopes(job: ScopeJob, cancel: &AtomicBool) -> Option<ScopeDone> {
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

impl crate::ui::ReviewApp {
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

    pub(in crate::ui) fn cancel_document_jobs(&mut self) {
        self.cancel_highlight();
        self.stop_scope_scan();
        self.cancel_minimap();
    }

    fn cancel_highlight(&mut self) {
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

    fn stop_scope_scan(&mut self) {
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
}
