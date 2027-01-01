//! Glue between the find bar model and the open diff or file.

use crate::ui::DiffMode;
use crate::ui::FindCache;
use crate::ui::FindCacheKey;
use crate::ui::SourceDocument;
use crate::ui::find::CaseMatching;
use crate::ui::find::FindAction;
use crate::ui::find::FindPlace;
use crate::ui::find::FindReport;
use crate::ui::find::SearchMatches;
use crate::ui::text_view::painted_cells;
use crate::ui::text_view::selection_query;
use crate::ui::worker::Worker;

#[derive(Default)]
struct PendingFind {
    key: Option<FindCacheKey>,
    generation: u64,
    steps: Vec<crate::ui::find::FindEvent>,
    started: Option<std::time::Instant>,
    worker: Option<Worker<(u64, FindCache)>>,
}

#[derive(Default)]
pub(in crate::ui) struct DocumentFind {
    pub(in crate::ui) find: crate::ui::find::FindState,
    pub(in crate::ui) find_cache: Option<FindCache>,
    find_job: PendingFind,
    #[cfg(test)]
    find_recomputes: u64,
    pub(in crate::ui) find_frame: Option<crate::ui::text_view::PaneFrame>,
    pub(in crate::ui) error: Option<String>,
}

impl DocumentFind {
    pub(in crate::ui) fn menu_step(&mut self, step: crate::ui::find::FindEvent) {
        if !self.find.is_open() {
            return;
        }
        if self.find_job.started.is_some() {
            self.find_job.steps.push(step);
        } else if let Some(cache) = &self.find_cache {
            self.find.on_event(&step, cache.matches.hits.len());
        }
    }

    fn find_key(&self, center: Option<&SourceDocument>, mode: DiffMode) -> Option<FindCacheKey> {
        if !self.find.is_open() {
            return None;
        }
        let place = self.find.bar_place();
        Some(FindCacheKey {
            center_id: center?.id(),
            mode,
            place,
            query: self.find.query_on(place).to_owned(),
            case: if self.find.case_on(place) {
                CaseMatching::Sensitive
            } else {
                CaseMatching::Insensitive
            },
        })
    }

    pub(in crate::ui) fn poll_find(&mut self) {
        let Some(result) = Worker::poll(&mut self.find_job.worker) else {
            return;
        };
        let Ok((generation, cache)) = result else {
            self.find_job.started = None;
            self.error = Some("Find worker stopped unexpectedly.".into());
            return;
        };
        if generation == self.find_job.generation && self.find_job.key.as_ref() == Some(&cache.key)
        {
            for step in self.find_job.steps.drain(..) {
                self.find.on_event(&step, cache.matches.hits.len());
            }
            self.find_cache = Some(cache);
            self.find_job.started = None;
        }
    }

    fn ensure_find_cache(
        &mut self,
        center: Option<&SourceDocument>,
        mode: DiffMode,
        ctx: &egui::Context,
    ) -> bool {
        let Some(key) = self.find_key(center, mode) else {
            self.find_job = PendingFind::default();
            self.find_cache = None;
            return false;
        };
        if self
            .find_cache
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            return true;
        }
        self.find_cache = None;
        let job = &mut self.find_job;

