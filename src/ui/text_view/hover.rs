//! The hover toolbar: where it anchors and when it stays open.

use super::HOVER_PAD;
use super::row::token_fragments;
use crate::symbols::NameRole;
use crate::ui::Hover;

pub(super) fn pointer_over_toolbar(hover: Option<&Hover>, pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    hover
        .and_then(|hover| hover.bar)
        .is_some_and(|rect| rect.expand(4.0).contains(pos))
}

/// Symbol rect, toolbar rect, and the gap between them, plus a few pixels.
pub(super) fn hover_region(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    symbol
        .union(toolbar)
        .union(bridge_rect(symbol, toolbar))
        .expand(HOVER_PAD)
}

/// Symbol under the pointer this frame. The text row still reports it when the
/// toolbar is covering that row.
#[derive(Clone)]
pub(in crate::ui) struct HoverHit {
    pub type_hover: bool,
    pub name: String,
    pub file: String,
    pub line: Option<u32>,
    pub start: usize,
    pub end: usize,
    pub side: u8,
    pub token: egui::Rect,
    pub offer: crate::ui::hover_toolbar::ToolbarOffer,
    pub column: Option<u32>,
    pub role: NameRole,
    pub inspection_source: Option<crate::ui::inspection::InspectionSource>,
}

fn same_hover(hover: &crate::ui::Hover, hit: &HoverHit) -> bool {
    hover.name == hit.name && hover.file == hit.file && hover.line == hit.line
}

fn hover_contains(hover: &crate::ui::Hover, pos: egui::Pos2) -> bool {
    match hover.bar {
        Some(bar) => hover_region(hover.token, bar).contains(pos),
        None => hover.token.expand(HOVER_PAD).contains(pos),
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum DragState {
    Idle,
    Dragging,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ScrollActivity {
    Steady,
    Scrolled,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ToolbarState {
    Closed,
    Open,
}

/// Keep the open toolbar across the gap and across text underneath it.
/// A pointer outside that union dismisses the toolbar, unless it lands on a
/// name. An unresolved name still keeps the hover, without the
/// toolbar, so the code view can mark that binding. A scroll frame keeps the
/// current symbol when the pointer has not landed on a different one, so the
/// toolbar can follow the row.
pub(in crate::ui) fn settle_hover(
    mut current: Option<crate::ui::Hover>,
    pointer: Option<egui::Pos2>,
    hit: Option<HoverHit>,
    drag: DragState,
    scroll: ScrollActivity,
) -> Option<crate::ui::Hover> {
    if matches!(drag, DragState::Dragging) {
        return None;
    }
    // Only an open toolbar has a bridge. Until then, leaving the occurrence
    // or moving to another use of the same name restarts the delay.
    current = current.filter(|hover| {
        hover.bar.is_some()
            || hit.as_ref().is_some_and(|h| {
                same_hover(hover, h)
                    && hover.start == h.start
                    && hover.side == h.side
                    && hover.inspection_source == h.inspection_source
            })
    });
    let inside = current
        .as_ref()
        .is_some_and(|hover| pointer.is_some_and(|pos| hover_contains(hover, pos)));
    // The wide bar also covers neighboring names in its bounding box.
    // A direct hit along the same row should switch targets, while crossing
    // the gap or moving over the bar should keep the original target.
    let switch_target = matches!((&current, &hit, pointer), (Some(hover), Some(hit), Some(pos))
        if hover.token.y_range().contains(pos.y)
            && hit.token.contains(pos)
            && !hover.token.contains(pos)
            && !hover.bar.is_some_and(|bar| bar.contains(pos)));
    if inside && !switch_target {
        if let Some(hover) = current.as_mut()
            && let Some(hit) = hit.as_ref()
            && same_hover(hover, hit)
        {
            hover.token = hit.token;
            hover.start = hit.start;
            hover.end = hit.end;
            hover.side = hit.side;
            hover.inspection_source = hit.inspection_source;
            hover.type_hover = hit.type_hover;
            hover.offer = hit.offer;
            hover.column = hit.column;
            hover.role = hit.role;
        }
        return current;
    }
    if let Some(hit) = hit {
        return Some(crate::ui::Hover {
            type_hover: hit.type_hover,
            since: None,
            name: hit.name,
            file: hit.file,
            line: hit.line,
            start: hit.start,
            end: hit.end,
            side: hit.side,
            token: hit.token,
            bar: None,
            offer: hit.offer,
            column: hit.column,
            role: hit.role,
            inspection_source: hit.inspection_source,
        });
    }
    if matches!(scroll, ScrollActivity::Scrolled) {
        return current;
    }
    None
}

/// Store the toolbar rect just painted, then drop the hover if the pointer
/// left both that rect and the one from the previous frame. A scroll frame
/// keeps it so the row can move out from under a still pointer.
pub(in crate::ui) fn finish_hover(
    hover: Option<crate::ui::Hover>,
    pointer: Option<egui::Pos2>,
    toolbar: Option<egui::Rect>,
    scroll: ScrollActivity,
) -> Option<crate::ui::Hover> {
    let mut hover = hover?;
    let previous = hover.bar;
    if let Some(rect) = toolbar {
        hover.bar = Some(rect);
    }
    if matches!(scroll, ScrollActivity::Scrolled) {
        return Some(hover);
    }
    let pos = pointer?;
    let open = hover_contains(&hover, pos)
        || previous.is_some_and(|bar| hover_region(hover.token, bar).contains(pos));
    open.then_some(hover)
}

pub(super) fn bridge_rect(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    let left = symbol.left().min(toolbar.left());
    let right = symbol.right().max(toolbar.right());
    let (top, bottom) = if toolbar.bottom() <= symbol.top() {
        (toolbar.bottom(), symbol.top())
    } else if symbol.bottom() <= toolbar.top() {
        (symbol.bottom(), toolbar.top())
    } else {
        let y = symbol.center().y;
        (y, y)
    };
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
}

/// Where the name sits on its line. The screen rect is derived from the row
/// that is on screen now, not from the rect saved at the last mouse move.
#[derive(Clone, Copy)]
pub(in crate::ui) struct HoverAnchor {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) side: u8,
    pub(in crate::ui) start: usize,
    pub(in crate::ui) end: usize,
}

/// Token rect after the code pane moves. `None` when that line is outside the
/// visible pane, so the caller does not keep painting the cached rect.
pub(in crate::ui) fn relocated_token(
    anchor: HoverAnchor,
    geoms: &[crate::ui::RowGeom],
    viewport: egui::Rect,
) -> Option<egui::Rect> {
    let geom = geoms.iter().find(|geom| {
        geom.line_no == Some(anchor.line) && geom.display_pane.index() == anchor.side
    })?;
    let visible = super::row::code_clip(geom.rect, geom.text_left).intersect(viewport);
    token_fragments(&geom.galley, geom.origin, anchor.start, anchor.end)
        .into_iter()
        .map(|token| token.intersect(visible))
        .find(egui::Rect::is_positive)
}

pub(in crate::ui) fn anchored_underline(token: egui::Rect) -> [egui::Pos2; 2] {
    [
        egui::pos2(token.left(), token.bottom() - 1.0),
        egui::pos2(token.right(), token.bottom() - 1.0),
    ]
}

/// The toolbar stays open across the gap, so the anchored name stays underlined.
pub(in crate::ui) fn toolbar_underline_name(
    name: Option<&str>,
    toolbar: ToolbarState,
) -> Option<String> {
    match toolbar {
        ToolbarState::Open => name.map(str::to_owned),
        ToolbarState::Closed => None,
    }
}
