//! Find in the diff or file already loaded. This does not call git.

use super::Center;
use super::DiffMode;
use crate::diff::LineKind;

#[derive(Default)]
pub(super) struct FindBar {
    open: bool,
    query: String,
    case_sensitive: bool,
    active: usize,
    pending_scroll: bool,
    request_focus: bool,
    edit_id: Option<egui::Id>,
    view_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TextHit {
    pub(super) row: usize,
    pub(super) side: u8,
    pub(super) start: usize,
    pub(super) end: usize,
}

#[derive(Default)]
pub(super) struct FindShown {
    pub(super) hits: Vec<TextHit>,
    pub(super) active: Option<usize>,
    pub(super) scroll_row: Option<u32>,
}

/// Literal matches of `query` in `text`. Indexes are Unicode scalar values.
/// An empty query matches nothing. Matches do not overlap.
pub(super) fn find_in_line(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    if needle.len() > hay.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut index = 0;
    while index + needle.len() <= hay.len() {
        let matched = hay[index..index + needle.len()]
            .iter()
            .zip(&needle)
            .all(|(left, right)| same_char(*left, *right, case_sensitive));
        if matched {
            hits.push((index, index + needle.len()));
            index += needle.len();
        } else {
            index += 1;
        }
    }
    hits
}

pub(super) fn next_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    current.saturating_add(1) % count
}

pub(super) fn prev_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    if current == 0 || current >= count {
        count - 1
    } else {
        current - 1
    }
}

pub(super) fn match_label(active: usize, count: usize) -> String {
    if count == 0 {
        return "0 of 0".to_owned();
    }
    let shown = active.saturating_add(1).min(count);
    format!("{shown} of {count}")
}

pub(super) fn find_in_center(
    center: &Center,
    mode: DiffMode,
    query: &str,
    case_sensitive: bool,
) -> Vec<TextHit> {
    let mut hits = Vec::new();
    visit_cells(center, mode, |row, side, text| {
        for (start, end) in find_in_line(text, query, case_sensitive) {
            hits.push(TextHit {
                row,
                side,
                start,
                end,
            });
        }
    });
    hits
}

fn same_char(left: char, right: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        left == right
    } else {
        left.eq_ignore_ascii_case(&right)
    }
}

fn scroll_index(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX - 1).saturating_add(1)
}

/// Cells the text view paints, in that order. Split searches both panes.
fn visit_cells(center: &Center, mode: DiffMode, mut visit: impl FnMut(usize, u8, &str)) {
    match center {
        Center::None => {}
        Center::File { lines, .. } => {
            for (row, line) in lines.iter().enumerate() {
                visit(row, 0, line);
            }
        }
        Center::Diff { parsed, .. } => {
            if mode == DiffMode::Split {
                for (row, split) in parsed.rows.iter().enumerate() {
                    if matches!(split.left_kind, Some(LineKind::Hunk)) {
                        if let Some(text) = split.left_text.as_deref() {
                            visit(row, 0, text);
                        }
                    } else {
                        if let Some(text) = split.left_text.as_deref() {
                            visit(row, 0, text);
                        }
                        if let Some(text) = split.right_text.as_deref() {
                            visit(row, 1, text);
                        }
                    }
                }
            } else {
                for (row, line) in parsed.lines.iter().enumerate() {
                    visit(row, 0, line.text.as_str());
                }
            }
        }
    }
}

fn take_enter(ui: &mut egui::Ui) -> Option<bool> {
    let mut shift = None;
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if modifiers.ctrl || modifiers.command || modifiers.mac_cmd || modifiers.alt {
                return true;
            }
            if shift.is_none() {
                shift = Some(modifiers.shift);
            }
            false
        });
    });
    shift
}

