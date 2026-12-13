//! Choose which scopes to pin from the rows actually on screen.

use super::GUTTER_W;
use super::ROW_H;
use crate::diff::LineKind;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
use crate::scope_headers::HeaderSide;
use crate::scope_headers::RenderedLine;
use crate::scope_headers::Scope;
use crate::scope_headers::diff_sticky_headers;
use crate::scope_headers::scroll_target_line;
use crate::scope_headers::sticky_headers;
use crate::ui::Cmd;
use crate::ui::sticky_scope::StickyScopeEvent;
use crate::ui::sticky_scope::StickyScopeLine;
use crate::ui::sticky_scope::StickyScopeProps;
use crate::ui::viewer::PlacedStrip;
use crate::ui::viewer::Strip;
use crate::ui::viewer::ViewerLayout;

#[derive(Clone, Copy)]
pub(super) enum DiffBody<'a> {
    Unified(&'a UnifiedModel),
    Split(&'a [SplitRow]),
}

pub(super) fn paint_file_scopes(
    ui: &mut egui::Ui,
    layout: &ViewerLayout,
    offset: Option<egui::Vec2>,
    viewport: Option<egui::Rect>,
    scopes: &[Scope],
    avoid: Option<egui::Rect>,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    if scopes.is_empty() {
        return None;
    }
    let viewport = viewport?;
    let row = first_code_row(layout, scroll_y(offset))?;
    let line = u32::try_from(row).unwrap_or(u32::MAX).saturating_add(1);
    let headers = sticky_headers(scopes, line);
    let pins: Vec<(u32, &str)> = headers
        .iter()
        .map(|header| (header.target_line, header.name.as_str()))
        .collect();
    show_pins(ui, viewport, GUTTER_W, avoid, &pins, cmds)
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
    avoid: Option<egui::Rect>,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    if old_scopes.is_empty() && new_scopes.is_empty() {
        return None;
    }
    let viewport = viewport?;
    let (old_line, new_line) = first_diff_lines(layout, scroll_y(offset), body)?;
    let headers = diff_sticky_headers(old_scopes, new_scopes, old_line, new_line);
    if headers.is_empty() {
        return None;
    }
    let rendered = rendered_lines(body);
    let mut pins = Vec::new();
    for header in &headers {
        let Some(source_line) = scroll_target_line(header, &rendered) else {
            continue;
        };
        let Some(row) = row_for_source(body, header.side, source_line) else {
            continue;
        };
        pins.push((row, header.name.as_str()));
    }
    show_pins(ui, viewport, GUTTER_W + gutter_extra, avoid, &pins, cmds)
}

fn show_pins(
    ui: &mut egui::Ui,
    viewport: egui::Rect,
    text_inset: f32,
    avoid: Option<egui::Rect>,
    pins: &[(u32, &str)],
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    if pins.is_empty() {
        return None;
    }
    let lines: Vec<StickyScopeLine<'_>> = pins
        .iter()
        .map(|(_, label)| StickyScopeLine { label })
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
    if let Some(StickyScopeEvent::Activate { index }) = report.event
        && let Some((row, _)) = pins.get(index)
    {
        cmds.push(Cmd::ScrollToRow(*row));
    }
    report.rect
}

fn scroll_y(offset: Option<egui::Vec2>) -> f32 {
    offset.map_or(0.0, |offset| offset.y.max(0.0))
}

fn first_code_row(layout: &ViewerLayout, scroll_y: f32) -> Option<usize> {
    visible_rows(layout, scroll_y).next()
}

fn first_diff_lines(
    layout: &ViewerLayout,
    scroll_y: f32,
    body: DiffBody<'_>,
) -> Option<(Option<u32>, Option<u32>)> {
    for row in visible_rows(layout, scroll_y) {
        if let Some(pair) = content_pair(body, row) {
            return Some(pair);
        }
    }
    None
}

fn visible_rows(layout: &ViewerLayout, scroll_y: f32) -> impl Iterator<Item = usize> + '_ {
    layout
        .strips
        .iter()
        .filter_map(move |placed| code_row(placed, scroll_y))
}

fn code_row(placed: &PlacedStrip, scroll_y: f32) -> Option<usize> {
    if placed.y + placed.height <= scroll_y + 0.5 {
        return None;
    }
    match placed.strip {
        Strip::Code {
            row, folded: false, ..
        } => Some(row),
        _ => None,
    }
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
    }
}
