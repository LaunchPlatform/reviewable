//! Text selection: locations, ranges, copy text, and the selection paint.

use crate::analysis::interaction::name_span;
use crate::diff::ParsedDiff;
use crate::ui::CodePane;
use crate::ui::CodeSelection;
use crate::ui::DiffMode;
use crate::ui::LocHit;
use crate::ui::RepositorySession;
use crate::ui::RowGeom;
use crate::ui::SourceDocument;
use crate::ui::TextLoc;

pub(super) struct SelCols {
    from: usize,
    to: usize,
    caret: bool,
}

pub(super) struct SelPaint<'a> {
    pub(super) galley: &'a egui::Galley,
    pub(super) origin: egui::Pos2,
    pub(super) row_rect: egui::Rect,
    pub(super) text: &'a str,
    pub(super) row: usize,
    pub(super) display_pane: CodePane,
    pub(super) selection: Option<CodeSelection>,
    pub(super) focused: bool,
}

fn ordered_locs(anchor: TextLoc, head: TextLoc) -> (TextLoc, TextLoc) {
    if (anchor.row, anchor.col) <= (head.row, head.col) {
        (anchor, head)
    } else {
        (head, anchor)
    }
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    if end <= start {
        return String::new();
    }
    text.chars().skip(start).take(end - start).collect()
}

/// Seed a search with the selected part of the first line in document order.
pub(in crate::ui) fn selection_query(
    center: Option<&SourceDocument>,
    painted_mode: DiffMode,
    selection: Option<CodeSelection>,
) -> Option<String> {
    let selection = selection?;
    let (start, end) = ordered_locs(selection.anchor, selection.head);
    let text = super::line_at(
        center?,
        painted_mode,
        start.row,
        selection.display_pane.index(),
    );
    let until = if start.row == end.row {
        end.col
    } else {
        usize::MAX
    };
    let query = slice_chars(text, start.col, until);
    (!query.is_empty()).then_some(query)
}

/// Source text between two carets. A drag and its reverse select the same range.
pub(in crate::ui) fn range_text(lines: &[&str], anchor: TextLoc, head: TextLoc) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let (start, mut end) = ordered_locs(anchor, head);
    let last = lines.len() - 1;
    if start.row > last {
        return String::new();
    }
    // A drag onto the trailing deletion marker ends after the last source character.
    if end.row > last {
        end.col = lines[last].chars().count();
    }
    let end_row = end.row.min(last);
    if start.row == end_row && start.col == end.col {
        return String::new();
    }
    if start.row == end_row {
        return slice_chars(lines[start.row], start.col, end.col);
    }
    let mut out = slice_chars(lines[start.row], start.col, usize::MAX);
    for line in &lines[start.row + 1..end_row] {
        out.push('\n');
        out.push_str(line);
    }
    out.push('\n');
    out.push_str(&slice_chars(lines[end_row], 0, end.col));
    out
}

pub(super) fn center_lines(center: &SourceDocument, mode: DiffMode, side: u8) -> Vec<String> {
    match center {
        SourceDocument::None => Vec::new(),
        SourceDocument::File { lines, .. } => lines.to_vec(),
        SourceDocument::Diff { parsed, cache, .. } => {
            if mode == DiffMode::Split {
                parsed
                    .rows
                    .iter()
                    .map(|row| {
                        if side == 1 {
                            row.right_text.clone().unwrap_or_default()
                        } else {
                            row.left_text.clone().unwrap_or_default()
                        }
                    })
                    .collect()
            } else {
                cache
                    .unified
                    .source_rows()
                    .iter()
                    .map(|row| row.text.clone())
                    .collect()
            }
        }
    }
}

