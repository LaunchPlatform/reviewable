//! Glue between the find bar model and the open diff or file.

use crate::ui::DiffMode;
use crate::ui::find::FindMatch;
use crate::ui::find::FindModel;
use crate::ui::find::FindOut;
use crate::ui::find::FindPlace;

struct FindSnap<'a> {
    key: String,
    split: bool,
    hits: Vec<crate::ui::find::TextHit>,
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
        let side = crate::ui::find::place_side(place);
        let hits = crate::ui::find::hits_on_side(
            &session.center,
            self.diff_mode,
            query,
            case_sensitive,
            side,
        );
        let mode = self.diff_mode;
        let labels = hits
            .iter()
            .map(|hit| crate::ui::find::line_at(&session.center, mode, hit.row, hit.side))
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
        let anchor = self
            .find_frame
            .map(|frame| crate::ui::find::find_anchor(frame, crate::ui::find::place_side(place)));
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
    pub(super) fn find_scroll(
        &mut self,
    ) -> (Vec<crate::ui::find::TextHit>, Option<usize>, Option<u32>) {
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
