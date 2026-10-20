//! Find in the diff or file already loaded. This does not call git.
//!
//! `show` paints the floating bar and reports events. `apply` updates
//! [`FindState`]. The bar stays at the upper right of one code frame.

use super::Center;
use super::DiffMode;
use crate::diff::LineKind;
use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::try_icon;

/// Which code frame the bar belongs to. Single is the unified diff or a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FindPlace {
    #[default]
    Single,
    Left,
    Right,
}

/// One match the bar can paint. The label borrows the line already loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindMatch<'a> {
    pub label: &'a str,
}

/// Borrowed snapshot for one frame. The bar does not own the file.
#[derive(Clone, Copy, Debug)]
pub struct FindModel<'a> {
    pub open: bool,
    pub query: &'a str,
    pub place: FindPlace,
    pub active: usize,
    pub matches: &'a [FindMatch<'a>],
    /// Upper-right pane the bar floats in. The shell fills this from pane rects.
    pub anchor: Option<egui::Rect>,
    pub case_sensitive: bool,
    pub request_focus: bool,
    pub keys_blocked: bool,
    /// Unified view and the right pane sit beside the code scrollbar.
    pub clear_scrollbar: bool,
}

/// Events from the bar, plus the shell actions that change [`FindState`].
#[derive(Clone, Debug, PartialEq)]
pub enum FindOut {
    Query(String),
    Case(bool),
    Next {
        count: usize,
    },
    Previous {
        count: usize,
    },
    Close,
    /// Find shortcut. Opening one side clears the bar on the other.
    /// `selection` replaces the query when the code view has a range selected.
    Open {
        place: FindPlace,
        selection: Option<String>,
    },
    /// Code focus moved. The open bar stays where it is.
    Focus {
        place: FindPlace,
    },
    View {
        key: String,
        split: bool,
    },
    /// The text field took the focus the shell asked for.
    Focused,
    Region {
        rect: egui::Rect,
        cursor: Option<egui::CursorIcon>,
        edit_id: egui::Id,
    },
}

#[derive(Default)]
struct FindPane {
    query: String,
    case_sensitive: bool,
    active: usize,
}

/// Open flag, per-side query, match cursor, and which side is showing the bar.
#[derive(Default)]
pub struct FindState {
    panes: [FindPane; 2],
    showing: Option<FindPlace>,
    focused: FindPlace,
    split: bool,
    request_focus: bool,
    pending_scroll: bool,
    bar_rect: Option<egui::Rect>,
    hover_cursor: Option<egui::CursorIcon>,
    edit_id: Option<egui::Id>,
    view_key: String,
}

/// Code viewport from the previous frame. Split view stores each pane.
#[derive(Clone, Copy)]
pub(super) struct FindFrame {
    whole: egui::Rect,
    left: Option<egui::Rect>,
    right: Option<egui::Rect>,
}

impl FindFrame {
    pub(super) fn unified(viewport: egui::Rect) -> Self {
        Self {
            whole: viewport,
            left: None,
            right: None,
        }
    }

    pub(super) fn split(viewport: egui::Rect, left_width: f32) -> Self {
        let gap = super::text_view::SPLIT_GAP;
        let left_edge = (viewport.left() + left_width.max(0.0)).min(viewport.right());
        let right_edge = (left_edge + gap).min(viewport.right());
        Self {
            whole: viewport,
            left: Some(egui::Rect::from_min_max(
                viewport.left_top(),
                egui::pos2(left_edge, viewport.bottom()),
            )),
            right: Some(egui::Rect::from_min_max(
                egui::pos2(right_edge, viewport.top()),
                viewport.right_bottom(),
            )),
        }
    }
}

