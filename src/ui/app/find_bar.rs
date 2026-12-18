//! Glue between the find bar model and the open diff or file.

use crate::ui::Center;
use crate::ui::DiffMode;
use crate::ui::FindCache;
use crate::ui::FindCacheKey;
use crate::ui::find::CaseMatching;
use crate::ui::find::FindAction;
use crate::ui::find::FindMatch;
use crate::ui::find::FindPlace;
use crate::ui::find::FindReport;
use crate::ui::find::SearchMatches;
use crate::ui::text_view::painted_cells;

impl crate::ui::ReviewApp {
    /// Ensures `self.find_cache` matches the current open find query, view,
    /// diff mode, and pane. Returns `true` when cached results are ready.
    pub(super) fn ensure_find_cache(&mut self) -> bool {
        if !self.find.is_open() {
            self.find_cache = None;
            return false;
        }
        let Some(session) = &self.session else {
            self.find_cache = None;
            return false;
        };
        let center_id = session.center.id();
        let mode = self.painted_diff_mode();
        let place = self.find.bar_place();
        let query = self.find.query_on(place);
        let case = if self.find.case_on(place) {
            CaseMatching::Sensitive
        } else {
            CaseMatching::Insensitive
        };
        let cache_hit = self.find_cache.as_ref().is_some_and(|cached| {
            cached.key.center_id == center_id
                && cached.key.mode == mode
                && cached.key.place == place
                && cached.key.case == case
                && cached.key.query == query
        });
        if cache_hit {
            return true;
        }
        let matches = search_on_side(&session.center, mode, query, case, place.side());
        self.find_cache = Some(FindCache {
            key: FindCacheKey {
                center_id,
                mode,
                place,
                query: query.to_owned(),
                case,
            },
            matches,
        });
        #[cfg(test)]
        {
            self.find_recomputes += 1;
        }
        true
    }

    pub(super) fn sync_find_view(&mut self) {
        let mode = self.painted_diff_mode();
        let split = mode == DiffMode::Split;
        let key = self.session.as_ref().map_or_else(String::new, |session| {
            crate::ui::text_view::view_key(session, mode)
        });
        if !self.find.same_view(&key) {
            self.find.on_action(&FindAction::View { key, split });
        }
    }

    pub(super) fn take_global_search_shortcut(&mut self, ctx: &egui::Context) {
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
        self.side_tab = crate::ui::sidebar::SideTab::Search;
        self.explain_ui.expanded = false;
        self.zen_fullscreen = crate::ui::ZenFullscreen::Off;
        self.global_search.focus = crate::ui::global_search::FocusRequest::Query;
        self.code.focused = false;
        if let Some(selection) = self.find_selection_query()
            && self.global_search.query != selection
        {
            self.global_search.query = selection;
            self.start_global_search();
        } else if !self.global_search.query.is_empty()
            && self.global_search.searched_query != self.global_search.query
            && self.search_wait.is_none()
        {
            self.start_global_search();
        }
    }

