//! The hover toolbar: where it anchors and when it stays open.

use super::HOVER_PAD;
use super::row::token_rect;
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
    pub name: String,
    pub file: String,
    pub line: Option<u32>,
    pub start: usize,
    pub end: usize,
    pub side: u8,
    pub token: egui::Rect,
    pub toolbar_ok: bool,
    pub explain: Option<crate::ui::explain::ExplainPane>,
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

/// Keep the open toolbar across the gap and across text underneath it.
/// A pointer outside that union dismisses it, unless it is on a new callable
/// symbol. A scroll frame keeps the current symbol when the pointer has not
/// landed on a different one, so the toolbar can follow the row.
pub(in crate::ui) fn settle_hover(
    mut current: Option<crate::ui::Hover>,
    pointer: Option<egui::Pos2>,
    hit: Option<HoverHit>,
    dragging: bool,
    scrolled: bool,
) -> Option<crate::ui::Hover> {
    if dragging {
        return None;
    }
    let inside = current
        .as_ref()
        .is_some_and(|hover| pointer.is_some_and(|pos| hover_contains(hover, pos)));
    if inside {
        if let Some(hover) = current.as_mut()
            && let Some(hit) = hit.as_ref()
            && hit.toolbar_ok
            && same_hover(hover, hit)
        {
            hover.token = hit.token;
            hover.start = hit.start;
            hover.end = hit.end;
            hover.side = hit.side;
            hover.explain = hit.explain;
        }
        return current;
    }
    if let Some(hit) = hit.filter(|hit| hit.toolbar_ok) {
        return Some(crate::ui::Hover {
            name: hit.name,
            file: hit.file,
            line: hit.line,
            start: hit.start,
            end: hit.end,
            side: hit.side,
            token: hit.token,
            bar: None,
            explain: hit.explain,
        });
    }
    if scrolled {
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
    scrolled: bool,
) -> Option<crate::ui::Hover> {
    let mut hover = hover?;
    let previous = hover.bar;
    if let Some(rect) = toolbar {
        hover.bar = Some(rect);
    }
    if scrolled {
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
    let geom = geoms
        .iter()
        .find(|geom| geom.line_no == Some(anchor.line) && geom.side == anchor.side)?;
    if !viewport.intersects(geom.rect) {
        return None;
    }
    let token = token_rect(&geom.galley, geom.origin, anchor.start, anchor.end);
    if viewport.intersects(token) {
        Some(token)
    } else {
        None
    }
}

/// Where the toolbar paints.
///
/// A pointer that is already on the bar keeps that rect. A wheel can then
/// scroll the code without sliding the bar off the pointer, which would
/// dismiss it on the next frame. The symbol token still moves with the code.
/// Once the pointer leaves the bar, the bar anchors to the token again.
pub(super) fn toolbar_pose(
    token: egui::Rect,
    screen: egui::Rect,
    bar: Option<egui::Rect>,
    pointer: Option<egui::Pos2>,
) -> (egui::Pos2, egui::Align2) {
    if let Some(bar) = bar
        && pointer.is_some_and(|pos| bar.contains(pos))
    {
        return (bar.left_top(), egui::Align2::LEFT_TOP);
    }
    toolbar_anchor(token, screen)
}

/// Top-left of the hover toolbar, just above or below the symbol.
pub(super) fn toolbar_anchor(token: egui::Rect, screen: egui::Rect) -> (egui::Pos2, egui::Align2) {
    if token.top() > screen.top() + 52.0 {
        (
            token.left_top() + egui::vec2(0.0, -2.0),
            egui::Align2::LEFT_BOTTOM,
        )
    } else {
        (
            token.left_bottom() + egui::vec2(0.0, 2.0),
            egui::Align2::LEFT_TOP,
        )
    }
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
    toolbar_open: bool,
) -> Option<String> {
    if toolbar_open {
        name.map(str::to_owned)
    } else {
        None
    }
}