        if job.key.as_ref() != Some(&key) {
            job.steps.clear();
            job.worker = None;
            job.generation = job.generation.saturating_add(1);
            job.key = Some(key.clone());
            job.started = Some(std::time::Instant::now());
            ctx.request_repaint_after(super::PROGRESS_SHOW_DELAY);
        }
        if key.query.is_empty() {
            job.started = None;
            self.find_cache = Some(FindCache {
                key,
                matches: SearchMatches::default(),
            });
            return true;
        }
        let Some(start) = job.started else {
            return false;
        };
        if job.worker.is_some() {
            return false;
        }
        let remaining = std::time::Duration::from_millis(60).saturating_sub(start.elapsed());
        if !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
            return false;
        }
        let Some(center) = center.cloned() else {
            return false;
        };
        let generation = job.generation;
        match Worker::start("reviewable-find", ctx.clone(), move |cancel| {
            let matches = search_cancellable(
                &center,
                key.mode,
                &key.query,
                key.case,
                key.place.side(),
                cancel,
            );
            (generation, FindCache { key, matches })
        }) {
            Ok(worker) => job.worker = Some(worker),
            Err(err) => {
                job.started = None;
                self.error = Some(err.to_string());
            }
        }
        #[cfg(test)]
        {
            self.find_recomputes += 1;
        }
        false
    }

    pub(in crate::ui) fn sync_view(&mut self, center: Option<&SourceDocument>, mode: DiffMode) {
        let split = mode == DiffMode::Split;
        let key = center.map_or_else(String::new, |c| crate::ui::text_view::document_key(c, mode));
        if !self.find.same_view(&key) {
            self.find.on_action(&FindAction::View { key, split });
        }
    }

    pub(in crate::ui) fn shortcut(
        &mut self,
        ctx: &egui::Context,
        mode: DiffMode,
        center: Option<&SourceDocument>,
        code: &mut crate::ui::CodeState,
    ) {
        if Self::consume_shortcut(ctx) {
            self.open(mode, center, code);
        }
    }

    pub(super) fn consume_shortcut(ctx: &egui::Context) -> bool {
        ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        })
    }

    pub(in crate::ui) fn open(
        &mut self,
        mode: DiffMode,
        center: Option<&SourceDocument>,
        code: &mut crate::ui::CodeState,
    ) {
        let place = if mode == DiffMode::Split {
            if self.find.focused() == FindPlace::Right {
                FindPlace::Right
            } else {
                FindPlace::Left
            }
        } else {
            FindPlace::Single
        };
        if let Some(center) = center {
            code.preview.source(center);
        }
        let selection = selection_query(center, code.painted_mode(mode), code.selection);
        self.find.on_action(&FindAction::Open { place, selection });
        code.focused = false;
    }

    /// Paints the open bar over its pane and applies what it reports.
    fn show_find_bar(
        &mut self,
        ui: &mut egui::Ui,
        center: Option<&SourceDocument>,
        mode: DiffMode,
    ) {
        if !self.find.is_open() || center.is_none() {
            self.find.on_report(&FindReport::default(), 0);
            return;
        }
        self.ensure_find_cache(center, mode, ui.ctx());
        let (mut report, count) = {
            let place = self.find.bar_place();
            let count = self
                .find_cache
                .as_ref()
                .map_or(0, |cache| cache.matches.hits.len());
            let label = self
                .find_cache
                .as_ref()
                .map(|cache| cache.matches.label(self.find.cursor_on(place)));
            let anchor = self.find_frame.map(|frame| frame.pane(place.side()));
            let model = anchor.and_then(|anchor| self.find.model(&[], anchor));
            let report = model.map(|mut model| {
                let summary = crate::ui::find::bar::Summary {
                    count,
                    active_label: label,
                    pending: self.find_job.started,
                };
                model.clear_scrollbar = mode != DiffMode::Split || model.place == FindPlace::Right;
                ui.push_id(model.place, |ui| {
                    crate::ui::find::bar::show_summary(ui, &model, summary)
                })
                .inner
            });
            (report.unwrap_or_default(), count)
        };
        if !report.events.is_empty() {
            ui.ctx().request_repaint();
        }
        if self.find_job.started.is_some() {
            report.events.retain(|event| {
                if matches!(event, crate::ui::find::FindEvent::Step { .. }) {
                    self.find_job.steps.push(event.clone());
                    false
                } else {
                    true
                }
            });
        }
        self.find.on_report(&report, count);
    }

    /// Apply navigation against the same cache that supplies the painted matches.
    fn prepare_find_scroll(
        &mut self,
        center: Option<&SourceDocument>,
        mode: DiffMode,
        ctx: &egui::Context,
    ) -> (Option<usize>, Option<crate::ui::find::FindAnchor>) {
        if !self.ensure_find_cache(center, mode, ctx) {
            if self.find_job.started.is_none() {
                self.find.clamp_cursor(0);
            }
            return (None, None);
        }
        let hits = self
            .find_cache
            .as_ref()
            .map_or(&[][..], |cached| cached.matches.hits.as_slice());
        let count = hits.len();
        self.find.clamp_cursor(count);
        let active = self.find.paint_active(count);
        let scroll_row = self.find.take_scroll_row(hits);
        (active, scroll_row)
    }

    fn scroll_to_find(
        &self,
        code: &crate::ui::CodeState,
        anchor: crate::ui::find::FindAnchor,
    ) -> crate::ui::ScrollRequest {
        let mut request =
            crate::ui::ScrollRequest::row(anchor.line, crate::ui::ScrollPolicy::IfOffscreen);
        request.inner = self.find_inner(code, anchor);
        request
    }

    fn find_inner(&self, code: &crate::ui::CodeState, anchor: crate::ui::find::FindAnchor) -> f32 {
        let Some(cached) = &code.viewer_layout else {
            return 0.0;
        };
        if cached.key.wrap_mode == 0 {
            return 0.0;
        }
        let Some(text) = self
            .find_cache
            .as_ref()
            .map(|cached| cached.matches.label(anchor.index))
        else {
            return 0.0;
        };
        let columns = match cached.key.kind {
            crate::ui::LayoutKind::Split if anchor.side == 0 => cached.key.wrap_left,
            crate::ui::LayoutKind::Split => cached.key.wrap_right,
            _ => cached.key.wrap_full,
        };
        crate::ui::text_view::wrap_scroll_offset(
            text,
            columns,
            f32::from_bits(cached.key.wrap_pitch_bits),
            anchor.start,
        )
    }

    pub(in crate::ui) fn finish(&mut self, ui: &egui::Ui, code: &crate::ui::CodeState) {
        if let Some(icon) = self.find.hover_cursor() {
            ui.ctx().set_cursor_icon(icon);
        }
        if code.frame.pressed_inside
            && let Some(selection) = code.selection
        {
            self.find.focus_side(selection.display_pane.index());
        }
    }

    pub(in crate::ui) fn show(
        &mut self,
        ui: &mut egui::Ui,
        center: Option<&SourceDocument>,
        mode: DiffMode,
        code: &crate::ui::CodeState,
    ) -> (Option<usize>, Option<crate::ui::ScrollRequest>) {
        self.show_find_bar(ui, center, mode);
        let (active, anchor) = self.prepare_find_scroll(center, mode, ui.ctx());
        (active, anchor.map(|a| self.scroll_to_find(code, a)))
    }
}

