//! Find in the diff or file already loaded. This does not call git.
//!
//! The bar floats over the upper right of the code frame. In a split diff it
//! belongs to one side: opening find there closes the bar on the other side.

use super::Center;
use super::DiffMode;
use crate::diff::LineKind;

#[derive(Default)]
struct FindPane {
    open: bool,
    query: String,
    case_sensitive: bool,
    active: usize,
    pending_scroll: bool,
    request_focus: bool,
    edit_id: Option<egui::Id>,
}

#[derive(Default)]
pub(super) struct FindBar {
    panes: [FindPane; 2],
    /// Side that receives the next find shortcut, and that owns `panes[focused].query`.
    focused: u8,
    view_key: String,
    bar_rect: Option<egui::Rect>,
    hover_cursor: Option<egui::CursorIcon>,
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
    if find_side(side) == 1 {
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

#[derive(Default)]
pub(super) struct FindShown {
    pub(super) hits: Vec<TextHit>,
    pub(super) active: Option<usize>,
    pub(super) scroll_row: Option<u32>,
}

struct DrawnFind {
    rect: egui::Rect,
    cursor: Option<egui::CursorIcon>,
    close: bool,
    hits: Vec<TextHit>,
}

fn find_side(side: u8) -> u8 {
    if side == 1 { 1 } else { 0 }
}

fn side_index(side: u8) -> usize {
    usize::from(find_side(side))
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

/// Matches the open side walks. Split view drops the other pane.
pub(super) fn hits_on_side(
    center: &Center,
    mode: DiffMode,
    query: &str,
    case_sensitive: bool,
    side: u8,
) -> Vec<TextHit> {
    let side = find_side(side);
    find_in_center(center, mode, query, case_sensitive)
        .into_iter()
        .filter(|hit| mode != DiffMode::Split || hit.side == side)
        .collect()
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

fn step_button(
    ui: &mut egui::Ui,
    icon: &str,
    fallback: &str,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let response = if let Some((glyph, font)) = super::app::phosphor_icon(icon) {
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

impl FindBar {
    pub(super) fn focus_side(&mut self, side: u8) {
        self.focused = find_side(side);
    }

    pub(super) fn covers_pointer(&self, pos: egui::Pos2) -> bool {
        self.bar_rect
            .is_some_and(|rect| rect.expand(2.0).contains(pos))
    }

    pub(super) fn hover_cursor(&self) -> Option<egui::CursorIcon> {
        self.hover_cursor
    }

    /// Side whose floating bar is visible. Code focus can move without opening find.
    fn open_pane(&self) -> Option<u8> {
        let focused = find_side(self.focused);
        if self.panes[usize::from(focused)].open {
            return Some(focused);
        }
        if self.panes[0].open {
            return Some(0);
        }
        if self.panes[1].open { Some(1) } else { None }
    }

    fn open_on(&mut self, side: u8) {
        let side = find_side(side);
        let other = 1 - side;
        let was_open = self.panes[usize::from(side)].open;
        let scroll = !was_open && !self.panes[usize::from(side)].query.is_empty();
        self.close_pane(other);
        let pane = &mut self.panes[usize::from(side)];
        pane.open = true;
        pane.request_focus = true;
        if scroll {
            pane.pending_scroll = true;
        }
        self.focused = side;
    }

    fn close_pane(&mut self, side: u8) {
        let pane = &mut self.panes[side_index(side)];
        pane.open = false;
        pane.pending_scroll = false;
        pane.request_focus = false;
        pane.edit_id = None;
    }

    fn on_view_changed(&mut self, split: bool) {
        for pane in &mut self.panes {
            pane.active = 0;
            if pane.open && !pane.query.is_empty() {
                pane.pending_scroll = true;
            }
        }
        if !split {
            self.close_pane(1);
            if self.focused == 1 {
                self.focused = 0;
            }
        }
    }

    fn note_edit(&mut self, side: u8, edited: bool, stepped: Option<bool>, hit_count: usize) {
        let pane = &mut self.panes[side_index(side)];
        if hit_count == 0 {
            pane.active = 0;
        } else if pane.active >= hit_count {
            pane.active = hit_count - 1;
        }
        if edited {
            pane.active = 0;
            pane.pending_scroll = hit_count > 0;
        } else if let Some(backward) = stepped
            && hit_count > 0
        {
            pane.active = if backward {
                prev_match(hit_count, pane.active)
            } else {
                next_match(hit_count, pane.active)
            };
            pane.pending_scroll = true;
        }
    }

    fn take_scroll(&mut self, side: u8, hits: &[TextHit]) -> Option<u32> {
        let pane = &mut self.panes[side_index(side)];
        if !pane.pending_scroll || hits.is_empty() {
            pane.pending_scroll = false;
            return None;
        }
        let index = pane.active.min(hits.len() - 1);
        pane.pending_scroll = false;
        Some(scroll_index(hits[index].row))
    }
}

impl super::ReviewApp {
    pub(super) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        let Some(side) = self.find.open_pane() else {
            return false;
        };
        self.find.panes[side_index(side)]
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
        let side = if self.diff_mode == DiffMode::Split {
            find_side(self.find.focused)
        } else {
            0
        };
        self.find.open_on(side);
    }

    pub(super) fn show_find_bar(
        &mut self,
        ctx: &egui::Context,
        frame: Option<FindFrame>,
    ) -> FindShown {
        self.sync_find_view();
        self.find.hover_cursor = None;
        let Some(side) = self.find.open_pane() else {
            self.find.bar_rect = None;
            return FindShown::default();
        };
        let blocked = self.find_keys_blocked(ctx);
        let clear_scrollbar = self.diff_mode != DiffMode::Split || side == 1;
        let anchor = frame.map(|frame| find_anchor(frame, side));
        let mut close = false;
        let hits = if let Some(anchor) = anchor {
            let drawn = self.draw_find_bar(ctx, side, anchor, blocked, clear_scrollbar);
            self.find.bar_rect = Some(drawn.rect);
            self.find.hover_cursor = drawn.cursor;
            close = drawn.close;
            drawn.hits
        } else {
            self.find.bar_rect = None;
            self.hits_for(side)
        };
        if close {
            self.find.close_pane(side);
            self.find.bar_rect = None;
            self.find.hover_cursor = None;
            return FindShown::default();
        }
        let active = (!hits.is_empty()).then_some(self.find.panes[side_index(side)].active);
        let scroll_row = self.find.take_scroll(side, &hits);
        FindShown {
            hits,
            active,
            scroll_row,
        }
    }

    fn draw_find_bar(
        &mut self,
        ctx: &egui::Context,
        side: u8,
        anchor: egui::Rect,
        blocked: bool,
        clear_scrollbar: bool,
    ) -> DrawnFind {
        let index = side_index(side);
        let width = query_field_width(anchor.width());
        let inset_x = if clear_scrollbar { 14.0 } else { 8.0 };
        let origin = anchor.right_top() + egui::vec2(-inset_x, 4.0);
        let edit_id = egui::Id::unique(("reviewable-find-query", side));
        let mut edited = false;
        let mut close = false;
        let mut stepped = None;
        let mut cursor = None;
        let mut refocus = false;
        let mut hits = Vec::new();
        let shown = egui::Area::new(egui::Id::unique(("reviewable-find-bar", side)))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .pivot(egui::Align2::RIGHT_TOP)
            .movable(false)
            .interactable(true)
            .constrain_to(anchor)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if let Some((glyph, font)) = super::app::phosphor_icon("magnifying-glass") {
                            ui.label(egui::RichText::new(glyph.to_string()).font(font));
                        } else {
                            ui.label("Find");
                        }
                        if self.find.panes[index].request_focus {
                            ui.memory_mut(|mem| mem.request_focus(edit_id));
                        }
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.find.panes[index].query)
                                .id(edit_id)
                                .desired_width(width)
                                .hint_text("Find in this file")
                                .return_key(None),
                        );
                        self.find.panes[index].edit_id = Some(response.id);
                        if response.changed() {
                            edited = true;
                        }
                        if response.hovered() {
                            cursor = Some(egui::CursorIcon::Text);
                        }
                        if self.find.panes[index].request_focus {
                            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                                state.cursor.set_char_range(Some(
                                    egui::text::CCursorRange::select_all_str(
                                        &self.find.panes[index].query,
                                    ),
                                ));
                                state.store(ui.ctx(), edit_id);
                            }
                            self.find.panes[index].request_focus = false;
                        }
                        let case_on = self.find.panes[index].case_sensitive;
                        let case = ui
                            .selectable_label(case_on, "Aa")
                            .on_hover_text("Match case")
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if case.hovered() {
                            cursor = Some(egui::CursorIcon::PointingHand);
                        }
                        if case.clicked() {
                            self.find.panes[index].case_sensitive = !case_on;
                            edited = true;
                            refocus = true;
                        }
                        hits = self.hits_for(side);
                        let has_hits = !hits.is_empty();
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
                        if !blocked {
                            if stepped.is_none() {
                                stepped = take_enter(ui);
                            }
                            if ui.input_mut(|input| {
                                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                            }) {
                                close = true;
                            }
                        }
                        self.find.note_edit(side, edited, stepped, hits.len());
                        if !self.find.panes[index].query.is_empty() {
                            ui.label(
                                egui::RichText::new(match_label(
                                    self.find.panes[index].active,
                                    hits.len(),
                                ))
                                .weak(),
                            );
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
        if cursor.is_none() && shown.response.hovered() {
            cursor = Some(egui::CursorIcon::Default);
        }
        DrawnFind {
            rect: shown.response.rect,
            cursor,
            close,
            hits,
        }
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
        self.find.on_view_changed(self.diff_mode == DiffMode::Split);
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

    fn hits_for(&self, side: u8) -> Vec<TextHit> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let pane = &self.find.panes[side_index(side)];
        hits_on_side(
            &session.center,
            self.diff_mode,
            &pane.query,
            pane.case_sensitive,
            side,
        )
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

    #[test]
    fn opening_find_on_one_split_side_clears_the_other() {
        let mut find = super::FindBar::default();
        find.open_on(0);
        find.panes[0].query = "left-only".to_owned();
        find.panes[0].active = 2;
        find.open_on(1);
        assert!(!find.panes[0].open);
        assert!(find.panes[1].open);
        assert_eq!(find.focused, 1);
        assert_eq!(find.panes[0].query, "left-only");
        assert_eq!(find.panes[1].query, "");
        assert_eq!(find.panes[0].active, 2);
        find.panes[1].query = "right-only".to_owned();
        find.focus_side(0);
        assert!(find.panes[1].open);
        assert!(!find.panes[0].open);
        assert_eq!(find.open_pane(), Some(1));
        assert_eq!(find.panes[usize::from(find.focused)].query, "left-only");
        find.focus_side(1);
        assert_eq!(find.panes[usize::from(find.focused)].query, "right-only");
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

        let mut find = super::FindBar::default();
        find.open_on(0);
        find.panes[0].query = "alpha".to_owned();
        find.note_edit(0, false, Some(false), left.len());
        assert_eq!(find.panes[0].active, 1);
        find.open_on(1);
        find.panes[1].query = "alpha".to_owned();
        assert!(!find.panes[0].open);
        assert_eq!(find.panes[0].query, "alpha");
        assert_eq!(find.panes[0].active, 1);
        for expected in [1, 2, 0] {
            find.note_edit(1, false, Some(false), right.len());
            assert_eq!(find.panes[1].active, expected);
        }
        find.note_edit(1, false, Some(true), right.len());
        assert_eq!(find.panes[1].active, 2);
        assert_eq!(find.panes[0].active, 1);
        assert_eq!(find.focused, 1);
        assert_eq!(find.panes[usize::from(find.focused)].query, "alpha");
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
}