/// Upper-right pane the floating bar anchors to. Unified view uses the whole frame.
pub(super) fn find_anchor(frame: FindFrame, side: u8) -> egui::Rect {
    if side == 1 {
        frame.right.unwrap_or(frame.whole)
    } else if let (Some(left), Some(_)) = (frame.left, frame.right) {
        left
    } else {
        frame.whole
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TextHit {
    pub(super) row: usize,
    pub(super) side: u8,
    pub(super) start: usize,
    pub(super) end: usize,
}

pub(super) fn place_side(place: FindPlace) -> u8 {
    match place {
        FindPlace::Right => 1,
        FindPlace::Single | FindPlace::Left => 0,
    }
}

fn pane_index(place: FindPlace) -> usize {
    usize::from(place_side(place))
}

fn query_field_width(pane_width: f32) -> f32 {
    // Leave a strip of the top line visible beside the icon, buttons, count, and close.
    const CHROME: f32 = 210.0;
    const KEEP_LINE: f32 = 64.0;
    let fitted = pane_width - CHROME - KEEP_LINE;
    if fitted >= 64.0 {
        fitted.min(160.0)
    } else {
        64.0
    }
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

fn next_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    current.saturating_add(1) % count
}

fn prev_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    if current == 0 || current >= count {
        count - 1
    } else {
        current - 1
    }
}

fn match_label(active: usize, count: usize) -> String {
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

/// Matches the open side walks. Split view drops the other pane.
pub(super) fn hits_on_side(
    center: &Center,
    mode: DiffMode,
    query: &str,
    case_sensitive: bool,
    side: u8,
) -> Vec<TextHit> {
    let side = if side == 1 { 1 } else { 0 };
    find_in_center(center, mode, query, case_sensitive)
        .into_iter()
        .filter(|hit| mode != DiffMode::Split || hit.side == side)
        .collect()
}

/// Line text for a hit. Borrows the center. Does not copy the file.
pub(super) fn line_at(center: &Center, mode: DiffMode, row: usize, side: u8) -> &str {
    match center {
        Center::None => "",
        Center::File { lines, .. } => lines.get(row).map(String::as_str).unwrap_or(""),
        Center::Diff { parsed, .. } => {
            if mode == DiffMode::Split {
                let Some(split) = parsed.rows.get(row) else {
                    return "";
                };
                if side == 1 {
                    split.right_text.as_deref().unwrap_or("")
                } else {
                    split.left_text.as_deref().unwrap_or("")
                }
            } else {
                painted_unified_line(&parsed.lines, row).unwrap_or("")
            }
        }
    }
}

fn same_char(left: char, right: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        left == right
    } else {
        left.eq_ignore_ascii_case(&right)
    }
}

/// Review lines the unified column paints, in that order. Deleted lines are gutter marks.
fn painted_unified_lines(lines: &[crate::diff::DiffLine]) -> impl Iterator<Item = &str> {
    lines
        .iter()
        .filter(|line| line.kind != LineKind::Removed)
        .map(|line| line.text.as_str())
}

fn painted_unified_line(lines: &[crate::diff::DiffLine], row: usize) -> Option<&str> {
    painted_unified_lines(lines).nth(row)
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
                // Unified rows omit deletions. Searching `parsed.lines` paints
                // those columns on a later review line.
                for (row, text) in painted_unified_lines(&parsed.lines).enumerate() {
                    visit(row, 0, text);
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

fn phosphor_glyph(name: &str) -> Option<(char, egui::FontId)> {
    let icon = try_icon(Pack::Phosphor, name, Style::Regular, Size::Regular).ok()?;
    let glyph = char::from_u32(icon.codepoint)?;
    Some((
        glyph,
        egui::FontId::new(16.0, egui::FontFamily::Name(icon.family.into())),
    ))
}

fn step_button(
    ui: &mut egui::Ui,
    icon: &str,
    fallback: &str,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let response = if let Some((glyph, font)) = phosphor_glyph(icon) {
        ui.add_enabled(
            enabled,
            egui::Button::new(egui::RichText::new(glyph.to_string()).font(font)).small(),
        )
    } else {
        ui.add_enabled(enabled, egui::Button::new(fallback).small())
    };
    response
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl FindState {
    pub fn is_open(&self) -> bool {
        self.showing.is_some()
    }

    pub fn showing(&self) -> Option<FindPlace> {
        self.showing
    }

    pub fn focused(&self) -> FindPlace {
        self.focused
    }

    pub fn query_on(&self, place: FindPlace) -> &str {
        &self.panes[pane_index(place)].query
    }

    pub fn cursor_on(&self, place: FindPlace) -> usize {
        self.panes[pane_index(place)].active
    }

    pub fn case_on(&self, place: FindPlace) -> bool {
        self.panes[pane_index(place)].case_sensitive
    }

    pub fn wants_focus(&self) -> bool {
        self.request_focus
    }

    pub(super) fn bar_place(&self) -> FindPlace {
        self.showing.unwrap_or(self.focused)
    }

    pub(super) fn same_view(&self, key: &str) -> bool {
        self.view_key == key
    }

    pub(super) fn edit_id(&self) -> Option<egui::Id> {
        self.edit_id
    }

    pub(super) fn focus_side(&mut self, side: u8) {
        let place = if side == 1 {
            FindPlace::Right
        } else if self.split {
            FindPlace::Left
        } else {
            FindPlace::Single
        };
        apply(self, &FindOut::Focus { place });
    }

    pub(super) fn covers_pointer(&self, pos: egui::Pos2) -> bool {
        self.bar_rect
            .is_some_and(|rect| rect.expand(2.0).contains(pos))
    }

    pub(super) fn hover_cursor(&self) -> Option<egui::CursorIcon> {
        self.hover_cursor
    }

    pub(super) fn clear_bar_chrome(&mut self) {
        self.bar_rect = None;
        self.hover_cursor = None;
    }

    pub(super) fn clamp_cursor(&mut self, count: usize) {
        let Some(place) = self.showing else {
            return;
        };
        let pane = &mut self.panes[pane_index(place)];
        if count == 0 {
            pane.active = 0;
        } else if pane.active >= count {
            pane.active = count - 1;
        }
    }

    pub(super) fn paint_active(&self, count: usize) -> Option<usize> {
        let place = self.showing?;
        if count == 0 {
            None
        } else {
            Some(self.cursor_on(place).min(count - 1))
        }
    }

    pub(super) fn take_scroll_row(&mut self, hits: &[TextHit]) -> Option<u32> {
        if !self.pending_scroll || hits.is_empty() {
            self.pending_scroll = false;
            return None;
        }
        let Some(place) = self.showing else {
            self.pending_scroll = false;
            return None;
        };
        let index = self.cursor_on(place).min(hits.len() - 1);
        self.pending_scroll = false;
        Some(scroll_index(hits[index].row))
    }
}

/// Paints the floating bar. Widget state stays in egui memory, salted from `ui`.
pub fn show(ui: &mut egui::Ui, model: &FindModel<'_>) -> Vec<FindOut> {
    if !model.open {
        return Vec::new();
    }
    let Some(anchor) = model.anchor else {
        return Vec::new();
    };
    let bar_id = ui.make_persistent_id("find-bar");
    let mut edit_id = ui.make_persistent_id("find-query");
    let width = query_field_width(anchor.width());
    let inset_x = if model.clear_scrollbar { 14.0 } else { 8.0 };
    let origin = anchor.right_top() + egui::vec2(-inset_x, 4.0);
    let mut query = model.query.to_owned();
    let mut query_edited = false;
    let mut case_toggled = false;
    let mut close = false;
    let mut stepped = None;
    let mut cursor = None;
    let mut refocus = false;
    let shown = egui::Area::new(bar_id)
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .pivot(egui::Align2::RIGHT_TOP)
        .movable(false)
        .interactable(true)
        .constrain_to(anchor)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some((glyph, font)) = phosphor_glyph("magnifying-glass") {
                        ui.label(egui::RichText::new(glyph.to_string()).font(font));
                    } else {
                        ui.label("Find");
                    }
                    if model.request_focus {
                        ui.memory_mut(|mem| mem.request_focus(edit_id));
                    }
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut query)
                            .id(edit_id)
                            .desired_width(width)
                            .hint_text("Find in this file")
                            .return_key(None),
                    );
                    edit_id = response.id;
                    if response.changed() {
                        query_edited = true;
                    }
                    if response.hovered() {
                        cursor = Some(egui::CursorIcon::Text);
                    }
                    if model.request_focus {
                        response.request_focus();
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
                            state.cursor.set_char_range(Some(
                                egui::text::CCursorRange::select_all_str(&query),
                            ));
                            state.store(ui.ctx(), response.id);
                        }
                    }
                    let case = ui
                        .selectable_label(model.case_sensitive, "Aa")
                        .on_hover_text("Match case")
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if case.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if case.clicked() {
                        case_toggled = true;
                        refocus = true;
                    }
                    let has_hits = !model.matches.is_empty();
                    let previous = step_button(ui, "caret-up", "↑", "Previous match", has_hits);
                    if previous.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if previous.clicked() {
                        stepped = Some(true);
                        refocus = true;
                    }
                    let next = step_button(ui, "caret-down", "↓", "Next match", has_hits);
                    if next.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if next.clicked() {
                        stepped = Some(false);
                        refocus = true;
                    }
                    if !model.keys_blocked {
                        if stepped.is_none() {
                            stepped = take_enter(ui);
                        }
                        if ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        }) {
                            close = true;
                        }
                    }
                    if !model.query.is_empty() {
                        let count = ui.label(
                            egui::RichText::new(match_label(model.active, model.matches.len()))
                                .weak(),
                        );
                        if let Some(hit) = model.matches.get(model.active)
                            && !hit.label.is_empty()
                        {
                            count.on_hover_text(hit.label);
                        }
                    }
                    let dismiss = ui
                        .small_button("×")
                        .on_hover_text("Close find")
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if dismiss.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if dismiss.clicked() {
                        close = true;
                    }
                    if refocus {
                        ui.memory_mut(|mem| mem.request_focus(edit_id));
                    }
                });
            });
        });
    let mut out = Vec::new();
    if query_edited {
        out.push(FindOut::Query(query));
    }
    if case_toggled {
        out.push(FindOut::Case(!model.case_sensitive));
    }
    let edited = query_edited || case_toggled;
    if !edited
        && !model.matches.is_empty()
        && let Some(backward) = stepped
    {
        let count = model.matches.len();
        out.push(if backward {
            FindOut::Previous { count }
        } else {
            FindOut::Next { count }
        });
    }
    if close {
        out.push(FindOut::Close);
        return out;
    }
    if model.request_focus {
        out.push(FindOut::Focused);
    }
    if cursor.is_none() && shown.response.hovered() {
        cursor = Some(egui::CursorIcon::Default);
    }
    out.push(FindOut::Region {
        rect: shown.response.rect,
        cursor,
        edit_id,
    });
    out
}

