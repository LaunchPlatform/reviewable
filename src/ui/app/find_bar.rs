//! Glue between the find bar model and the open diff or file.

use crate::ui::Center;
use crate::ui::DiffMode;
use crate::ui::find::FindMatch;
use crate::ui::find::FindModel;
use crate::ui::find::FindOut;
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
        let case_sensitive = self.find.case_on(place);
        let hits = hits_on_side(
            &session.center,
            self.diff_mode,
            query,
            case_sensitive,
            place.side(),
        );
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
            crate::ui::find::apply(&mut self.find, &FindOut::View { key, split });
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
        crate::ui::find::apply(&mut self.find, &FindOut::Open { place, selection });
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

    pub(super) fn collect_find_events(&mut self, ui: &mut egui::Ui) -> Vec<FindOut> {
        let Some(place) = self.find.showing() else {
            self.find.clear_bar_chrome();
            return Vec::new();
        };
        let snap = self.find_model();
        let matches: Vec<FindMatch<'_>> = snap
            .labels
            .iter()
            .copied()
            .map(|label| FindMatch { label })
            .collect();
        let blocked = self.find_keys_blocked(ui.ctx());
        let anchor = self.find_frame.map(|frame| frame.pane(place.side()));
        let model = FindModel {
            open: true,
            query: self.find.query_on(place),
            place,
            active: self.find.cursor_on(place),
            matches: &matches,
            anchor,
            case_sensitive: self.find.case_on(place),
            request_focus: self.find.wants_focus(),
            keys_blocked: blocked,
            clear_scrollbar: self.diff_mode != DiffMode::Split || place == FindPlace::Right,
        };
        ui.push_id(place, |ui| crate::ui::find::show(ui, &model))
            .inner
    }

    pub(super) fn apply_find_events(&mut self, events: &[FindOut]) {
        let closing = events.iter().any(|event| matches!(event, FindOut::Close));
        let mut saw_region = false;
        for event in events {
            if closing && matches!(event, FindOut::Region { .. }) {
                continue;
            }
            if matches!(event, FindOut::Region { .. }) {
                saw_region = true;
            }
            crate::ui::find::apply(&mut self.find, event);
        }
        if closing || !saw_region {
            self.find.clear_bar_chrome();
        }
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

    fn find_keys_blocked(&self, ctx: &egui::Context) -> bool {
        if ctx.any_popup_open() {
            return true;
        }
        ctx.memory(|mem| {
            self.path_edit_id.is_some_and(|id| mem.has_focus(id))
                || self.note_edit_id.is_some_and(|id| mem.has_focus(id))
        })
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
    case_sensitive: bool,
    side: u8,
) -> Vec<TextHit> {
    let side = u8::from(side == 1);
    let cells =
        painted_cells(center, mode).filter(|cell| mode != DiffMode::Split || cell.1 == side);
    crate::ui::find::search(cells, query, case_sensitive)
}

#[cfg(test)]
mod tests {
    use super::hits_on_side;
    use crate::ui::Center;
    use crate::ui::DiffMode;
    use crate::ui::find::FindOut;
    use crate::ui::find::FindPlace;
    use crate::ui::find::FindState;
    use crate::ui::find::apply;
    use crate::ui::text_view::line_at;

    fn file(lines: &[&str]) -> Center {
        Center::File {
            path: "src/a.rs".to_owned(),
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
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
        let found = hits_on_side(&center, DiffMode::Unified, "start", true, 0);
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
        let left = hits_on_side(&center, mode, "alpha", true, 0);
        let right = hits_on_side(&center, mode, "alpha", true, 1);
        assert_eq!(left.len(), 3);
        assert_eq!(right.len(), 3);
        assert!(left.iter().all(|hit| hit.side == 0));
        assert!(right.iter().all(|hit| hit.side == 1));
        assert!(hits_on_side(&center, mode, "left", true, 1).is_empty());
        assert_eq!(hits_on_side(&center, mode, "left", true, 0).len(), 1);
        assert!(hits_on_side(&center, mode, "right", true, 0).is_empty());
        assert_eq!(hits_on_side(&center, mode, "right", true, 1).len(), 1);

        let mut find = FindState::default();
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Left,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        apply(&mut find, &FindOut::Next { count: left.len() });
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Right,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.query_on(FindPlace::Left), "alpha");
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        for expected in [1, 2, 0] {
            apply(&mut find, &FindOut::Next { count: right.len() });
            assert_eq!(find.cursor_on(FindPlace::Right), expected);
        }
        apply(&mut find, &FindOut::Previous { count: right.len() });
        assert_eq!(find.cursor_on(FindPlace::Right), 2);
        assert_eq!(find.cursor_on(FindPlace::Left), 1);
        assert_eq!(find.focused(), FindPlace::Right);
        assert_eq!(find.query_on(find.focused()), "alpha");
    }

    #[test]
    fn match_span_is_the_query_slice() {
        let center = file(&["let start = left.start", "return start;", "let café start"]);
        let mode = DiffMode::Unified;
        let hits = hits_on_side(&center, mode, "start", true, 0);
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
        let hits = hits_on_side(&center, mode, "alpha", true, 0);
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