impl super::ReviewApp {
    pub(super) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        self.find
            .edit_id
            .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)))
    }

    pub(super) fn take_find_shortcut(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        });
        if !pressed {
            return;
        }
        let was_open = self.find.open;
        self.find.open = true;
        self.find.request_focus = true;
        if !was_open && !self.find.query.is_empty() {
            self.find.pending_scroll = true;
        }
    }

    pub(super) fn show_find_bar(&mut self, ui: &mut egui::Ui) -> FindShown {
        if !self.find.open {
            return FindShown::default();
        }
        self.sync_find_view();
        let blocked = self.find_keys_blocked(ui.ctx());
        let mut edited = false;
        let mut close = false;
        let mut stepped: Option<bool> = None;
        let mut shown = FindShown::default();
        let width = (ui.available_width() * 0.45).clamp(120.0, 240.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Find");
                let id = egui::Id::unique("reviewable-find-query");
                if self.find.request_focus {
                    ui.memory_mut(|mem| mem.request_focus(id));
                }
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.find.query)
                        .id(id)
                        .desired_width(width)
                        .hint_text("Find in this file")
                        .return_key(None),
                );
                self.find.edit_id = Some(response.id);
                if response.changed() {
                    edited = true;
                }
                if self.find.request_focus {
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                        state.cursor.set_char_range(Some(
                            egui::text::CCursorRange::select_all_str(&self.find.query),
                        ));
                        state.store(ui.ctx(), id);
                    }
                    self.find.request_focus = false;
                }
                if ui
                    .selectable_label(self.find.case_sensitive, "Aa")
                    .on_hover_text("Match case")
                    .clicked()
                {
                    self.find.case_sensitive = !self.find.case_sensitive;
                    edited = true;
                }
                if !blocked {
                    stepped = take_enter(ui);
                    if ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    }) {
                        close = true;
                    }
                }
                let hits = self.current_hits();
                self.note_find_edit(edited, stepped, &hits);
                let active = (!hits.is_empty()).then_some(self.find.active);
                if !self.find.query.is_empty() {
                    ui.label(egui::RichText::new(match_label(self.find.active, hits.len())).weak());
                }
                if ui.small_button("×").on_hover_text("Close find").clicked() {
                    close = true;
                }
                let scroll_row = self.take_find_scroll(&hits);
                shown = FindShown {
                    hits,
                    active,
                    scroll_row,
                };
            });
        });
        ui.add_space(4.0);
        if close {
            self.find.open = false;
            self.find.pending_scroll = false;
            self.find.request_focus = false;
            return FindShown::default();
        }
        shown
    }

    fn sync_find_view(&mut self) {
        let key = self
            .session
            .as_ref()
            .map(|session| super::text_view::view_key(session, self.diff_mode))
            .unwrap_or_default();
        if self.find.view_key == key {
            return;
        }
        self.find.view_key = key;
        self.find.active = 0;
        if !self.find.query.is_empty() {
            self.find.pending_scroll = true;
        }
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

    fn current_hits(&self) -> Vec<TextHit> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        find_in_center(
            &session.center,
            self.diff_mode,
            &self.find.query,
            self.find.case_sensitive,
        )
    }

    fn note_find_edit(&mut self, edited: bool, stepped: Option<bool>, hits: &[TextHit]) {
        if hits.is_empty() {
            self.find.active = 0;
        } else if self.find.active >= hits.len() {
            self.find.active = hits.len() - 1;
        }
        if edited {
            self.find.active = 0;
            self.find.pending_scroll = !hits.is_empty();
        } else if let Some(shift) = stepped
            && !hits.is_empty()
        {
            self.find.active = if shift {
                prev_match(hits.len(), self.find.active)
            } else {
                next_match(hits.len(), self.find.active)
            };
            self.find.pending_scroll = true;
        }
    }

    fn take_find_scroll(&mut self, hits: &[TextHit]) -> Option<u32> {
        if !self.find.pending_scroll || hits.is_empty() {
            self.find.pending_scroll = false;
            return None;
        }
        self.find.pending_scroll = false;
        let index = self.find.active.min(hits.len() - 1);
        Some(scroll_index(hits[index].row))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn find_start_reports_two_hits_and_next_wraps() {
        let text = "let start = left.start";
        let hits = super::find_in_line(text, "start", true);
        assert_eq!(hits, vec![(4, 9), (17, 22)]);
        assert_eq!(&text[hits[0].0..hits[0].1], "start");
        assert_eq!(&text[hits[1].0..hits[1].1], "start");
        let mut at = 0;
        at = super::next_match(hits.len(), at);
        assert_eq!(at, 1);
        at = super::next_match(hits.len(), at);
        assert_eq!(at, 0);
        assert_eq!(super::prev_match(hits.len(), 0), 1);

        let center = super::super::Center::File {
            path: "src/a.rs".to_owned(),
            lines: vec![text.to_owned()],
            truncated: false,
        };
        let found = super::find_in_center(&center, super::super::DiffMode::Unified, "start", true);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].row, 0);
        assert_eq!(found[0].side, 0);
        assert_eq!(found[0].start, 4);
        assert_eq!(found[1].start, 17);
    }
}
