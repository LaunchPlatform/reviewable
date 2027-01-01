//! Choose which scopes to pin from the rows actually on screen.
//!
//! A unified diff has one stack. A split diff has one stack per pane: the
//! parent and the commit can be inside different functions, and each stack
//! stays inside that pane. A Zen highlight frame does not move the stack.

use super::line_tokens;
use crate::diff::LineKind;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
use crate::highlight::Highlighted;
use crate::highlight::TokenKind;
use crate::highlight::TokenSpan;
use crate::scope_headers::HeaderSide;
use crate::scope_headers::RenderedLine;
use crate::scope_headers::Scope;
use crate::scope_headers::StickyHeader;
use crate::scope_headers::diff_sticky_headers;
use crate::scope_headers::scroll_target_line;
use crate::scope_headers::sticky_headers;
use crate::ui::Cmd;
use crate::ui::sticky_scope::StickyEdge;
use crate::ui::sticky_scope::StickyScopeEvent;
use crate::ui::sticky_scope::StickyScopeLine;
use crate::ui::sticky_scope::StickyScopeProps;
use crate::ui::viewer::Strip;
use crate::ui::viewer::ViewerLayout;

/// Highlight sides already cached for the open view. File view uses `new`.
#[derive(Clone, Copy)]
pub(super) struct PinColors<'a> {
    pub(super) old: Option<&'a Highlighted>,
    pub(super) new: Option<&'a Highlighted>,
}

/// Pane geometry for a split diff. A unified diff has no split and one stack.
#[derive(Clone, Copy)]
pub(super) struct SplitPins {
    pub(super) ratio: f32,
    pub(super) reveal: f32,
    /// Deletion-gutter inset still on the After pane while the split moves.
    pub(super) review_inset: f32,
}

/// Painted pin stacks. Index 0 is the only stack, or the left pane.
pub(super) type PinStack = [Option<egui::Rect>; 2];

/// No pin stacks. Used before the code viewport exists.
pub(super) const fn no_pins() -> PinStack {
    [None, None]
}

#[derive(Clone, Copy)]
pub(super) enum DiffBody<'a> {
    Unified(&'a UnifiedModel),
    Split(&'a [SplitRow]),
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrows the layout, cached scopes, highlight, and the command buffer"
)]
pub(super) fn paint_file_scopes(
    ui: &mut egui::Ui,
    layout: &ViewerLayout,
    offset: Option<egui::Vec2>,
    viewport: Option<egui::Rect>,
    scopes: &[Scope],
    colors: Option<&Highlighted>,
    avoid: Option<egui::Rect>,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    if scopes.is_empty() {
        return None;
    }
    let viewport = viewport?;
    let scroll = scroll_y(offset);
    let metrics = frame_metrics(ui);
    let origin = pin_document_y(scroll, viewport, avoid, metrics.row_h);
    let headers = file_headers(
        layout,
        origin,
        scroll + viewport.height(),
        metrics.row_h,
        scopes,
    );
    let painted = paint_headers(
        ui,
        viewport,
        metrics.gutter_w,
        avoid,
        &headers,
        colors,
        None,
        StickyEdge::Scrollbar,
        viewport.left(),
        0,
    );
    if let Some(index) = painted.activated
        && let Some(header) = headers.get(index)
    {
        cmds.push(Cmd::RevealScope {
            row: header.target_line,
            line: header.target_line,
            side: None,
        });
    }
    painted.rect
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrows the diff body, both scope lists, the viewport, and the command buffer"
)]
pub(super) fn paint_diff_scopes(
    ui: &mut egui::Ui,
    layout: &ViewerLayout,
    offset: Option<egui::Vec2>,
    viewport: Option<egui::Rect>,
    body: DiffBody<'_>,
    old_scopes: &[Scope],
    new_scopes: &[Scope],
    gutter_extra: f32,
    colors: PinColors<'_>,
    avoid: Option<egui::Rect>,
    split: Option<SplitPins>,
    cmds: &mut Vec<Cmd>,
) -> PinStack {
    if old_scopes.is_empty() && new_scopes.is_empty() {
        return no_pins();
    }
    let Some(viewport) = viewport else {
        return no_pins();
    };
    if let (DiffBody::Split(_), Some(split)) = (body, split) {
        return paint_split_panes(
            ui, layout, offset, viewport, body, old_scopes, new_scopes, colors, avoid, split, cmds,
        );
    }
    let scroll = scroll_y(offset);
    let metrics = frame_metrics(ui);
    let origin = pin_document_y(scroll, viewport, avoid, metrics.row_h);
    let bottom = scroll + viewport.height();
    let headers = stack_headers(layout, Some(body), origin, bottom, metrics.row_h, |top| {
        let Some((old_line, new_line)) = first_diff_lines(layout, top, body) else {
            return Vec::new();
        };
        off_screen_headers(
            diff_sticky_headers(old_scopes, new_scopes, old_line, new_line),
            &lines_on_screen(layout, top, bottom - top, Some(body)),
        )
    });
    let painted = paint_headers(
        ui,
        viewport,
        metrics.gutter_w + gutter_extra,
        avoid,
        &headers,
        colors.new,
        colors.old,
        StickyEdge::Scrollbar,
        viewport.left(),
        // Same area as the split After pane, so switching to Split does not
        // fade this stack out and a new one in.
        1,
    );
    reveal_pin(cmds, body, &headers, painted.activated);
    [painted.rect, None]
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrows both scope lists, the split geometry, and the command buffer"
)]
fn paint_split_panes(
    ui: &mut egui::Ui,
    layout: &ViewerLayout,
    offset: Option<egui::Vec2>,
    viewport: egui::Rect,
    body: DiffBody<'_>,
    old_scopes: &[Scope],
    new_scopes: &[Scope],
    colors: PinColors<'_>,
    avoid: Option<egui::Rect>,
    split: SplitPins,
    cmds: &mut Vec<Cmd>,
) -> PinStack {
    let metrics = frame_metrics(ui);
    let columns = super::split_columns(viewport.width(), split.ratio, split.reveal);
    let frame = super::PaneFrame::split_gap(viewport, columns.left, columns.gap);
    let scroll = scroll_y(offset);
    let left = paint_pane(
        ui,
        &PanePin {
            layout,
            viewport,
            scroll,
            pane: frame.pane(0),
            body,
            scopes: old_scopes,
            side: HeaderSide::Before,
            colored: colors.old,
            avoid,
            edge: StickyEdge::Pane,
            salt: 0,
            inset: metrics.gutter_w,
        },
        cmds,
    );
    let right = paint_pane(
        ui,
        &PanePin {
            layout,
            viewport,
            scroll,
            pane: frame.pane(1),
            body,
            scopes: new_scopes,
            side: HeaderSide::After,
            colored: colors.new,
            avoid,
            edge: StickyEdge::Scrollbar,
            salt: 1,
            inset: metrics.gutter_w + split.review_inset,
        },
        cmds,
    );
    [left, right]
}