impl crate::ui::CodeState {
    pub(in crate::ui) fn quote_selection(
        &mut self,
        ctx: &egui::Context,
        center: &SourceDocument,
        mode: DiffMode,
    ) {
        let Some((selection, action)) = self.quote_menu.take() else {
            return;
        };
        let (start, end) = ordered_locs(selection.anchor, selection.head);
        let lines = (start.row..=end.row)
            .map(|row| super::line_at(center, mode, row, selection.display_pane.index()))
            .collect::<Vec<_>>();
        let text = range_text(
            &lines,
            TextLoc { row: 0, ..start },
            TextLoc {
                row: end.row - start.row,
                ..end
            },
        );
        let base = matches!(center, SourceDocument::Diff { .. })
            && selection.display_pane == CodePane::Left;
        let line = |row: usize| match center {
            SourceDocument::File { .. } => u32::try_from(row + 1).ok(),
            SourceDocument::Diff { parsed, .. } if mode == DiffMode::Split => {
                let row = parsed.rows.get(row)?;
                if base { row.left_no } else { row.right_no }
            }
            SourceDocument::Diff { cache, .. } => cache.unified.rows.get(row)?.new_no,
            SourceDocument::None => None,
        };
        let mut numbers = (start.row..=end.row).filter_map(line);
        let range = numbers
            .next()
            .map(|first| (base, first, numbers.next_back().unwrap_or(first)));
        crate::ui::ai::quotes::code(ctx, text, action, range);
    }
}

pub(in crate::ui) fn selected_text(
    session: &RepositorySession,
    mode: DiffMode,
    selection: CodeSelection,
) -> String {
    let owned = center_lines(&session.center, mode, selection.display_pane.index());
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    range_text(&lines, selection.anchor, selection.head)
}

#[derive(Clone, Copy)]
pub(super) enum SelectionExtend {
    Replace,
    Extend,
}

pub(super) fn apply_press(
    selection: &mut Option<CodeSelection>,
    hit: LocHit,
    extend: SelectionExtend,
) {
    if matches!(extend, SelectionExtend::Extend)
        && let Some(current) = selection.as_mut()
        && current.display_pane == hit.display_pane
    {
        current.head = hit.loc;
        current.dragging = true;
        return;
    }
    *selection = Some(CodeSelection {
        anchor: hit.loc,
        head: hit.loc,
        display_pane: hit.display_pane,
        dragging: true,
    });
}

pub(super) fn char_at(galley: &egui::Galley, origin: egui::Pos2, pos: egui::Pos2) -> usize {
    galley.cursor_from_pos(pos - origin).index.0
}

pub(super) fn gutter_line_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<(u8, u32)> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x < geom.text_left && geom.line_no.is_some())?;
    Some((geom.display_pane.index(), geom.line_no?))
}

pub(super) fn loc_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<LocHit> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x >= geom.text_left)?;
    Some(LocHit {
        loc: TextLoc {
            row: geom.row,
            col: char_at(&geom.galley, geom.origin, pos),
        },
        display_pane: geom.display_pane,
    })
}