impl crate::ui::ReviewApp {
    pub(super) fn take_project_search_shortcut(&mut self, ctx: &egui::Context) {
        let shift_cmd = egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT);
        let shift_ctrl = egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT);
        let pressed = ctx.input_mut(|input| {
            input.consume_key(shift_cmd, egui::Key::F)
                || input.consume_key(shift_ctrl, egui::Key::F)
        });
        if !pressed {
            return;
        }
        self.open_project_search();
    }

    pub(super) fn open_project_search(&mut self) {
        self.sidebar_hidden = false;
        self.sidebar_tab = crate::ui::sidebar::SidebarTab::Search;
        self.context_ui.expanded = false;
        self.fullscreen = crate::ui::Fullscreen::Off;
        self.project_search.focus = crate::ui::project_search::FocusRequest::Query;
        self.code.focused = false;
        let selection = if self.in_review() {
            self.pulls.menu_selection()
        } else if self.internal_page().is_none() {
            selection_query(
                self.session.as_ref().map(|s| &s.center),
                self.painted_diff_mode(),
                self.code.selection,
            )
        } else {
            None
        };
        if let Some(selection) = selection
            && self.project_search.query != selection
        {
            self.project_search.query = selection;
            self.start_project_search();
        } else if !self.project_search.query.is_empty()
            && self.project_search.searched_query != self.project_search.query
            && self.project_search.wait.is_none()
        {
            self.start_project_search();
        }
    }

    pub(super) fn sync_find_view(&mut self) {
        self.search.sync_view(
            self.session.as_ref().map(|s| &s.center),
            self.painted_diff_mode(),
        );
    }

    pub(super) fn poll_find(&mut self) {
        self.search.poll_find();
    }

    pub(super) fn take_find_shortcut(&mut self, ctx: &egui::Context) {
        if self.internal_page().is_none() {
            self.search.shortcut(
                ctx,
                self.painted_diff_mode(),
                self.session.as_ref().map(|s| &s.center),
                &mut self.code,
            );
        }
    }

    pub(super) fn open_find_here(&mut self) {
        self.search.open(
            self.diff_mode,
            self.session.as_ref().map(|s| &s.center),
            &mut self.code,
        );
    }

    pub(in crate::ui) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        self.search.find.is_open()
            && self
                .search
                .find
                .edit_id()
                .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)))
    }
}