struct PanePin<'a> {
    layout: &'a ViewerLayout,
    /// Whole code viewport. Document Y is measured from its top.
    viewport: egui::Rect,
    scroll: f32,
    pane: egui::Rect,
    body: DiffBody<'a>,
    scopes: &'a [Scope],
    side: HeaderSide,
    colored: Option<&'a Highlighted>,
    avoid: Option<egui::Rect>,
    edge: StickyEdge,
    salt: u8,
    inset: f32,
}

fn paint_pane(ui: &mut egui::Ui, pin: &PanePin<'_>, cmds: &mut Vec<Cmd>) -> Option<egui::Rect> {
    if pin.scopes.is_empty() {
        return None;
    }
    let pane = pin.pane;
    let text_inset = pin.inset;
    let row_h = frame_metrics(ui).row_h;
    let pin_top =
        crate::ui::sticky_scope::stack_screen_top(pane, pin.avoid, row_h, pin.viewport.left());
    let origin = document_y_at(pin.scroll, pin.viewport.top(), pin_top);
    let bottom = document_y_at(pin.scroll, pin.viewport.top(), pane.bottom());
    let headers = stack_headers(pin.layout, Some(pin.body), origin, bottom, row_h, |top| {
        let screen = lines_on_screen(pin.layout, top, bottom - top, Some(pin.body));
        headers_for_side(
            pin.layout, top, bottom, pin.body, pin.scopes, pin.side, &screen,
        )
    });
    let (after_highlights, before_highlights) = match pin.side {
        HeaderSide::Before => (None, pin.colored),
        HeaderSide::After | HeaderSide::File => (pin.colored, None),
    };
    let painted = paint_headers(
        ui,
        pane,
        text_inset,
        pin.avoid,
        &headers,
        after_highlights,
        before_highlights,
        pin.edge,
        pin.viewport.left(),
        pin.salt,
    );
    reveal_pin(cmds, pin.body, &headers, painted.activated);
    painted.rect
}

fn reveal_pin(
    cmds: &mut Vec<Cmd>,
    body: DiffBody<'_>,
    headers: &[StickyHeader],
    activated: Option<usize>,
) {
    if let Some(index) = activated
        && let Some(header) = headers.get(index)
        && let Some((row, line)) = diff_reveal(body, header)
    {
        cmds.push(Cmd::RevealScope {
            row,
            line,
            side: pulse_side(header.side),
        });
    }
}

struct PaintedPins {
    rect: Option<egui::Rect>,
    activated: Option<usize>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "the pin stack borrows its viewport, both highlight sides, and the pane edge"
)]
fn paint_headers(
    ui: &mut egui::Ui,
    viewport: egui::Rect,
    text_inset: f32,
    avoid: Option<egui::Rect>,
    headers: &[StickyHeader],
    after_highlights: Option<&Highlighted>,
    before_highlights: Option<&Highlighted>,
    edge: StickyEdge,
    column_left: f32,
    salt: u8,
) -> PaintedPins {
    if headers.is_empty() {
        return PaintedPins {
            rect: None,
            activated: None,
        };
    }
    let mut token_rows = Vec::with_capacity(headers.len());
    for header in headers {
        let colored = match header.side {
            HeaderSide::Before => before_highlights,
            HeaderSide::After | HeaderSide::File => after_highlights,
        };
        token_rows.push(label_tokens(
            &header.label,
            &header.header_lines,
            colored,
            header.target_line,
        ));
    }
    let lines: Vec<StickyScopeLine<'_>> = headers
        .iter()
        .zip(&token_rows)
        .map(|(header, tokens)| StickyScopeLine {
            label: header.label.as_str(),
            tokens,
        })
        .collect();
    let report = ui
        .push_id(salt, |ui| {
            crate::ui::sticky_scope::show(
                ui,
                &StickyScopeProps {
                    viewport,
                    lines: &lines,
                    text_inset,
                    row_height: frame_metrics(ui).row_h,
                    avoid,
                    edge,
                    column_left,
                },
            )
        })
        .inner;
    let activated = report
        .event
        .map(|StickyScopeEvent::Activate { index }| index);
    PaintedPins {
        rect: report.rect,
        activated,
    }
}