/// Updates find state from one event. Search policy stays here, not in [`show`].
pub fn apply(state: &mut FindState, event: &FindOut) {
    match event {
        FindOut::Query(query) => {
            let Some(place) = state.showing else {
                return;
            };
            let pane = &mut state.panes[pane_index(place)];
            pane.query.clone_from(query);
            pane.active = 0;
            state.pending_scroll = true;
        }
        FindOut::Case(on) => {
            let Some(place) = state.showing else {
                return;
            };
            let pane = &mut state.panes[pane_index(place)];
            pane.case_sensitive = *on;
            pane.active = 0;
            state.pending_scroll = true;
        }
        FindOut::Next { count } => step_cursor(state, *count, false),
        FindOut::Previous { count } => step_cursor(state, *count, true),
        FindOut::Close => {
            state.showing = None;
            state.request_focus = false;
            state.pending_scroll = false;
            state.edit_id = None;
            state.bar_rect = None;
            state.hover_cursor = None;
        }
        FindOut::Open { place, selection } => {
            let index = pane_index(*place);
            let was_open = state
                .showing
                .is_some_and(|shown| pane_index(shown) == index);
            if let Some(text) = selection {
                let pane = &mut state.panes[index];
                if pane.query != *text {
                    pane.query.clone_from(text);
                    pane.active = 0;
                }
            }
            state.showing = Some(*place);
            state.request_focus = true;
            state.focused = *place;
            // Reopening, or seeding the query from a selection, does not reveal a hit.
            // Next, previous, and edits still scroll.
            if !was_open || selection.is_some() {
                state.pending_scroll = false;
            }
        }
        FindOut::Focus { place } => {
            state.focused = *place;
        }
        FindOut::View { key, split } => {
            if state.view_key == *key {
                return;
            }
            state.view_key.clone_from(key);
            state.split = *split;
            for pane in &mut state.panes {
                pane.active = 0;
            }
            if !split {
                if state.showing == Some(FindPlace::Right) {
                    state.showing = None;
                    state.request_focus = false;
                    state.pending_scroll = false;
                    state.edit_id = None;
                    state.bar_rect = None;
                    state.hover_cursor = None;
                } else if state.showing == Some(FindPlace::Left) {
                    state.showing = Some(FindPlace::Single);
                }
                if matches!(state.focused, FindPlace::Left | FindPlace::Right) {
                    state.focused = FindPlace::Single;
                }
            }
            if let Some(place) = state.showing
                && !state.panes[pane_index(place)].query.is_empty()
            {
                state.pending_scroll = true;
            }
        }
        FindOut::Focused => {
            state.request_focus = false;
        }
        FindOut::Region {
            rect,
            cursor,
            edit_id,
        } => {
            state.bar_rect = Some(*rect);
            state.hover_cursor = *cursor;
            state.edit_id = Some(*edit_id);
        }
    }
}