/// Matches and captured line labels on the side the bar is open on. Split view drops the other pane.
#[cfg(test)]
fn search_on_side(
    center: &SourceDocument,
    mode: DiffMode,
    query: &str,
    case: CaseMatching,
    side: u8,
) -> SearchMatches {
    search_cancellable(
        center,
        mode,
        query,
        case,
        side,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

fn search_cancellable(
    center: &SourceDocument,
    mode: DiffMode,
    query: &str,
    case: CaseMatching,
    side: u8,
    cancel: &std::sync::atomic::AtomicBool,
) -> SearchMatches {
    let side = u8::from(side == 1);
    let cells = painted_cells(center, mode)
        .take_while(|_| !cancel.load(std::sync::atomic::Ordering::Relaxed))
        .filter(|cell| mode != DiffMode::Split || cell.1 == side);
    crate::ui::find::search_with_lines(cells, query, case)
}

#[cfg(test)]
fn hits_on_side(
    center: &SourceDocument,
    mode: DiffMode,
    query: &str,
    case: CaseMatching,
    side: u8,
) -> Vec<crate::ui::find::TextHit> {
    search_on_side(center, mode, query, case, side).hits
}

#[cfg(test)]
mod tests {
    use super::CaseMatching;
    use super::hits_on_side;
    use super::search_on_side;
    use crate::ui::DiffMode;
    use crate::ui::SourceDocument;
    use crate::ui::find::FindAction;
    use crate::ui::find::FindEvent;
    use crate::ui::find::FindPlace;
    use crate::ui::find::FindState;
    use crate::ui::text_view::line_at;

    fn file(lines: &[&str]) -> SourceDocument {
        SourceDocument::file(
            "src/a.rs".to_owned(),
            lines
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>(),
            crate::ui::FileExtent::Full,
        )
    }

    fn diff(text: &str) -> SourceDocument {
        SourceDocument::diff(
            "src/a.rs".to_owned(),
            crate::diff::parse_unified(text),
            crate::ui::DiffOrigin::Gitoxide,
        )
    }

    fn char_slice(text: &str, start: usize, end: usize) -> String {
        text.chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect()
    }

    #[test]
    fn local_find_and_project_search_share_the_seed_and_keep_it_without_selection() {
        let dir = crate::test_support::TempDir::with_files("find-seed", &[("a.rs", "λ東é!")]);
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            crate::symbols::SymbolIndex::default(),
            "a.rs",
            "λ東é!",
        ));
        app.diff_mode = DiffMode::Unified;
        app.code.selection = Some(crate::ui::text_view::span_selection(
            "λ東é!",
            1,
            3,
            0,
            crate::ui::CodePane::Single,
        ));
        for _ in 0..2 {
            app.open_find_here();
            assert_eq!(app.search.find.query_on(FindPlace::Single), "東é");
            app.open_project_search();
            assert_eq!(app.project_search.query, "東é");
            app.code.selection = None;
        }
    }

    #[test]
    fn menu_find_reads_the_painted_pane_while_split_closes() {
        let mut code = crate::ui::CodeState::default();
        code.split_reveal.advance(0.0, 1.0);
        code.split_reveal.advance(0.1, 0.0);
        code.selection = Some(crate::ui::text_view::span_selection(
            "left",
            0,
            4,
            0,
            crate::ui::CodePane::Single,
        ));
        let center = diff("@@ -1 +1 @@\n-left\n+right\n");
        let mut search = super::DocumentFind::default();
        search.open(DiffMode::Unified, Some(&center), &mut code);
        assert_eq!(search.find.query_on(FindPlace::Single), "left");
    }

    #[test]
    fn opening_find_restores_the_source_view_for_the_bar() {
        let center = SourceDocument::file(
            "notes.md".into(),
            vec!["# Notes".to_owned()],
            crate::ui::FileExtent::Full,
        );
        let mut code = crate::ui::CodeState::default();
        code.preview.toggle(&center);
        let mut search = super::DocumentFind::default();
        search.open(DiffMode::Unified, Some(&center), &mut code);
        assert!(!code.preview.active(&center));
    }

    #[test]
    fn find_start_in_a_file_reports_both_hits_on_row_zero() {
        let center = file(&["let start = left.start"]);
        let found = hits_on_side(
            &center,
            DiffMode::Unified,
            "start",
            CaseMatching::Sensitive,
            0,
        );
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].row, 0);
        assert_eq!(found[0].side, 0);
        assert_eq!(found[0].start, 4);
        assert_eq!(found[1].start, 17);
    }

    #[test]
    fn forward_and_back_wrap_on_that_sides_matches() {
        let center = diff(
            "\
@@ -1,4 +1,4 @@
 alpha one
-alpha left
+alpha right
 alpha two
",
        );
        let mode = DiffMode::Split;
        let left = hits_on_side(&center, mode, "alpha", CaseMatching::Sensitive, 0);
        let right = hits_on_side(&center, mode, "alpha", CaseMatching::Sensitive, 1);
        assert_eq!(left.len(), 3);
        assert_eq!(right.len(), 3);
        assert!(left.iter().all(|hit| hit.side == 0));
        assert!(right.iter().all(|hit| hit.side == 1));
        assert_eq!(
            hits_on_side(&center, mode, "left", CaseMatching::Sensitive, 1),
            Vec::new()
        );
        assert_eq!(
            hits_on_side(&center, mode, "left", CaseMatching::Sensitive, 0).len(),
            1
        );
        assert_eq!(
            hits_on_side(&center, mode, "right", CaseMatching::Sensitive, 0),
            Vec::new()
        );
        assert_eq!(
            hits_on_side(&center, mode, "right", CaseMatching::Sensitive, 1).len(),
            1
        );

        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Left,
            selection: None,
        });
        find.on_event(&FindEvent::Query("alpha".to_owned()), 0);
        find.on_event(&FindEvent::Step { backward: false }, left.len());
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        find.on_action(&FindAction::Open {
            place: FindPlace::Right,
            selection: None,
        });
        find.on_event(&FindEvent::Query("alpha".to_owned()), 0);
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.query_on(FindPlace::Left), "alpha");
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        for expected in [1, 2, 0] {
            find.on_event(&FindEvent::Step { backward: false }, right.len());
            assert_eq!(find.cursor_on(FindPlace::Right), expected);
        }
        find.on_event(&FindEvent::Step { backward: true }, right.len());
        assert_eq!(find.cursor_on(FindPlace::Right), 2);
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        assert_eq!(find.focused(), FindPlace::Right);
        assert_eq!(find.query_on(find.focused()), "alpha");
    }

    #[test]
    fn match_span_is_the_query_slice() {
        let center = file(&["let start = left.start", "return start;", "let café start"]);
        let mode = DiffMode::Unified;
        let hits = hits_on_side(&center, mode, "start", CaseMatching::Sensitive, 0);
        assert!(hits.len() > 2);
        let second = &hits[1];
        let line = line_at(&center, mode, second.row, second.side);
        assert_eq!(char_slice(line, second.start, second.end), "start");
        assert!(second.start > 0);
        assert_eq!(second.row, 0);
        let later = hits.iter().find(|hit| hit.row == 1).expect("second line");
        assert_eq!(
            char_slice(
                line_at(&center, mode, later.row, later.side),
                later.start,
                later.end
            ),
            "start"
        );
        let marked = hits.iter().find(|hit| hit.row == 2).expect("café line");
        let cafe = "let café start";
        assert_eq!(char_slice(cafe, marked.start, marked.end), "start");
        assert_ne!(marked.start, cafe.find("start").expect("byte index"));
    }

    #[test]
    fn unified_match_uses_the_painted_row_after_deletions() {
        let center = diff(
            "\
@@ -1,4 +1,3 @@
 keep
-removed alpha
 pre alpha mid
 tail alpha end
",
        );
        let mode = DiffMode::Unified;
        let hits = hits_on_side(&center, mode, "alpha", CaseMatching::Sensitive, 0);
        assert_eq!(hits.len(), 2);
        let second = &hits[1];
        let line = line_at(&center, mode, second.row, second.side);
        assert_eq!(line, "tail alpha end");
        assert_eq!(char_slice(line, second.start, second.end), "alpha");
        assert!(second.start > 0);
        assert_ne!(second.row, 1);
        let first = &hits[0];
        assert_eq!(
            line_at(&center, mode, first.row, first.side),
            "pre alpha mid"
        );
        assert_eq!(
            char_slice(
                line_at(&center, mode, first.row, first.side),
                first.start,
                first.end
            ),
            "alpha"
        );
        let captured = search_on_side(&center, mode, "alpha", CaseMatching::Sensitive, 0);
        assert_eq!(captured.hits, hits);
        for (index, hit) in captured.hits.iter().enumerate() {
            assert_eq!(
                captured.label(index),
                line_at(&center, mode, hit.row, hit.side)
            );
        }
    }

    #[test]
    #[ignore = "manual performance baseline"]
    fn perf_find_100k() {
        let center = SourceDocument::file(
            "large.rs".into(),
            vec!["let value = value + 1;".to_owned(); 100_000],
            crate::ui::FileExtent::Full,
        );
        crate::test_support::measure(
            "find_100k",
            || {
                search_on_side(
                    &center,
                    DiffMode::Unified,
                    "value",
                    CaseMatching::Insensitive,
                    0,
                )
            },
            |matches| assert_eq!(matches.hits.len(), 200_000),
        );
    }

    fn hit_count(app: &crate::ui::ReviewApp) -> usize {
        app.search
            .find_cache
            .as_ref()
            .expect("cached")
            .matches
            .hits
            .len()
    }

    fn ensure(app: &mut crate::ui::ReviewApp) -> bool {
        app.search.ensure_find_cache(
            app.session.as_ref().map(|s| &s.center),
            app.painted_diff_mode(),
            &egui::Context::default(),
        )
    }

    fn wait(app: &mut crate::ui::ReviewApp) {
        let start = std::time::Instant::now();
        while !ensure(app) {
            app.poll_find();
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn menu_next_while_searching_reveals_the_second_hit() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "alpha beta alpha",
        ));
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".into()),
        });
        assert!(!ensure(&mut app));
        app.project_event(
            &egui::Context::default(),
            crate::ui::project_menu::Event::Next,
            &mut Vec::new(),
        );
        wait(&mut app);
        assert_eq!(app.search.find.cursor_on(FindPlace::Single), 1);
    }

    #[test]
    fn a_pending_query_cannot_replace_a_newer_result() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "alpha beta beta",
        ));
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".into()),
        });
        assert!(!ensure(&mut app));
        app.search.find_job.started =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
        assert!(!ensure(&mut app));
        assert!(app.search.find_job.worker.is_some());
        app.search
            .find
            .on_event(&FindEvent::Query("beta".into()), 0);
        wait(&mut app);
        let cache = app.search.find_cache.expect("cached");
        assert_eq!(cache.key.query, "beta");
        assert_eq!(cache.matches.hits.len(), 2);
    }

    #[test]
    fn find_cache_reuses_results_across_frames_and_invalidates_on_input_change() {
        let diff_a = "\
@@ -1,4 +1,4 @@
 keep alpha
-old Alpha left
+new Alpha right
 tail alpha
";
        let diff_b = "\
@@ -1,2 +1,2 @@
 alpha only
-removed
+beta
";
        let mut app = crate::ui::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            std::path::PathBuf::from("."),
            crate::symbols::SymbolIndex::default(),
            "src/a.rs",
            "",
        );
        session.center = diff(diff_a);
        app.session = Some(session);
        app.diff_mode = DiffMode::Unified;

        // Closed find bar never runs a search.
        app.sync_find_view();
        let _ = ensure(&mut app);
        assert_eq!(app.search.find_recomputes, 0);

        // Open find bar and enter a query: first frame computes once, subsequent
        // frames reuse the cached result across sync_find_view + prepare_find_scroll.
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".to_owned()),
        });
        app.sync_find_view();
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, 1);

        let expected_unified = hit_count(&app);
        assert_eq!(expected_unified, 3);

        for _ in 0..5 {
            app.sync_find_view();
            wait(&mut app);
        }
        assert_eq!(app.search.find_recomputes, 1);

        // Case-sensitivity toggle invalidates cache once.
        app.search
            .find
            .on_event(&FindEvent::Case(true), expected_unified);
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, 2);
        assert_eq!(hit_count(&app), 2);

        // Query edit invalidates cache once.
        app.search
            .find
            .on_event(&FindEvent::Query("Alpha".to_owned()), 2);
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, 3);
        assert_eq!(hit_count(&app), 1);

        // Switching to split mode and searching each pane invalidates cleanly.
        app.diff_mode = DiffMode::Split;
        app.sync_find_view();
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Left,
            selection: Some("left".to_owned()),
        });
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, 4);
        assert_eq!(hit_count(&app), 1);
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Right,
            selection: Some("left".to_owned()),
        });
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, 5);
        assert_eq!(hit_count(&app), 0);

        // Replacing center content on the same path bumps center_id and invalidates.
        app.diff_mode = DiffMode::Unified;
        app.sync_find_view();
        app.search.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".to_owned()),
        });
        wait(&mut app);
        let before_reload = app.search.find_recomputes;
        app.session.as_mut().expect("session").center = diff(diff_b);
        wait(&mut app);
        assert_eq!(app.search.find_recomputes, before_reload + 1);
        assert_eq!(hit_count(&app), 1);

        // Closing find clears the cache and stops recomputing.
        app.search.find.on_event(&FindEvent::Close, 1);
        let _ = ensure(&mut app);
        assert!(app.search.find_cache.is_none());
        assert_eq!(app.search.find_recomputes, before_reload + 1);
    }
}
