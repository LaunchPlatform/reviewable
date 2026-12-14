//! Choose which scopes to pin from the rows actually on screen.

use super::GUTTER_W;
use super::ROW_H;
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
    let origin = pin_document_y(scroll, viewport, avoid);
    let line = settled_file_line(layout, origin, scopes)?;
    let headers = sticky_headers(scopes, line);
    let painted = paint_headers(ui, viewport, GUTTER_W, avoid, &headers, colors, None);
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
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    if old_scopes.is_empty() && new_scopes.is_empty() {
        return None;
    }
    let viewport = viewport?;
    let scroll = scroll_y(offset);
    let origin = pin_document_y(scroll, viewport, avoid);
    let (old_line, new_line) = settled_diff_lines(layout, origin, body, old_scopes, new_scopes)?;
    let headers = diff_sticky_headers(old_scopes, new_scopes, old_line, new_line);
    if headers.is_empty() {
        return None;
    }
    let painted = paint_headers(
        ui,
        viewport,
        GUTTER_W + gutter_extra,
        avoid,
        &headers,
        colors.new,
        colors.old,
    );
    if let Some(index) = painted.activated
        && let Some(header) = headers.get(index)
        && let Some((row, line)) = diff_reveal(body, header)
    {
        cmds.push(Cmd::RevealScope {
            row,
            line,
            side: pulse_side(header.side),
        });
    }
    painted.rect
}

struct PaintedPins {
    rect: Option<egui::Rect>,
    activated: Option<usize>,
}

fn paint_headers(
    ui: &mut egui::Ui,
    viewport: egui::Rect,
    text_inset: f32,
    avoid: Option<egui::Rect>,
    headers: &[StickyHeader],
    new_side: Option<&Highlighted>,
    old_side: Option<&Highlighted>,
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
            HeaderSide::Old => old_side,
            HeaderSide::New | HeaderSide::File => new_side,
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
    let report = crate::ui::sticky_scope::show(
        ui,
        &StickyScopeProps {
            viewport,
            lines: &lines,
            text_inset,
            row_height: ROW_H,
            avoid,
        },
    );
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
        HeaderSide::Old => Some(0),
        HeaderSide::New => Some(1),
        HeaderSide::File => None,
    }
}

fn scroll_y(offset: Option<egui::Vec2>) -> f32 {
    offset.map_or(0.0, |offset| offset.y.max(0.0))
}

fn pin_document_y(scroll_y: f32, viewport: egui::Rect, avoid: Option<egui::Rect>) -> f32 {
    let screen = crate::ui::sticky_scope::stack_screen_top(viewport, avoid, ROW_H);
    scroll_y + (screen - viewport.top()).max(0.0)
}

fn settled_file_line(layout: &ViewerLayout, origin: f32, scopes: &[Scope]) -> Option<u32> {
    let mut line = file_line_at(layout, origin)?;
    for _ in 0..6 {
        let headers = sticky_headers(scopes, line);
        let under = origin + crate::count_f32(headers.len()) * ROW_H;
        let Some(next) = file_line_at(layout, under) else {
            break;
        };
        if next == line {
            break;
        }
        line = next;
    }
    Some(line)
}

fn settled_diff_lines(
    layout: &ViewerLayout,
    origin: f32,
    body: DiffBody<'_>,
    old_scopes: &[Scope],
    new_scopes: &[Scope],
) -> Option<(Option<u32>, Option<u32>)> {
    let mut pair = first_diff_lines(layout, origin, body)?;
    for _ in 0..6 {
        let headers = diff_sticky_headers(old_scopes, new_scopes, pair.0, pair.1);
        let under = origin + crate::count_f32(headers.len()) * ROW_H;
        let Some(next) = first_diff_lines(layout, under, body) else {
            break;
        };
        if next == pair {
            break;
        }
        pair = next;
    }
    Some(pair)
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
            if row.left_kind == Some(LineKind::Hunk)
                || (row.left_no.is_none() && row.right_no.is_none())
            {
                return None;
            }
            Some((row.left_no, row.right_no))
        }
        DiffBody::Unified(model) => {
            let row = model.rows.get(row)?;
            if row.kind == LineKind::Hunk || (row.old_no.is_none() && row.new_no.is_none()) {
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
            .filter(|row| row.left_kind != Some(LineKind::Hunk))
            .map(|row| RenderedLine {
                old: row.left_no,
                new: row.right_no,
            })
            .collect(),
        DiffBody::Unified(model) => {
            let mut lines = Vec::new();
            for row in &model.rows {
                if row.kind == LineKind::Hunk {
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
            row.left_kind != Some(LineKind::Hunk)
                && match side {
                    HeaderSide::Old => row.left_no == Some(line),
                    HeaderSide::New | HeaderSide::File => row.right_no == Some(line),
                }
        }),
        DiffBody::Unified(model) => match side {
            HeaderSide::Old => model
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
            HeaderSide::New | HeaderSide::File => {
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
        assert_eq!(model.rows[0].kind, LineKind::Hunk);
        assert!(content_pair(DiffBody::Unified(&model), 0).is_none());
        let pair = content_pair(DiffBody::Unified(&model), 1).expect("context row");
        assert!(pair.0.is_some() || pair.1.is_some());
        let mapped = crate::ui::viewer::map_unified_model(&model);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let (old_line, new_line) =
            first_diff_lines(&layout, 0.0, DiffBody::Unified(&model)).expect("visible line");
        assert!(old_line.is_some() || new_line.is_some());
        let source = new_line.or(old_line).expect("source line");
        let row = row_for_source(DiffBody::Unified(&model), HeaderSide::New, source);
        assert_eq!(row, Some(2));
        let header = crate::scope_headers::StickyHeader {
            name: "context".to_owned(),
            label: "context".to_owned(),
            target_line: source,
            end_line: source,
            side: HeaderSide::New,
            header_lines: Vec::new(),
        };
        let (revealed_row, revealed_line) =
            super::diff_reveal(DiffBody::Unified(&model), &header).expect("reveal");
        assert_eq!(revealed_row, 2);
        assert_eq!(revealed_line, source);
        assert_eq!(super::pulse_side(HeaderSide::New), Some(1));
        assert_eq!(super::pulse_side(HeaderSide::Old), Some(0));
        assert_eq!(super::pulse_side(HeaderSide::File), None);
    }
}