fn step_cursor(state: &mut FindState, count: usize, backward: bool) {
    if count == 0 {
        return;
    }
    let Some(place) = state.showing else {
        return;
    };
    let pane = &mut state.panes[pane_index(place)];
    pane.active = if backward {
        prev_match(count, pane.active)
    } else {
        next_match(count, pane.active)
    };
    state.pending_scroll = true;
}

#[cfg(test)]
mod tests {
    use super::FindOut;
    use super::FindPlace;
    use super::FindState;
    use super::apply;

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

    #[test]
    fn close_clears_open_and_keeps_the_query() {
        let mut find = FindState::default();
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.is_open());
        apply(&mut find, &FindOut::Close);
        assert!(!find.is_open());
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(find.showing().is_none());
    }

    #[test]
    fn opening_find_on_one_split_side_clears_the_other() {
        let mut find = FindState::default();
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Left,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("left-only".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        apply(&mut find, &FindOut::Next { count: 3 });
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Right,
                selection: None,
            },
        );
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.focused(), FindPlace::Right);
        assert_eq!(find.query_on(FindPlace::Left), "left-only");
        assert_eq!(find.query_on(FindPlace::Right), "");
        assert_eq!(find.cursor_on(FindPlace::Left), 2);
        apply(&mut find, &FindOut::Query("right-only".to_owned()));
        apply(
            &mut find,
            &FindOut::Focus {
                place: FindPlace::Left,
            },
        );
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.query_on(find.focused()), "left-only");
        apply(
            &mut find,
            &FindOut::Focus {
                place: FindPlace::Right,
            },
        );
        assert_eq!(find.query_on(find.focused()), "right-only");
    }

    #[test]
    fn forward_and_back_wrap_on_that_sides_matches() {
        let diff = "\
@@ -1,4 +1,4 @@
 alpha one
-alpha left
+alpha right
 alpha two
";
        let center = super::super::Center::Diff {
            path: "src/a.rs".to_owned(),
            parsed: crate::diff::parse_unified(diff),
            fallback: false,
        };
        let mode = super::super::DiffMode::Split;
        let left = super::hits_on_side(&center, mode, "alpha", true, 0);
        let right = super::hits_on_side(&center, mode, "alpha", true, 1);
        assert_eq!(left.len(), 3);
        assert_eq!(right.len(), 3);
        assert!(left.iter().all(|hit| hit.side == 0));
        assert!(right.iter().all(|hit| hit.side == 1));
        assert!(super::hits_on_side(&center, mode, "left", true, 1).is_empty());
        assert_eq!(super::hits_on_side(&center, mode, "left", true, 0).len(), 1);
        assert!(super::hits_on_side(&center, mode, "right", true, 0).is_empty());
        assert_eq!(
            super::hits_on_side(&center, mode, "right", true, 1).len(),
            1
        );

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
    fn split_find_anchor_stays_on_its_pane() {
        let viewport = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(410.0, 500.0));
        let frame = super::FindFrame::split(viewport, 180.0);
        let left = super::find_anchor(frame, 0);
        let right = super::find_anchor(frame, 1);
        assert!(left.right() <= right.left());
        assert!(right.left() > viewport.left() + 100.0);
        assert!(left.right() < viewport.right() - 100.0);
        assert!(left.width() > 40.0);
        assert!(right.width() > 40.0);
        assert_eq!(
            super::find_anchor(super::FindFrame::unified(viewport), 1),
            viewport
        );
    }

    fn char_slice(text: &str, start: usize, end: usize) -> String {
        text.chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect()
    }

    #[test]
    fn match_span_is_the_query_slice() {
        let lines = vec![
            "let start = left.start".to_owned(),
            "return start;".to_owned(),
            "let café start".to_owned(),
        ];
        let center = super::super::Center::File {
            path: "src/a.rs".to_owned(),
            lines,
            truncated: false,
        };
        let mode = super::super::DiffMode::Unified;
        let hits = super::hits_on_side(&center, mode, "start", true, 0);
        assert!(hits.len() > 2);
        let second = &hits[1];
        let line = super::line_at(&center, mode, second.row, second.side);
        assert_eq!(char_slice(line, second.start, second.end), "start");
        assert!(second.start > 0);
        assert_eq!(second.row, 0);
        let later = hits.iter().find(|hit| hit.row == 1).expect("second line");
        assert_eq!(
            char_slice(
                super::line_at(&center, mode, later.row, later.side),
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
        let diff = "\
@@ -1,4 +1,3 @@
 keep
-removed alpha
 pre alpha mid
 tail alpha end
";
        let center = super::super::Center::Diff {
            path: "src/a.rs".to_owned(),
            parsed: crate::diff::parse_unified(diff),
            fallback: false,
        };
        let mode = super::super::DiffMode::Unified;
        let hits = super::hits_on_side(&center, mode, "alpha", true, 0);
        assert_eq!(hits.len(), 2);
        let second = &hits[1];
        let line = super::line_at(&center, mode, second.row, second.side);
        assert_eq!(line, "tail alpha end");
        assert_eq!(char_slice(line, second.start, second.end), "alpha");
        assert!(second.start > 0);
        assert_ne!(second.row, 1);
        let first = &hits[0];
        assert_eq!(
            super::line_at(&center, mode, first.row, first.side),
            "pre alpha mid"
        );
        assert_eq!(
            char_slice(
                super::line_at(&center, mode, first.row, first.side),
                first.start,
                first.end
            ),
            "alpha"
        );
    }

    #[test]
    fn opening_find_focuses_once() {
        let mut find = FindState::default();
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.wants_focus());
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection: None,
            },
        );
        assert!(find.wants_focus());

        let ctx = egui::Context::default();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0));
        let input = egui::RawInput {
            screen_rect: Some(anchor),
            ..Default::default()
        };
        let mut focused_id = None;
        let output = ctx.run_ui(input, |ui| {
            let events = show_open(ui, &find, anchor);
            assert!(events.iter().any(|event| matches!(event, FindOut::Focused)));
            focused_id = events.iter().find_map(|event| match event {
                FindOut::Region { edit_id, .. } => Some(*edit_id),
                _ => None,
            });
            let edit_id = focused_id.expect("query field");
            assert!(ui.ctx().memory(|mem| mem.has_focus(edit_id)));
            let text = egui::TextEdit::load_state(ui.ctx(), edit_id).expect("query state");
            let range = text.cursor.char_range().expect("selection");
            let ends = [range.primary.index.0, range.secondary.index.0];
            assert!(ends.contains(&0));
            assert!(ends.contains(&find.query_on(FindPlace::Single).chars().count()));
            for event in &events {
                apply(&mut find, event);
            }
        });
        output.drop_without_applying_deltas();
        assert!(!find.wants_focus());

        let input = egui::RawInput {
            screen_rect: Some(anchor),
            time: Some(1.0),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            let events = show_open(ui, &find, anchor);
            assert!(!events.iter().any(|event| matches!(event, FindOut::Focused)));
            let edit_id = focused_id.expect("query field");
            assert!(ui.ctx().memory(|mem| mem.has_focus(edit_id)));
            for event in &events {
                apply(&mut find, event);
            }
        });
        output.drop_without_applying_deltas();
        assert!(!find.wants_focus());
    }

    fn hits() -> Vec<super::TextHit> {
        vec![
            super::TextHit {
                row: 2,
                side: 0,
                start: 1,
                end: 5,
            },
            super::TextHit {
                row: 8,
                side: 0,
                start: 0,
                end: 4,
            },
            super::TextHit {
                row: 11,
                side: 0,
                start: 3,
                end: 7,
            },
        ]
    }

    fn open(find: &mut FindState, selection: Option<String>) {
        apply(
            find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection,
            },
        );
    }

    #[test]
    fn close_then_open_keeps_the_match_and_does_not_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        let hits = hits();
        assert_eq!(find.take_scroll_row(&hits), Some(super::scroll_index(8)));
        let cursor = find.cursor_on(FindPlace::Single);
        assert_eq!(cursor, 1);
        apply(&mut find, &FindOut::Close);
        open(&mut find, None);
        assert!(find.is_open());
        assert_eq!(find.cursor_on(FindPlace::Single), cursor);
        assert_eq!(find.query_on(FindPlace::Single), "alpha");
        assert!(find.wants_focus());
        assert!(find.take_scroll_row(&hits).is_none());
    }

    #[test]
    fn open_with_selection_replaces_the_query_without_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        let hits = hits();
        assert!(find.take_scroll_row(&hits).is_some());
        apply(&mut find, &FindOut::Close);
        open(&mut find, Some("picked".to_owned()));
        assert_eq!(find.query_on(FindPlace::Single), "picked");
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(find.wants_focus());
        assert!(find.take_scroll_row(&hits).is_none());
    }

    #[test]
    fn open_without_selection_keeps_the_query() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.take_scroll_row(&hits()).is_some());
        apply(&mut find, &FindOut::Close);
        open(&mut find, None);
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(find.take_scroll_row(&hits()).is_none());
    }

    #[test]
    fn next_still_advances_while_the_bar_is_open() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        let hits = hits();
        assert!(find.take_scroll_row(&hits).is_some());
        open(&mut find, None);
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(find.take_scroll_row(&hits).is_none());
        apply(&mut find, &FindOut::Next { count: 3 });
        assert_eq!(find.cursor_on(FindPlace::Single), 1);
        assert_eq!(find.take_scroll_row(&hits), Some(super::scroll_index(8)));
    }

    fn show_open(ui: &mut egui::Ui, state: &FindState, anchor: egui::Rect) -> Vec<FindOut> {
        let place = state.showing().unwrap_or(FindPlace::Single);
        let model = super::FindModel {
            open: state.is_open(),
            query: state.query_on(place),
            place,
            active: state.cursor_on(place),
            matches: &[],
            anchor: Some(anchor),
            case_sensitive: false,
            request_focus: state.wants_focus(),
            keys_blocked: false,
            clear_scrollbar: true,
        };
        ui.push_id(place, |ui| super::show(ui, &model)).inner
    }
}