/// Map highlight tokens from the header's source lines onto the pinned label.
fn label_tokens(
    label: &str,
    header_lines: &[String],
    colored: Option<&Highlighted>,
    start_line: u32,
) -> Vec<TokenSpan> {
    let Some(colored) = colored else {
        return Vec::new();
    };
    let mut cursor = 0usize;
    let mut out = Vec::new();
    for (offset, line) in header_lines.iter().enumerate() {
        let line_no = start_line.saturating_add(u32::try_from(offset).unwrap_or(0));
        for token in line_tokens(Some(colored), Some(line_no)) {
            let start = usize::try_from(token.start).unwrap_or(0).min(line.len());
            let end = usize::try_from(token.end).unwrap_or(0).min(line.len());
            if start >= end || !line.is_char_boundary(start) || !line.is_char_boundary(end) {
                continue;
            }
            let slice = line[start..end].trim();
            if slice.is_empty() {
                continue;
            }
            let Some(found) = label[cursor..].find(slice) else {
                continue;
            };
            let at = cursor + found;
            if !token_edge(label, at, slice) {
                continue;
            }
            let end_at = at + slice.len();
            push_span(&mut out, at, end_at, token.kind);
            cursor = end_at;
        }
    }
    out
}

fn token_edge(label: &str, at: usize, slice: &str) -> bool {
    let word = slice
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !word {
        return true;
    }
    let before = at > 0
        && label[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    let after = label[at + slice.len()..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    !before && !after
}

fn push_span(out: &mut Vec<TokenSpan>, start: usize, end: usize, kind: TokenKind) {
    let start = u32::try_from(start).unwrap_or(u32::MAX);
    let end = u32::try_from(end).unwrap_or(u32::MAX);
    if let Some(last) = out.last_mut()
        && last.kind == kind
        && last.end == start
    {
        last.end = end;
        return;
    }
    out.push(TokenSpan { start, end, kind });
}

/// Viewport row and source line a pin click should reveal.
fn diff_reveal(body: DiffBody<'_>, header: &StickyHeader) -> Option<(u32, u32)> {
    let source = scroll_target_line(header, &rendered_lines(body))?;
    let row = row_for_source(body, header.side, source)?;
    Some((row, source))
}

/// Split pane the flash belongs to. A file or unified row has no pane.
fn pulse_side(side: HeaderSide) -> Option<u8> {
    match side {
        HeaderSide::Before => Some(0),
        HeaderSide::After => Some(1),
        HeaderSide::File => None,
    }
}

fn scroll_y(offset: Option<egui::Vec2>) -> f32 {
    offset.map_or(0.0, |offset| offset.y.max(0.0))
}

fn frame_metrics(ui: &egui::Ui) -> crate::ui::appearance::CodeMetrics {
    crate::ui::appearance::code_metrics(ui.ctx())
}

fn pin_document_y(
    scroll_y: f32,
    viewport: egui::Rect,
    avoid: Option<egui::Rect>,
    row_h: f32,
) -> f32 {
    let screen = crate::ui::sticky_scope::stack_screen_top(viewport, avoid, row_h, viewport.left());
    document_y_at(scroll_y, viewport.top(), screen)
}

fn document_y_at(scroll_y: f32, code_top: f32, screen_y: f32) -> f32 {
    scroll_y + (screen_y - code_top).max(0.0)
}

/// Each pin can hide another declaration, or cover the end of a scope.
/// Recheck the anchor and visible signature lines below the proposed stack.
fn stack_headers(
    layout: &ViewerLayout,
    body: Option<DiffBody<'_>>,
    origin: f32,
    bottom: f32,
    row_h: f32,
    headers_at: impl Fn(f32) -> Vec<StickyHeader>,
) -> Vec<StickyHeader> {
    let mut headers = headers_at(origin);
    let mut limit = crate::scope_headers::MAX_STICKY_SCOPES;
    while !headers.is_empty() {
        // A clipped row with less than half a line left is no longer readable.
        let top = origin + (crate::count_f32(headers.len()) + 0.5) * row_h;
        if top >= bottom {
            break;
        }
        // A pin over the last row (including a blank split cell) must not
        // borrow a scope from the following hunk.
        if let Some(body) = body {
            let start = strip_at(layout, origin);
            let end = strip_at(layout, top);
            let crossed_hunk = layout.strips.iter().skip(start + 1).take(end - start).any(
                |placed| matches!(placed.strip, Strip::Code { row, .. } if is_hunk_row(body, row)),
            );
            if crossed_hunk {
                break;
            }
        }
        let mut next = headers_at(top);
        if next.len() < headers.len() {
            // Retry one row higher. Don't grow back into a scope that would
            // disappear beneath its own pin.
            limit = headers.len() - 1;
            headers.truncate(limit);
            continue;
        }
        next.truncate(limit);
        if next.len() == headers.len() {
            // At the limit an inner scope replaces the outermost pin.
            return next;
        }
        headers = next;
    }
    headers
}

fn file_headers(
    layout: &ViewerLayout,
    origin: f32,
    bottom: f32,
    row_h: f32,
    scopes: &[Scope],
) -> Vec<StickyHeader> {
    stack_headers(layout, None, origin, bottom, row_h, |top| {
        let Some(line) = file_line_at(layout, top) else {
            return Vec::new();
        };
        off_screen_headers(
            sticky_headers(scopes, line),
            &lines_on_screen(layout, top, bottom - top, None),
        )
    })
}

fn headers_for_side(
    layout: &ViewerLayout,
    origin: f32,
    bottom: f32,
    body: DiffBody<'_>,
    scopes: &[Scope],
    side: HeaderSide,
    screen: &OnScreen,
) -> Vec<StickyHeader> {
    let Some(line) = side_anchor_line(layout, origin, bottom, body, side) else {
        return Vec::new();
    };
    let mut headers = sticky_headers(scopes, line);
    for header in &mut headers {
        header.side = side;
    }
    off_screen_headers(headers, screen)
}

fn is_hunk_row(body: DiffBody<'_>, row: usize) -> bool {
    match body {
        DiffBody::Split(rows) => rows
            .get(row)
            .is_some_and(|row| row.left_kind == Some(LineKind::HunkHeader)),
        DiffBody::Unified(model) => model
            .rows
            .get(row)
            .is_some_and(|row| row.kind == LineKind::HunkHeader),
    }
}

fn side_anchor_line(
    layout: &ViewerLayout,
    top: f32,
    bottom: f32,
    body: DiffBody<'_>,
    side: HeaderSide,
) -> Option<u32> {
    let start = strip_at(layout, top);
    let mut entered = false;
    let mut opened_next = false;
    if let Some(strips) = layout.strips.get(start..) {
        for placed in strips {
            if placed.y >= bottom {
                break;
            }
            let Strip::Code {
                row, folded: false, ..
            } = placed.strip
            else {
                continue;
            };
            if is_hunk_row(body, row) {
                // A header under the pin is the section on screen. A header
                // after blank rows closes the previous section.
                if entered {
                    break;
                }
                opened_next = true;
                continue;
            }
            entered = true;
            if let Some(pair) = content_pair(body, row)
                && let Some(line) = side_of(pair, side)
            {
                return Some(line);
            }
        }
    }
    // The pin opened on a hunk and this side has no line in that section yet.
    if opened_next {
        return None;
    }
    // Blank rows are still inside the scope that continues past the last real
    // line on this side. A scope that ended on that line does not.
    let start = strip_at(layout, top);
    let above = layout.strips.get(..start)?;
    for placed in above.iter().rev() {
        let Strip::Code {
            row, folded: false, ..
        } = placed.strip
        else {
            continue;
        };
        let Some(pair) = content_pair(body, row) else {
            continue;
        };
        if let Some(line) = side_of(pair, side) {
            return Some(line.saturating_add(1));
        }
    }
    None
}

fn side_of(pair: (Option<u32>, Option<u32>), side: HeaderSide) -> Option<u32> {
    match side {
        HeaderSide::Before => pair.0,
        HeaderSide::After | HeaderSide::File => pair.1,
    }
}

/// Source lines whose rows still intersect the viewport.
struct OnScreen {
    /// File lines, or the After side of a diff.
    current: Vec<u32>,
    old: Vec<u32>,
}

/// Drop a pin while any line of its signature is still painted. The bar floats,
/// and a wrapped signature stays readable after its first line scrolls away.
fn off_screen_headers(headers: Vec<StickyHeader>, screen: &OnScreen) -> Vec<StickyHeader> {
    headers
        .into_iter()
        .filter(|header| !definition_on_screen(header, screen))
        .collect()
}

fn definition_on_screen(header: &StickyHeader, screen: &OnScreen) -> bool {
    let lines = match header.side {
        HeaderSide::Before => &screen.old,
        HeaderSide::After | HeaderSide::File => &screen.current,
    };
    lines
        .iter()
        .any(|line| (header.target_line..=header.header_end_line).contains(line))
}

fn lines_on_screen(
    layout: &ViewerLayout,
    top: f32,
    height: f32,
    body: Option<DiffBody<'_>>,
) -> OnScreen {
    let bottom = top + height;
    let start = strip_at(layout, top);
    let mut screen = OnScreen {
        current: Vec::new(),
        old: Vec::new(),
    };
    let Some(strips) = layout.strips.get(start..) else {
        return screen;
    };
    for placed in strips {
        if placed.y >= bottom {
            break;
        }
        let Strip::Code {
            row, folded: false, ..
        } = placed.strip
        else {
            continue;
        };
        match body {
            None => {
                if let Ok(row) = u32::try_from(row) {
                    screen.current.push(row.saturating_add(1));
                }
            }
            Some(body) => {
                if let Some((old, new)) = content_pair(body, row) {
                    if let Some(line) = old {
                        screen.old.push(line);
                    }
                    if let Some(line) = new {
                        screen.current.push(line);
                    }
                }
            }
        }
    }
    screen
}

fn file_line_at(layout: &ViewerLayout, doc_y: f32) -> Option<u32> {
    let row = code_row_at(layout, doc_y)?;
    u32::try_from(row).ok().map(|row| row.saturating_add(1))
}

fn first_diff_lines(
    layout: &ViewerLayout,
    doc_y: f32,
    body: DiffBody<'_>,
) -> Option<(Option<u32>, Option<u32>)> {
    let start = strip_at(layout, doc_y);
    for placed in layout.strips.get(start..)? {
        let Strip::Code {
            row, folded: false, ..
        } = placed.strip
        else {
            continue;
        };
        if let Some(pair) = content_pair(body, row) {
            return Some(pair);
        }
    }
    None
}

fn code_row_at(layout: &ViewerLayout, doc_y: f32) -> Option<usize> {
    let start = strip_at(layout, doc_y);
    layout
        .strips
        .get(start..)?
        .iter()
        .find_map(|placed| match placed.strip {
            Strip::Code {
                row, folded: false, ..
            } => Some(row),
            _ => None,
        })
}

fn strip_at(layout: &ViewerLayout, doc_y: f32) -> usize {
    layout
        .strips
        .partition_point(|placed| placed.y + placed.height <= doc_y + 0.5)
}

fn content_pair(body: DiffBody<'_>, row: usize) -> Option<(Option<u32>, Option<u32>)> {
    match body {
        DiffBody::Split(rows) => {
            let row = rows.get(row)?;
            if row.left_kind == Some(LineKind::HunkHeader)
                || (row.left_no.is_none() && row.right_no.is_none())
            {
                return None;
            }
            Some((row.left_no, row.right_no))
        }
        DiffBody::Unified(model) => {
            let row = model.rows.get(row)?;
            if row.kind == LineKind::HunkHeader || (row.old_no.is_none() && row.new_no.is_none()) {
                return None;
            }
            Some((row.old_no, row.new_no))
        }
    }
}

fn rendered_lines(body: DiffBody<'_>) -> Vec<RenderedLine> {
    match body {
        DiffBody::Split(rows) => rows
            .iter()
            .filter(|row| row.left_kind != Some(LineKind::HunkHeader))
            .map(|row| RenderedLine {
                old: row.left_no,
                new: row.right_no,
            })
            .collect(),
        DiffBody::Unified(model) => {
            let mut lines = Vec::new();
            for row in &model.rows {
                if row.kind == LineKind::HunkHeader {
                    continue;
                }
                lines.push(RenderedLine {
                    old: row.old_no,
                    new: row.new_no,
                });
            }
            for mark in &model.marks {
                for deleted in &mark.lines {
                    lines.push(RenderedLine {
                        old: deleted.old_no,
                        new: None,
                    });
                }
            }
            lines
        }
    }
}

fn row_for_source(body: DiffBody<'_>, side: HeaderSide, line: u32) -> Option<u32> {
    let index = match body {
        DiffBody::Split(rows) => rows.iter().position(|row| {
            row.left_kind != Some(LineKind::HunkHeader)
                && match side {
                    HeaderSide::Before => row.left_no == Some(line),
                    HeaderSide::After | HeaderSide::File => row.right_no == Some(line),
                }
        }),
        DiffBody::Unified(model) => match side {
            HeaderSide::Before => model
                .rows
                .iter()
                .position(|row| row.old_no == Some(line))
                .or_else(|| {
                    model
                        .marks
                        .iter()
                        .find(|mark| {
                            mark.lines
                                .iter()
                                .any(|deleted| deleted.old_no == Some(line))
                        })
                        .map(|mark| mark.row)
                }),
            HeaderSide::After | HeaderSide::File => {
                model.rows.iter().position(|row| row.new_no == Some(line))
            }
        },
    }?;
    u32::try_from(index)
        .ok()
        .map(|index| index.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::DiffBody;
    use super::content_pair;
    use super::first_diff_lines;
    use super::row_for_source;
    use crate::diff::LineKind;
    use crate::scope_headers::HeaderSide;

    #[test]
    fn hunk_headers_are_skipped_and_the_click_lands_on_the_rendered_row() {
        let parsed = crate::diff::parse_unified(
            "@@ -1,4 +1,4 @@ fn draw\n context\n-old\n+added\n context\n",
        );
        let model = crate::diff::unified_model(&parsed.lines);
        assert_eq!(model.rows[0].kind, LineKind::HunkHeader);
        assert!(content_pair(DiffBody::Unified(&model), 0).is_none());
        let pair = content_pair(DiffBody::Unified(&model), 1).expect("context row");
        assert!(pair.0.is_some() || pair.1.is_some());
        let mapped = crate::ui::viewer::map_unified_model(&model);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let (old_line, new_line) =
            first_diff_lines(&layout, 0.0, DiffBody::Unified(&model)).expect("visible line");
        assert!(old_line.is_some() || new_line.is_some());
        let source = new_line.or(old_line).expect("source line");
        let row = row_for_source(DiffBody::Unified(&model), HeaderSide::After, source);
        assert_eq!(row, Some(2));
        let header = crate::scope_headers::StickyHeader {
            name: "context".to_owned(),
            label: "context".to_owned(),
            target_line: source,
            header_end_line: source,
            end_line: source,
            side: HeaderSide::After,
            header_lines: Vec::new(),
        };
        let (revealed_row, revealed_line) =
            super::diff_reveal(DiffBody::Unified(&model), &header).expect("reveal");
        assert_eq!(revealed_row, 2);
        assert_eq!(revealed_line, source);
        assert_eq!(super::pulse_side(HeaderSide::After), Some(1));
        assert_eq!(super::pulse_side(HeaderSide::Before), Some(0));
        assert_eq!(super::pulse_side(HeaderSide::File), None);
    }

    #[test]
    fn a_left_pin_reveals_the_base_line_on_its_own_row() {
        // One added import shifts the function: Before line 4, After line 5, same row.
        let parsed = crate::diff::parse_unified(
            "\
@@ -1,7 +1,8 @@
 use std::path::Path;
+use std::sync::Arc;
 
 /// Read a file.
 pub fn read_file(path: &Path) -> bool {
-    let old_val = 1;
+    let new_val = 2;
 }
",
        );
        let function = parsed
            .rows
            .iter()
            .position(|row| {
                row.left_text
                    .as_deref()
                    .is_some_and(|text| text.contains("fn read_file"))
            })
            .expect("function row");
        let row = &parsed.rows[function];
        assert_eq!(row.left_no, Some(4));
        assert_eq!(row.right_no, Some(5));
        let header = crate::scope_headers::StickyHeader {
            name: "read_file".to_owned(),
            label: "pub fn read_file(path: &Path) -> bool {".to_owned(),
            target_line: 4,
            header_end_line: 4,
            end_line: 7,
            side: HeaderSide::Before,
            header_lines: Vec::new(),
        };
        let (revealed_row, revealed_line) =
            super::diff_reveal(DiffBody::Split(&parsed.rows), &header).expect("left reveal");
        assert_eq!(
            revealed_row,
            u32::try_from(function).expect("row index") + 1
        );
        assert_eq!(revealed_line, 4);
        assert_eq!(super::pulse_side(header.side), Some(0));

        let right = crate::scope_headers::StickyHeader {
            side: HeaderSide::After,
            target_line: 5,
            header_end_line: 5,
            ..header
        };
        let (right_row, right_line) =
            super::diff_reveal(DiffBody::Split(&parsed.rows), &right).expect("right reveal");
        assert_eq!(right_row, revealed_row);
        assert_eq!(right_line, 5);
        assert_eq!(super::pulse_side(right.side), Some(1));
    }

    fn scope(start: u32, end: u32, label: &str) -> crate::scope_headers::Scope {
        crate::scope_headers::Scope {
            start_line: start,
            header_end_line: start,
            end_line: end,
            label: label.to_owned(),
            header_lines: Vec::new(),
        }
    }

    fn file_pins(
        layout: &crate::ui::viewer::ViewerLayout,
        scroll: f32,
        height: f32,
        scopes: &[crate::scope_headers::Scope],
    ) -> Vec<crate::scope_headers::StickyHeader> {
        super::file_headers(layout, scroll, scroll + height, 18.0, scopes)
    }

    #[test]
    fn a_definition_still_on_screen_is_not_pinned() {
        let mapped = crate::ui::viewer::map_file(40);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let scopes = vec![
            scope(1, 40, "mod fixtures"),
            scope(10, 30, "fn file_session()"),
        ];
        // Line 10 is immediately below the module pin.
        let visible = file_pins(&layout, 8.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            visible
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![1]
        );

        let above = file_pins(&layout, 9.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            above
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![1, 10]
        );
    }

    #[test]
    fn a_sliver_below_a_pin_does_not_keep_a_method_hidden() {
        let mapped = crate::ui::viewer::map_file(40);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let scopes = [
            scope(1, 40, "impl ReviewApp"),
            scope(10, 30, "fn install_prepared()"),
        ];
        let pins = file_pins(&layout, 9.0 * 18.0 - 1.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            pins.iter().map(|pin| pin.target_line).collect::<Vec<_>>(),
            [1, 10]
        );
    }

    #[test]
    fn ending_scopes_leave_the_next_method_readable() {
        let mapped = crate::ui::viewer::map_file(40);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let scopes = [
            scope(1, 40, "impl ReviewApp"),
            scope(3, 11, "fn previous()"),
            scope(5, 10, "fn inner()"),
            scope(12, 30, "fn install_prepared()"),
        ];
        // Lines 10 and 11 close the previous scopes. Three pins would hide line 12.
        let pins = file_pins(&layout, 9.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            pins.iter().map(|pin| pin.target_line).collect::<Vec<_>>(),
            [1]
        );
    }

    #[test]
    fn a_full_stack_makes_room_for_a_covered_method() {
        let mapped = crate::ui::viewer::map_file(40);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let scopes = [
            scope(1, 40, "mod outer"),
            scope(2, 39, "mod inner"),
            scope(3, 38, "impl ReviewApp"),
            scope(12, 30, "fn install_prepared()"),
        ];
        // The three existing pins cover lines 10–12.
        let pins = file_pins(&layout, 9.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            pins.iter().map(|pin| pin.target_line).collect::<Vec<_>>(),
            [2, 3, 12]
        );
    }

    #[test]
    fn unified_diff_pins_a_method_covered_by_its_impl() {
        let source = "impl crate::ui::ReviewApp {
    // Session setup
    pub(super) fn install_prepared(&mut self) {
        self.cancel_index();
        self.cancel_analysis();
    }
}";
        let scopes = crate::scope_headers::scan_scopes(source, crate::scope_headers::Family::Rust);
        let patch = format!("@@ -1,7 +1,7 @@\n {}\n", source.replace('\n', "\n "));
        let parsed = crate::diff::parse_unified(&patch);
        let model = crate::diff::unified_model(&parsed.lines);
        let mapped = crate::ui::viewer::map_unified_model(&model);
        let ctx = egui::Context::default();
        let row_h = crate::ui::appearance::code_metrics(&ctx).row_h;
        let layout = crate::ui::viewer::layout_document(&mapped, &[], row_h, |_| 0.0);
        let body = DiffBody::Unified(&model);
        let top = layout
            .strips
            .iter()
            .find(|placed| {
                matches!(placed.strip, crate::ui::viewer::Strip::Code { row, .. }
                if content_pair(body, row).is_some_and(|(_, new)| new == Some(3)))
            })
            .expect("method declaration")
            .y;
        let frame = || {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                super::paint_diff_scopes(
                    ui,
                    &layout,
                    Some(egui::vec2(0.0, top)),
                    Some(ui.max_rect()),
                    body,
                    &[],
                    &scopes,
                    0.0,
                    super::PinColors {
                        old: None,
                        new: None,
                    },
                    None,
                    None,
                    &mut Vec::new(),
                );
            })
        };
        // The first frame sizes the floating area.
        frame().textures_delta.clear();
        let mut output = frame();
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().trim()),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "impl crate::ui::ReviewApp",
                "pub(super) fn install_prepared(&mut self)"
            ]
        );
    }

    #[test]
    fn a_visible_diff_definition_is_not_pinned() {
        let parsed = crate::diff::parse_unified(
            "@@ -1,6 +1,6 @@\n fn file_session() {\n     let a = 1;\n     let b = 2;\n     let c = 3;\n     let d = 4;\n }\n",
        );
        let model = crate::diff::unified_model(&parsed.lines);
        let mapped = crate::ui::viewer::map_unified_model(&model);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let body = DiffBody::Unified(&model);
        let scopes = vec![scope(1, 6, "fn file_session()")];
        let fn_y = layout
            .strips
            .iter()
            .find(|placed| {
                matches!(
                    placed.strip,
                    crate::ui::viewer::Strip::Code { row, .. } if row == 1
                )
            })
            .expect("function row")
            .y;
        // The sample point is the body, which is what the old pin-height walk
        // did, while the definition row is still inside the viewport.
        let (old_line, new_line) = first_diff_lines(&layout, fn_y + 18.0, body).expect("body line");
        let headers = super::off_screen_headers(
            crate::scope_headers::diff_sticky_headers(&[], &scopes, old_line, new_line),
            &super::lines_on_screen(&layout, 0.0, fn_y + 18.0 * 8.0, Some(body)),
        );
        assert!(
            headers.iter().all(|header| header.target_line != 1),
            "the definition row is on screen, got {headers:?}"
        );

        let (old_line, new_line) = first_diff_lines(&layout, fn_y + 18.0, body).expect("body line");
        let headers = super::off_screen_headers(
            crate::scope_headers::diff_sticky_headers(&[], &scopes, old_line, new_line),
            &super::lines_on_screen(&layout, fn_y + 18.0, 18.0 * 20.0, Some(body)),
        );
        assert!(
            headers.iter().any(|header| header.target_line == 1),
            "the definition has left the viewport, got {headers:?}"
        );
    }

    #[test]
    fn a_wrapped_signature_is_not_pinned_while_a_later_line_is_visible() {
        let source = "\
pub(in crate::ui) fn file_session(
    root: PathBuf,
    index: SymbolIndex,
    revision: Revision,
    scroll: Option<super::ScrollRequest>,
    open_path: Option<&str>,
    path: &str,
    source: &str,
) -> Session {
    let body = 1;
    let more = 2;
}
";
        let scopes = crate::scope_headers::scan_scopes(source, crate::scope_headers::Family::Rust);
        let function = scopes
            .iter()
            .find(|scope| scope.label.contains("file_session"))
            .expect("function");
        assert!(
            function.header_lines.len() > 1
                && function
                    .header_lines
                    .iter()
                    .any(|line| line.contains("source: &str")),
            "the parameter lines belong to the signature, got {:?}",
            function.header_lines
        );
        let mapped = crate::ui::viewer::map_file(source.lines().count());
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let tail = 9u32; // The closing line is beyond the eight cached color lines.
        let row_top =
            |line: u32| f32::from(u16::try_from(line.saturating_sub(1)).unwrap_or(0)) * 18.0;
        let still_reading = file_pins(&layout, row_top(tail), 18.0 * 12.0, &scopes);
        assert!(
            still_reading
                .iter()
                .all(|header| header.target_line != function.start_line),
            "a later signature line is on screen, got {still_reading:?}"
        );
        let past = file_pins(
            &layout,
            row_top(tail.saturating_add(1)),
            18.0 * 12.0,
            &scopes,
        );
        assert!(
            past.iter()
                .any(|header| header.target_line == function.start_line),
            "the signature has left the viewport, got {past:?}"
        );
    }

    #[test]
    fn a_wrapped_diff_signature_is_not_pinned_while_a_later_line_is_visible() {
        let parsed = crate::diff::parse_unified(
            "@@ -1,7 +1,7 @@\n pub fn file_session(\n     root: PathBuf,\n     source: &str,\n ) -> Session {\n     let body = 1;\n     let more = 2;\n }\n",
        );
        let model = crate::diff::unified_model(&parsed.lines);
        let mapped = crate::ui::viewer::map_unified_model(&model);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let body = DiffBody::Unified(&model);
        let scopes = vec![crate::scope_headers::Scope {
            start_line: 1,
            header_end_line: 4,
            end_line: 7,
            label: "pub fn file_session(root: PathBuf, source: &str) -> Session".to_owned(),
            header_lines: vec![
                "pub fn file_session(".to_owned(),
                "    root: PathBuf,".to_owned(),
                "    source: &str,".to_owned(),
                ") -> Session {".to_owned(),
            ],
        }];
        let row_y = |line: u32| {
            layout
                .strips
                .iter()
                .find_map(|placed| {
                    let crate::ui::viewer::Strip::Code {
                        row, folded: false, ..
                    } = placed.strip
                    else {
                        return None;
                    };
                    let (_, new) = content_pair(body, row)?;
                    (new == Some(line)).then_some(placed.y)
                })
                .expect("source row")
        };
        let pins_at = |line: u32| {
            let top = row_y(line);
            let (old_line, new_line) = first_diff_lines(&layout, top, body).expect("visible line");
            super::off_screen_headers(
                crate::scope_headers::diff_sticky_headers(&[], &scopes, old_line, new_line),
                &super::lines_on_screen(&layout, top, 18.0 * 12.0, Some(body)),
            )
        };
        let still_reading = pins_at(3);
        assert!(
            still_reading.iter().all(|header| header.target_line != 1),
            "the parameter line is still on screen, got {still_reading:?}"
        );
        let past = pins_at(5);
        assert!(
            past.iter().any(|header| header.target_line == 1),
            "the signature has left the diff, got {past:?}"
        );
    }

    fn split_line(left: Option<u32>, right: Option<u32>) -> crate::diff::SplitRow {
        crate::diff::SplitRow {
            left_kind: left.map(|_| LineKind::Context),
            left_no: left,
            left_text: left.map(|_| "left".to_owned()),
            right_kind: right.map(|_| LineKind::Context),
            right_no: right,
            right_text: right.map(|_| "right".to_owned()),
        }
    }

    fn hunk_row() -> crate::diff::SplitRow {
        crate::diff::SplitRow {
            left_kind: Some(LineKind::HunkHeader),
            left_no: None,
            left_text: Some("@@".to_owned()),
            right_kind: None,
            right_no: None,
            right_text: None,
        }
    }

    #[test]
    fn split_panes_pin_the_scope_on_each_side() {
        let rows = vec![
            split_line(Some(12), Some(42)),
            split_line(Some(13), Some(43)),
        ];
        let mapped = crate::ui::viewer::map_split(&rows);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let body = DiffBody::Split(&rows);
        let screen = super::lines_on_screen(&layout, 0.0, 18.0 * 8.0, Some(body));
        let old = super::headers_for_side(
            &layout,
            0.0,
            18.0 * 8.0,
            body,
            &[scope(1, 20, "fn alpha()")],
            HeaderSide::Before,
            &screen,
        );
        let new = super::headers_for_side(
            &layout,
            0.0,
            18.0 * 8.0,
            body,
            &[scope(30, 50, "fn beta()")],
            HeaderSide::After,
            &screen,
        );
        let names = |headers: &[crate::scope_headers::StickyHeader]| -> Vec<String> {
            headers.iter().map(|header| header.name.clone()).collect()
        };
        assert_eq!(names(&old), vec!["fn alpha()".to_owned()]);
        assert_eq!(names(&new), vec!["fn beta()".to_owned()]);
        assert_eq!(old[0].side, HeaderSide::Before);
        assert_eq!(new[0].side, HeaderSide::After);
    }

    #[test]
    fn a_blank_pane_keeps_only_the_scope_that_continues_through_the_gap() {
        let rows = vec![
            split_line(Some(10), Some(10)),
            split_line(None, Some(11)),
            split_line(None, Some(12)),
        ];
        let mapped = crate::ui::viewer::map_split(&rows);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let body = DiffBody::Split(&rows);
        let top = 18.0;
        let bottom = 18.0 * 3.0;
        let screen = super::lines_on_screen(&layout, top, bottom - top, Some(body));
        let continuing = super::headers_for_side(
            &layout,
            top,
            bottom,
            body,
            &[scope(1, 20, "fn alpha()")],
            HeaderSide::Before,
            &screen,
        );
        let ended = super::headers_for_side(
            &layout,
            top,
            bottom,
            body,
            &[scope(1, 10, "fn alpha()")],
            HeaderSide::Before,
            &screen,
        );
        assert_eq!(
            continuing
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert!(
            ended.is_empty(),
            "a scope that ended on the last real line does not cover the gap, got {ended:?}"
        );
    }

    #[test]
    fn a_blank_side_does_not_pin_the_next_hunk() {
        let rows = vec![
            split_line(Some(20), Some(20)),
            split_line(None, Some(21)),
            hunk_row(),
            split_line(Some(80), Some(40)),
        ];
        let mapped = crate::ui::viewer::map_split(&rows);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let body = DiffBody::Split(&rows);
        let top = 18.0;
        let bottom = 18.0 * 4.0;
        let names = |scopes: &[crate::scope_headers::Scope]| {
            super::stack_headers(&layout, Some(body), top, bottom, 18.0, |anchor| {
                let screen = super::lines_on_screen(&layout, anchor, bottom - anchor, Some(body));
                super::headers_for_side(
                    &layout,
                    anchor,
                    bottom,
                    body,
                    scopes,
                    HeaderSide::Before,
                    &screen,
                )
            })
            .into_iter()
            .map(|header| header.name)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&[scope(1, 30, "fn alpha()"), scope(70, 90, "fn beta()")]),
            ["fn alpha()"],
            "covering the gap must not pull a pin from the next hunk"
        );
        assert_eq!(names(&[scope(1, 30, "fn alpha()")]), vec!["fn alpha()"]);
        assert_eq!(
            names(&[scope(70, 90, "fn beta()")]),
            Vec::<String>::new(),
            "the blank rows are the gap after alpha, not the start of beta"
        );
        assert_eq!(names(&[scope(1, 20, "fn alpha()")]), Vec::<String>::new());

        let on_header = 18.0 * 2.0;
        let following = super::headers_for_side(
            &layout,
            on_header,
            18.0 * 4.0,
            body,
            &[scope(70, 90, "fn beta()")],
            HeaderSide::Before,
            &super::lines_on_screen(&layout, on_header, 18.0 * 2.0, Some(body)),
        );
        assert_eq!(
            following
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            vec!["fn beta()"]
        );

        let before_beta = 18.0 * 3.0;
        let still_blank = super::headers_for_side(
            &layout,
            on_header,
            before_beta,
            body,
            &[scope(1, 30, "fn alpha()")],
            HeaderSide::Before,
            &super::lines_on_screen(&layout, on_header, before_beta - on_header, Some(body)),
        );
        assert_eq!(
            still_blank
                .iter()
                .map(|header| header.name.as_str())
                .collect::<Vec<_>>(),
            Vec::<&str>::new(),
            "a hunk header starts the next section, even before that side has a line"
        );
    }

    #[test]
    fn a_find_bar_on_the_right_of_a_split_pane_does_not_drop_the_pin() {
        let column = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
        let pane = egui::Rect::from_min_max(egui::pos2(400.0, 0.0), egui::pos2(800.0, 400.0));
        let bar = egui::Rect::from_min_max(egui::pos2(460.0, 0.0), egui::pos2(780.0, 22.0));
        let held = crate::ui::sticky_scope::stack_screen_top(pane, Some(bar), 18.0, column.left());
        assert!((held - pane.top()).abs() < 0.01);
        let dropped = crate::ui::sticky_scope::stack_screen_top(pane, Some(bar), 18.0, pane.left());
        assert!(dropped > pane.top() + 1.0);
    }
}