    pub(super) fn take_find_shortcut(&mut self, ctx: &egui::Context) {
        if self.settings_tab_active() {
            return;
        }
        let pressed = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        });
        if !pressed {
            return;
        }
        self.open_find_here();
    }

    pub(super) fn open_find_here(&mut self) {
        let place = if self.diff_mode == DiffMode::Split {
            if self.find.focused() == FindPlace::Right {
                FindPlace::Right
            } else {
                FindPlace::Left
            }
        } else {
            FindPlace::Single
        };
        let selection = self.find_selection_query();
        self.find.on_action(&FindAction::Open { place, selection });
        self.code.focused = false;
    }

    /// Selected code for the find shortcut. A caret with no range leaves the query alone.
    fn find_selection_query(&self) -> Option<String> {
        let selection = self.code.selection?;
        if !crate::ui::text_view::selection_nonempty(Some(selection)) {
            return None;
        }
        let session = self.session.as_ref()?;
        let text = crate::ui::text_view::selected_text(session, self.diff_mode, selection);
        let line = text.split(['\n', '\r']).next().unwrap_or("");
        if line.is_empty() {
            None
        } else {
            Some(line.to_owned())
        }
    }

    /// Paints the open bar over its pane and applies what it reports.
    pub(super) fn show_find_bar(&mut self, ui: &mut egui::Ui) {
        if !self.ensure_find_cache() {
            self.find.on_report(&FindReport::default(), 0);
            return;
        }
        let (report, count) = {
            let matches: Vec<FindMatch<'_>> = self
                .find_cache
                .as_ref()
                .map(|cached| {
                    (0..cached.matches.hits.len())
                        .map(|index| FindMatch {
                            label: cached.matches.label(index),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let place = self.find.bar_place();
            let anchor = self.find_frame.map(|frame| frame.pane(place.side()));
            let model = anchor.and_then(|anchor| self.find.model(&matches, anchor));
            let report = model.map(|mut model| {
                model.clear_scrollbar =
                    self.painted_diff_mode() != DiffMode::Split || model.place == FindPlace::Right;
                ui.push_id(model.place, |ui| crate::ui::find::show(ui, &model))
                    .inner
            });
            (report.unwrap_or_default(), matches.len())
        };
        self.find.on_report(&report, count);
    }

    /// Next and previous update the cursor through `apply`. Scroll uses the row
    /// the text view already takes. Callers borrow `self.find_cache` for hits.
    pub(super) fn prepare_find_scroll(&mut self) -> (Option<usize>, Option<u32>) {
        if !self.ensure_find_cache() {
            self.find.clamp_cursor(0);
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

    pub(in crate::ui) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        self.find.is_open()
            && self
                .find
                .edit_id()
                .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)))
    }
}

/// Matches and captured line labels on the side the bar is open on. Split view drops the other pane.
fn search_on_side(
    center: &Center,
    mode: DiffMode,
    query: &str,
    case: CaseMatching,
    side: u8,
) -> SearchMatches {
    let side = u8::from(side == 1);
    let cells =
        painted_cells(center, mode).filter(|cell| mode != DiffMode::Split || cell.1 == side);
    crate::ui::find::search_with_lines(cells, query, case)
}

#[cfg(test)]
fn hits_on_side(
    center: &Center,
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
    use crate::ui::Center;
    use crate::ui::DiffMode;
    use crate::ui::find::FindAction;
    use crate::ui::find::FindEvent;
    use crate::ui::find::FindPlace;
    use crate::ui::find::FindState;
    use crate::ui::text_view::line_at;

    fn file(lines: &[&str]) -> Center {
        Center::file(
            "src/a.rs".to_owned(),
            lines
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>(),
            crate::ui::FileExtent::Full,
        )
    }

    fn diff(text: &str) -> Center {
        Center::diff(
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
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 0);

        // Open find bar and enter a query: first frame computes once, subsequent
        // frames reuse the cached result across sync_find_view + prepare_find_scroll.
        app.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".to_owned()),
        });
        app.sync_find_view();
        assert!(app.ensure_find_cache());
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 1);

        let expected_unified = app.find_cache.as_ref().expect("cached").matches.hits.len();
        assert_eq!(expected_unified, 3);

        for _ in 0..5 {
            app.sync_find_view();
            assert!(app.ensure_find_cache());
            let _ = app.prepare_find_scroll();
        }
        assert_eq!(app.find_recomputes, 1);

        // Case-sensitivity toggle invalidates cache once.
        app.find.on_event(&FindEvent::Case(true), expected_unified);
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 2);
        assert_eq!(
            app.find_cache.as_ref().expect("cached").matches.hits.len(),
            2
        );

        // Query edit invalidates cache once.
        app.find.on_event(&FindEvent::Query("Alpha".to_owned()), 2);
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 3);
        assert_eq!(
            app.find_cache.as_ref().expect("cached").matches.hits.len(),
            1
        );

        // Switching to split mode and searching each pane invalidates cleanly.
        app.diff_mode = DiffMode::Split;
        app.sync_find_view();
        app.find.on_action(&FindAction::Open {
            place: FindPlace::Left,
            selection: Some("left".to_owned()),
        });
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 4);
        assert_eq!(
            app.find_cache.as_ref().expect("cached").matches.hits.len(),
            1
        );
        app.find.on_action(&FindAction::Open {
            place: FindPlace::Right,
            selection: Some("left".to_owned()),
        });
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, 5);
        assert_eq!(
            app.find_cache.as_ref().expect("cached").matches.hits.len(),
            0
        );

        // Replacing center content on the same path bumps center_id and invalidates.
        app.diff_mode = DiffMode::Unified;
        app.sync_find_view();
        app.find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: Some("alpha".to_owned()),
        });
        let _ = app.prepare_find_scroll();
        let before_reload = app.find_recomputes;
        app.session.as_mut().expect("session").center = diff(diff_b);
        let _ = app.prepare_find_scroll();
        assert_eq!(app.find_recomputes, before_reload + 1);
        assert_eq!(
            app.find_cache.as_ref().expect("cached").matches.hits.len(),
            1
        );

        // Closing find clears the cache and stops recomputing.
        app.find.on_event(&FindEvent::Close, 1);
        let _ = app.prepare_find_scroll();
        assert!(app.find_cache.is_none());
        assert_eq!(app.find_recomputes, before_reload + 1);
    }
}