pub(super) fn loc_on_side(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<TextLoc> {
    let geom = nearest_geom(geoms, pos, side)?;
    Some(TextLoc {
        row: geom.row,
        col: char_at(&geom.galley, geom.origin, pos),
    })
}

pub(super) fn nearest_geom(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<&RowGeom> {
    let mut best: Option<&RowGeom> = None;
    let mut best_dy = f32::INFINITY;
    for geom in geoms
        .iter()
        .filter(|geom| geom.display_pane.index() == side)
    {
        let dy = vertical_distance(geom.rect, pos.y);
        let replace = match best {
            None => true,
            Some(current) => {
                dy < best_dy
                    || (dy <= best_dy && geom.rect.contains(pos) && !current.rect.contains(pos))
            }
        };
        if replace {
            best = Some(geom);
            best_dy = dy;
        }
    }
    best
}

pub(super) fn vertical_distance(rect: egui::Rect, y: f32) -> f32 {
    if y < rect.top() {
        rect.top() - y
    } else if y > rect.bottom() {
        y - rect.bottom()
    } else {
        0.0
    }
}

pub(super) fn selection_cols(text: &str, row: usize, selection: CodeSelection) -> Option<SelCols> {
    let (start, end) = ordered_locs(selection.anchor, selection.head);
    if row < start.row || row > end.row {
        return None;
    }
    let count = text.chars().count();
    let caret = start.row == end.row && start.col == end.col;
    let from = if row == start.row {
        start.col.min(count)
    } else {
        0
    };
    let to = if caret {
        from
    } else if row == end.row {
        end.col.min(count)
    } else {
        count
    };
    Some(SelCols { from, to, caret })
}

pub(super) fn paint_text_selection(
    painter: &egui::Painter,
    paint: &SelPaint<'_>,
    shade: crate::ui::appearance::Shade,
) {
    let Some(selection) = paint.selection else {
        return;
    };
    if selection.display_pane != paint.display_pane {
        return;
    }
    let Some(cols) = selection_cols(paint.text, paint.row, selection) else {
        return;
    };
    let wrapped = paint.galley.rows.len() > 1;
    if cols.caret {
        if !paint.focused {
            return;
        }
        let cursor = paint.galley.pos_from_cursor(egui::text::CCursor {
            index: cols.from.into(),
            prefer_next_row: wrapped,
        });
        let x = paint.origin.x + cursor.min.x;
        let (top, bottom) = if wrapped {
            (paint.origin.y + cursor.min.y, paint.origin.y + cursor.max.y)
        } else {
            (paint.row_rect.top() + 1.0, paint.row_rect.bottom() - 1.0)
        };
        let caret = egui::Rect::from_min_max(egui::pos2(x, top), egui::pos2(x + 1.0, bottom));
        painter.rect_filled(caret, 0., caret_color(shade));
        return;
    }
    if wrapped {
        for local in super::wrap::visual_char_rects(paint.galley, cols.from, cols.to) {
            painter.rect_filled(
                local.translate(paint.origin.to_vec2()),
                0.0,
                selection_fill(),
            );
        }
        return;
    }
    let start = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.from));
    let end = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.to));
    let mut x0 = paint.origin.x + start.min.x;
    let mut x1 = paint.origin.x + end.min.x;
    if (x1 - x0).abs() < 1.0 {
        x1 = x0 + 4.0;
    }
    if x1 < x0 {
        std::mem::swap(&mut x0, &mut x1);
    }
    let rect = egui::Rect::from_min_max(
        egui::pos2(x0, paint.row_rect.top()),
        egui::pos2(x1, paint.row_rect.bottom()),
    );
    painter.rect_filled(rect, 0.0, selection_fill());
}

fn caret_color(shade: crate::ui::appearance::Shade) -> egui::Color32 {
    match shade {
        crate::ui::appearance::Shade::Dark => egui::Color32::from_rgb(236, 242, 255),
        crate::ui::appearance::Shade::Light => egui::Color32::from_rgb(20, 48, 84),
    }
}

/// Fill of a dragged selection.
pub(super) fn selection_fill() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(80, 150, 230, 140)
}

pub(super) fn word_selection(
    text: &str,
    col: usize,
    row: usize,
    display_pane: CodePane,
) -> Option<CodeSelection> {
    let (start, end) = word_span(text, col)?;
    Some(CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        display_pane,
        dragging: false,
    })
}

pub(super) fn jump_caret(
    parsed: &ParsedDiff,
    unified: &crate::diff::UnifiedModel,
    mode: DiffMode,
    row: usize,
    name: &str,
    span: Option<(usize, usize)>,
    side: Option<u8>,
) -> CodeSelection {
    let place = |text: &str, display_pane: CodePane| match span {
        Some((start, end)) => span_selection(text, start, end, row, display_pane),
        None => caret_on(text, name, row, display_pane),
    };
    if mode == DiffMode::Split {
        let data = parsed.rows.get(row);
        let right = data.and_then(|row| row.right_text.as_deref()).unwrap_or("");
        let left = data.and_then(|row| row.left_text.as_deref()).unwrap_or("");
        if side == Some(1) || (side.is_none() && name_span(right, name).is_some()) {
            place(right, CodePane::Right)
        } else {
            place(left, CodePane::Left)
        }
    } else {
        let text = unified.rows.get(row).map_or("", |line| line.text.as_str());
        place(text, CodePane::Single)
    }
}

