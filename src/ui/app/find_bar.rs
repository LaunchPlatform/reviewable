//! Glue between the find bar model and the open diff or file.

use crate::ui::Center;
use crate::ui::DiffMode;
use crate::ui::find::CaseMatching;
use crate::ui::find::FindAction;
use crate::ui::find::FindMatch;
use crate::ui::find::FindPlace;
use crate::ui::find::TextHit;
use crate::ui::text_view::line_at;
use crate::ui::text_view::painted_cells;

struct FindSnap<'a> {
    key: String,
    split: bool,
    hits: Vec<TextHit>,
    labels: Vec<&'a str>,
}

impl crate::ui::ReviewApp {
    /// The only Session read for the find bar. Hits and labels borrow the open file.
    fn find_model(&self) -> FindSnap<'_> {
        let split = self.diff_mode == DiffMode::Split;
        let Some(session) = &self.session else {
            return FindSnap {
                key: String::new(),
                split,
                hits: Vec::new(),
                labels: Vec::new(),
            };
        };
        let key = crate::ui::text_view::view_key(session, self.diff_mode);
        if !self.find.is_open() {
            return FindSnap {
                key,
                split,
                hits: Vec::new(),
                labels: Vec::new(),
            };
        }
        let place = self.find.bar_place();
        let query = self.find.query_on(place);
        let case = if self.find.case_on(place) {
            CaseMatching::Sensitive
        } else {
            CaseMatching::Insensitive
        };
        let hits = hits_on_side(&session.center, self.diff_mode, query, case, place.side());
        let mode = self.diff_mode;
        let labels = hits
            .iter()
            .map(|hit| line_at(&session.center, mode, hit.row, hit.side))
            .collect();
        FindSnap {
            key,
            split,
            hits,
            labels,
        }
    }

    pub(super) fn sync_find_view(&mut self) {
        let (key, split, changed) = {
            let snap = self.find_model();
            let changed = !self.find.same_view(&snap.key);
            (snap.key, snap.split, changed)
        };
        if changed {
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
        let pressed = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        });
        if !pressed {
            return;
        }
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
        let (report, count) = {
            let snap = self.find_model();
            let matches: Vec<FindMatch<'_>> = snap
                .labels
                .iter()
                .copied()
                .map(|label| FindMatch { label })
                .collect();
            let place = self.find.bar_place();
            let anchor = self.find_frame.map(|frame| frame.pane(place.side()));
            let model = anchor.and_then(|anchor| self.find.model(&matches, anchor));
            let report = model.map(|mut model| {
                model.clear_scrollbar =
                    self.diff_mode != DiffMode::Split || model.place == FindPlace::Right;
                ui.push_id(model.place, |ui| crate::ui::find::show(ui, &model))
                    .inner
            });
            (report.unwrap_or_default(), matches.len())
        };
        self.find.on_report(&report, count);
    }

    /// Next and previous update the cursor through `apply`. Scroll uses the row the text view already takes.
    pub(super) fn find_scroll(&mut self) -> (Vec<TextHit>, Option<usize>, Option<u32>) {
        let hits = self.find_model().hits;
        let count = hits.len();
        self.find.clamp_cursor(count);
        let active = self.find.paint_active(count);
        let scroll_row = self.find.take_scroll_row(&hits);
        (hits, active, scroll_row)
    }

    pub(in crate::ui) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        self.find.is_open()
            && self
                .find
                .edit_id()
                .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)))
    }
}

/// Matches on the side the bar is open on. Split view drops the other pane.
fn hits_on_side(
    center: &Center,
    mode: DiffMode,
    query: &str,
    case: CaseMatching,
    side: u8,
) -> Vec<TextHit> {
    let side = u8::from(side == 1);
    let cells =
        painted_cells(center, mode).filter(|cell| mode != DiffMode::Split || cell.1 == side);
    crate::ui::find::search(cells, query, case)
}

#[cfg(test)]
mod tests {
    use super::CaseMatching;
    use super::hits_on_side;
    use crate::ui::Center;
    use crate::ui::DiffMode;
    use crate::ui::find::FindAction;
    use crate::ui::find::FindEvent;
    use crate::ui::find::FindPlace;
    use crate::ui::find::FindState;
    use crate::ui::text_view::line_at;

    fn file(lines: &[&str]) -> Center {
        Center::File {
            path: "src/a.rs".to_owned(),
            lines: std::sync::Arc::from(
                lines
                    .iter()
                    .map(|line| (*line).to_owned())
                    .collect::<Vec<_>>(),
            ),
            truncated: false,
        }
    }

    fn diff(text: &str) -> Center {
        Center::Diff {
            path: "src/a.rs".to_owned(),
            parsed: crate::diff::parse_unified(text),
            fallback: false,
        }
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
    }
}
