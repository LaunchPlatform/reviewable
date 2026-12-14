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
    let line = file_line_at(layout, origin)?;
    let headers = off_screen_headers(
        sticky_headers(scopes, line),
        &lines_on_screen(layout, scroll, viewport.height(), None),
    );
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
    let (old_line, new_line) = first_diff_lines(layout, origin, body)?;
    let headers = off_screen_headers(
        diff_sticky_headers(old_scopes, new_scopes, old_line, new_line),
        &lines_on_screen(layout, scroll, viewport.height(), Some(body)),
    );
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

/// Source lines whose rows still intersect the viewport.
struct OnScreen {
    /// File lines, or the review side of a diff.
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
        HeaderSide::Old => &screen.old,
        HeaderSide::New | HeaderSide::File => &screen.current,
    };
    let last = header_last_line(header);
    lines
        .iter()
        .any(|line| (header.target_line..=last).contains(line))
}

/// Last source line collapsed into the pin. A one-line definition is only
/// `target_line`. A wrapped signature covers each stored header line.
fn header_last_line(header: &StickyHeader) -> u32 {
    let count = u32::try_from(header.header_lines.len()).unwrap_or(0);
    let last = header.target_line.saturating_add(count.saturating_sub(1));
    last.min(header.end_line.max(header.target_line))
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

    fn scope(start: u32, end: u32, label: &str) -> crate::scope_headers::Scope {
        crate::scope_headers::Scope {
            start_line: start,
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
        let line = super::file_line_at(layout, scroll).expect("visible line");
        super::off_screen_headers(
            crate::scope_headers::sticky_headers(scopes, line),
            &super::lines_on_screen(layout, scroll, height, None),
        )
    }

    #[test]
    fn a_definition_still_on_screen_is_not_pinned() {
        let mapped = crate::ui::viewer::map_file(40);
        let layout = crate::ui::viewer::layout_document(&mapped, &[], 18.0, |_| 0.0);
        let scopes = vec![
            scope(1, 40, "mod fixtures"),
            scope(10, 30, "fn file_session()"),
        ];
        // Line 10 is the top row. An outer scope used to pull the sample into
        // the body, which pinned this function while its row was still visible.
        let visible = file_pins(&layout, 9.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            visible
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![1]
        );

        let above = file_pins(&layout, 10.0 * 18.0, 18.0 * 24.0, &scopes);
        assert_eq!(
            above
                .iter()
                .map(|header| header.target_line)
                .collect::<Vec<_>>(),
            vec![1, 10]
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
        let span = u32::try_from(function.header_lines.len().saturating_sub(1)).unwrap_or(0);
        let tail = function.start_line.saturating_add(span);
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
}