pub(in crate::ui) fn span_selection(
    text: &str,
    start: usize,
    end: usize,
    row: usize,
    display_pane: CodePane,
) -> CodeSelection {
    let count = text.chars().count();
    let start = start.min(count);
    let end = end.min(count).max(start);
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        display_pane,
        dragging: false,
    }
}

pub(super) fn caret_on(
    text: &str,
    name: &str,
    row: usize,
    display_pane: CodePane,
) -> CodeSelection {
    let (start, end) = name_span(text, name).unwrap_or((0, 0));
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        display_pane,
        dragging: false,
    }
}

pub(in crate::ui) fn selection_nonempty(selection: Option<CodeSelection>) -> bool {
    selection.is_some_and(|selection| selection.anchor != selection.head)
}
impl crate::ui::CodeState {
    pub(in crate::ui) fn select_all(
        &mut self,
        center: &SourceDocument,
        mode: DiffMode,
        focused: u8,
    ) {
        let display_pane =
            if mode == DiffMode::Split && matches!(center, SourceDocument::Diff { .. }) {
                CodePane::split(focused)
            } else {
                CodePane::Single
            };
        let len = match center {
            SourceDocument::None => return,
            SourceDocument::File { lines, .. } => lines.len(),
            SourceDocument::Diff { parsed, .. } if mode == DiffMode::Split => parsed.rows.len(),
            SourceDocument::Diff { cache, .. } => cache.unified.source_rows().len(),
        };
        self.selection = len.checked_sub(1).map(|row| CodeSelection {
            anchor: TextLoc { row: 0, col: 0 },
            head: TextLoc {
                row,
                col: super::line_at(center, mode, row, display_pane.index())
                    .chars()
                    .count(),
            },
            display_pane,
            dragging: false,
        });
        self.focused = true;
    }
}

/// Maximal run of Unicode letters, numbers, and `_` that contains `char_idx`.
/// Punctuation, including `.` and `(`, ends the run. This is not a syntax node.
fn word_span(text: &str, char_idx: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_word_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = char_idx + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::{DiffMode, SourceDocument, TextLoc, selection_query, span_selection};

    #[test]
    fn selection_query_uses_character_columns_in_document_order() {
        let center = SourceDocument::file(
            "a.rs".into(),
            vec!["λ東é!".into(), "next".into()],
            crate::ui::FileExtent::Full,
        );
        let mut selection = span_selection("λ東é!", 1, 3, 0, crate::ui::CodePane::Single);
        let query = |selection| selection_query(Some(&center), DiffMode::Unified, selection);
        assert_eq!(query(Some(selection)).as_deref(), Some("東é"));
        std::mem::swap(&mut selection.anchor, &mut selection.head);
        assert_eq!(query(Some(selection)).as_deref(), Some("東é"));
        selection.anchor = TextLoc { row: 1, col: 2 };
        assert_eq!(query(Some(selection)).as_deref(), Some("東é!"));
        selection.head.col = 4;
        assert_eq!(query(Some(selection)), None);
        assert_eq!(query(None), None);
    }

    #[test]
    fn selection_query_uses_the_selected_pane() {
        let center = SourceDocument::diff(
            "a.rs".into(),
            crate::diff::parse_unified("@@ -1 +1 @@\n-left\n+東é!\n"),
            crate::ui::DiffOrigin::Gitoxide,
        );
        for (side, expected) in [(0, "le"), (1, "東é")] {
            let selection = Some(span_selection(
                "東é!",
                0,
                2,
                0,
                crate::ui::CodePane::split(side),
            ));
            assert_eq!(
                selection_query(Some(&center), DiffMode::Split, selection).as_deref(),
                Some(expected)
            );
            assert_eq!(selection_query(None, DiffMode::Split, selection), None);
        }
    }
}
