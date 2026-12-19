//! Soft wrap for source lines that are wider than the pane.
//!
//! Scroll mode keeps one source line on one row. Wrap mode breaks a line onto
//! the next row once it passes the text column, including a token with no
//! spaces. Heights are counted from the monospace cell width so the document
//! can place rows before those rows are painted.

use crate::diff::LineKind;
use crate::diff::SplitRow;
use crate::diff::UnifiedRow;

use super::CODE_SIZE;
use super::GUTTER_W;
use super::ROW_H;

/// Room kept clear of the vertical scrollbar, and the gap after the glyphs.
const BAR_RESERVE: f32 = 14.0;
const TEXT_PAD: f32 = 16.0;
/// A pane narrower than eight columns keeps horizontal scroll. Wrapping to
/// one column would turn one source line into thousands of rows.
const MIN_COLUMNS: u32 = 8;
/// Room under a line that folds. The strip clips to its own rect, and a
/// multi-row galley fills that rect, so the last visual row needs this gap.
const INK_SLACK: f32 = 2.0;

/// How a source line uses the width of the code pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(in crate::ui) enum LineWrap {
    /// One source line is one row. The pane scrolls sideways.
    #[default]
    Scroll,
    /// A line past the pane continues on the next row.
    Wrap,
}

impl LineWrap {
    pub(in crate::ui) fn toggle(self) -> Self {
        match self {
            Self::Scroll => Self::Wrap,
            Self::Wrap => Self::Scroll,
        }
    }
}

/// Width passed to a code [`egui::text::LayoutJob`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum CodeWrap {
    Scroll,
    /// Break once `width` points are full. `pitch` is the height of one visual row.
    Pane {
        width: f32,
        pitch: f32,
    },
}

/// Which text column a span occupies when the row is wrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WrapSpan {
    /// The only column, including a hunk header that spans the row.
    Full,
    /// Left pane at 0, right pane otherwise.
    Side(usize),
}

/// Texts the height counter reads. The caller already has them in memory.
#[derive(Clone, Copy)]
pub(super) enum WrapLines<'a> {
    None,
    File(&'a [String]),
    Unified(&'a [UnifiedRow]),
    Split(&'a [SplitRow]),
}

/// One column, or the two panes of a split diff.
#[derive(Clone, Copy)]
pub(super) enum PaneKind {
    Single {
        gutter_extra: f32,
    },
    Split {
        ratio: f32,
        reveal: f32,
        gutter_extra: f32,
    },
}

/// Column counts for this frame. Scroll mode leaves the widths at zero.
#[derive(Clone, Copy, Debug)]
pub(super) struct WrapPlan {
    mode: LineWrap,
    pitch: f32,
    pane: f32,
    full_cols: u32,
    left_cols: u32,
    right_cols: u32,
    full_width: f32,
    left_width: f32,
    right_width: f32,
    /// The pane is narrower than [`MIN_COLUMNS`], so the galley is wider than the column.
    overflow: bool,
    /// Right wrap was measured with the live deletion gutter while Split closes.
    right_live_gutter: bool,
}

/// Fields mixed into the document layout cache key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WrapKey {
    pub(super) mode: u8,
    pub(super) pitch_bits: u32,
    pub(super) full: u32,
    pub(super) left: u32,
    pub(super) right: u32,
}

impl WrapPlan {
    pub(super) fn scroll() -> Self {
        Self {
            mode: LineWrap::Scroll,
            pitch: ROW_H,
            pane: 0.0,
            full_cols: 0,
            left_cols: 0,
            right_cols: 0,
            full_width: 0.0,
            left_width: 0.0,
            right_width: 0.0,
            overflow: false,
            right_live_gutter: false,
        }
    }

    /// Wrapped text that fits the pane stays at x = 0. A clamped column can still scroll.
    pub(super) fn pins_horizontal(self) -> bool {
        self.is_wrap() && !self.overflow
    }

    /// Paint rows in the live code pane. Column counts stay as measured.
    pub(super) fn paint_in(mut self, live: f32) -> Self {
        if self.is_wrap() && !self.overflow && live.is_finite() {
            self.pane = (live - BAR_RESERVE).max(1.0);
        }
        self
    }

    /// Horizontal inset of review text. Resting split wrap is measured after
    /// the deletion gutter has gone, so those glyphs stay on that plan. While
    /// Split closes, the right pane follows the live gutter with its wrap.
    pub(super) fn text_inset(self, column: WrapSpan, live: f32) -> f32 {
        match column {
            WrapSpan::Side(0) => 0.0,
            WrapSpan::Side(_) if self.right_live_gutter => live,
            WrapSpan::Side(_) if self.is_wrap() => 0.0,
            WrapSpan::Side(_) | WrapSpan::Full => live,
        }
    }

    pub(super) fn is_wrap(self) -> bool {
        self.mode == LineWrap::Wrap
    }

    /// Width a single-column row should ask for, so the scroll area does not grow sideways.
    pub(super) fn row_width(self, available: f32) -> f32 {
        if self.is_wrap() && self.pane > 1.0 && !self.overflow {
            return self.pane;
        }
        if self.overflow {
            return self.full_width + GUTTER_W + TEXT_PAD;
        }
        available.max(1.0)
    }

    pub(super) fn span_wrap(self, span: WrapSpan) -> CodeWrap {
        if !self.is_wrap() {
            return CodeWrap::Scroll;
        }
        let width = match span {
            WrapSpan::Full => self.full_width,
            WrapSpan::Side(0) => self.left_width,
            WrapSpan::Side(_) => self.right_width,
        };
        if width <= 1.0 {
            CodeWrap::Scroll
        } else {
            CodeWrap::Pane {
                width,
                pitch: self.pitch,
            }
        }
    }

    pub(super) fn key(self) -> WrapKey {
        if self.is_wrap() {
            WrapKey {
                mode: 1,
                pitch_bits: self.pitch.to_bits(),
                full: self.full_cols,
                left: self.left_cols,
                right: self.right_cols,
            }
        } else {
            WrapKey {
                mode: 0,
                pitch_bits: 0,
                full: 0,
                left: 0,
                right: 0,
            }
        }
    }

    pub(super) fn row_height(self, lines: WrapLines<'_>, row: usize) -> f32 {
        if !self.is_wrap() {
            return ROW_H;
        }
        let visual = match lines {
            WrapLines::None => 1,
            WrapLines::File(lines) => {
                visual_rows(lines.get(row).map_or("", String::as_str), self.full_cols)
            }
            WrapLines::Unified(rows) => visual_rows(
                rows.get(row).map_or("", |line| line.text.as_str()),
                self.full_cols,
            ),
            WrapLines::Split(rows) => split_visual(rows.get(row), self),
        };
        let height = self.pitch * crate::ui::kit::narrow_f32(f64::from(visual));
        if visual > 1 {
            height + INK_SLACK
        } else {
            height
        }
    }
}

/// Measure the monospace cell and the columns that fit in `pane`.
pub(super) fn measure(ui: &egui::Ui, mode: LineWrap, pane: f32, kind: PaneKind) -> WrapPlan {
    if mode == LineWrap::Scroll {
        return WrapPlan::scroll();
    }
    let font = egui::FontId::monospace(CODE_SIZE);
    let (glyph, natural) = ui
        .ctx()
        .fonts_mut(|fonts| (fonts.glyph_width(&font, '0'), fonts.row_height(&font)));
    if !glyph.is_finite() || glyph <= 0.0 {
        return WrapPlan::scroll();
    }
    let pane = (pane - BAR_RESERVE).max(1.0);
    let pitch = round_px(natural.max(ROW_H), ui.ctx().pixels_per_point());
    let (full_budget, left_budget, right_budget) = budgets(pane, kind);
    let full = columns_for(full_budget, glyph);
    let left = columns_for(left_budget, glyph);
    let right = columns_for(right_budget, glyph);
    let overflow = match kind {
        PaneKind::Single { .. } => full.clamped,
        PaneKind::Split { .. } => left.clamped || right.clamped,
    };
    WrapPlan {
        mode: LineWrap::Wrap,
        pitch,
        pane,
        full_cols: full.columns,
        left_cols: left.columns,
        right_cols: right.columns,
        full_width: wrap_limit(full.columns, glyph),
        left_width: wrap_limit(left.columns, glyph),
        right_width: wrap_limit(right.columns, glyph),
        overflow,
        right_live_gutter: false,
    }
}

/// Split is closing into Unified. The left pane keeps the resting wrap. The
/// right pane, and a hunk row that spans the frame, wrap to this frame's width.
pub(super) fn measure_closing_split(
    ui: &egui::Ui,
    mode: LineWrap,
    live_pane: f32,
    rest_pane: f32,
    ratio: f32,
    reveal: f32,
    gutter_extra: f32,
) -> WrapPlan {
    let rest = measure(
        ui,
        mode,
        rest_pane,
        PaneKind::Split {
            ratio,
            reveal: 1.0,
            gutter_extra: 0.0,
        },
    );
    let mut live = measure(
        ui,
        mode,
        live_pane,
        PaneKind::Split {
            ratio,
            reveal,
            gutter_extra,
        },
    );
    if !live.is_wrap() || !rest.is_wrap() {
        return live;
    }
    live.left_cols = rest.left_cols;
    live.left_width = rest.left_width;
    live.overflow = closing_overflow(ui, live_pane, rest_pane, ratio, reveal, gutter_extra);
    live.right_live_gutter = true;
    live
}

fn closing_overflow(
    ui: &egui::Ui,
    live_pane: f32,
    rest_pane: f32,
    ratio: f32,
    reveal: f32,
    gutter_extra: f32,
) -> bool {
    let font = egui::FontId::monospace(CODE_SIZE);
    let glyph = ui.ctx().fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    let rest_inner = (rest_pane - BAR_RESERVE).max(1.0);
    let live_inner = (live_pane - BAR_RESERVE).max(1.0);
    let (_, left_budget, _) = budgets(
        rest_inner,
        PaneKind::Split {
            ratio,
            reveal: 1.0,
            gutter_extra: 0.0,
        },
    );
    let (_, _, right_budget) = budgets(
        live_inner,
        PaneKind::Split {
            ratio,
            reveal,
            gutter_extra,
        },
    );
    columns_for(left_budget, glyph).clamped || columns_for(right_budget, glyph).clamped
}

fn budgets(pane: f32, kind: PaneKind) -> (f32, f32, f32) {
    match kind {
        PaneKind::Single { gutter_extra } => {
            let full = column_budget(pane, gutter_extra);
            (full, full, 0.0)
        }
        PaneKind::Split {
            ratio,
            reveal,
            gutter_extra,
        } => {
            let columns = super::split_columns(pane, ratio, reveal);
            (
                column_budget(pane, gutter_extra),
                column_budget(columns.left, 0.0),
                column_budget(columns.right, gutter_extra),
            )
        }
    }
}

fn column_budget(width: f32, gutter_extra: f32) -> f32 {
    (width - GUTTER_W - gutter_extra - TEXT_PAD).max(1.0)
}

struct ColumnFit {
    columns: u32,
    clamped: bool,
}

fn columns_for(budget: f32, glyph: f32) -> ColumnFit {
    if glyph <= 0.0 {
        return ColumnFit {
            columns: MIN_COLUMNS,
            clamped: true,
        };
    }
    let fit = crate::ui::kit::floor_u32(budget / glyph);
    ColumnFit {
        columns: fit.max(MIN_COLUMNS),
        clamped: fit < MIN_COLUMNS,
    }
}

fn round_px(point: f32, pixels_per_point: f32) -> f32 {
    if pixels_per_point <= 0.0 || !point.is_finite() {
        return point;
    }
    (point * pixels_per_point).round() / pixels_per_point
}

/// Width that fits `columns` cells and not one more.
pub(super) fn wrap_limit(columns: u32, glyph: f32) -> f32 {
    crate::ui::kit::narrow_f32(f64::from(columns) * f64::from(glyph)) + 0.5
}

/// Visual rows `text` occupies when each row holds `columns` cells.
///
/// An empty line is one row. A line that fills a row exactly does not grow a
/// blank row after it.
#[must_use]
pub(super) fn visual_rows(text: &str, columns: u32) -> u32 {
    if columns == 0 || text.is_empty() {
        return 1;
    }
    let mut col = 0u32;
    let mut rows = 1u32;
    for ch in text.chars() {
        let cells = cells_of(ch).clamp(1, columns);
        if col > 0 && col + cells > columns {
            rows = rows.saturating_add(1);
            col = 0;
        }
        col = col.saturating_add(cells);
    }
    rows.max(1)
}

/// Visual rows before the character at `start`. An exact fill starts the next row.
pub(super) fn rows_before(text: &str, columns: u32, start: usize) -> u32 {
    if columns == 0 || start == 0 {
        return 0;
    }
    let prefix: String = text.chars().take(start).collect();
    if prefix.is_empty() {
        return 0;
    }
    let rows = visual_rows(&prefix, columns);
    let cells = prefix
        .chars()
        .fold(0u32, |sum, ch| sum.saturating_add(cells_of(ch)));
    if cells.is_multiple_of(columns) {
        rows
    } else {
        rows.saturating_sub(1)
    }
}

/// Document offset, in points, of the visual row that contains `start`.
pub(in crate::ui) fn wrap_scroll_offset(text: &str, columns: u32, pitch: f32, start: usize) -> f32 {
    pitch * crate::ui::kit::narrow_f32(f64::from(rows_before(text, columns, start)))
}

/// Cells egui gives this scalar under the monospace face. A tab is four spaces.
fn cells_of(ch: char) -> u32 {
    match ch {
        '\t' => 4,
        ch if wide_cell(ch) => 2,
        _ => 1,
    }
}

/// East Asian wide scalars and the emoji block the fallback face draws at two cells.
fn wide_cell(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{115F}'
            | '\u{2329}'..='\u{232A}'
            | '\u{2E80}'..='\u{A4CF}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE19}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
            | '\u{1F300}'..='\u{1F64F}'
            | '\u{1F900}'..='\u{1F9FF}'
            | '\u{20000}'..='\u{3FFFD}'
    )
}

fn split_visual(row: Option<&SplitRow>, plan: WrapPlan) -> u32 {
    let Some(row) = row else {
        return 1;
    };
    if matches!(row.left_kind, Some(LineKind::Hunk)) {
        return visual_rows(row.left_text.as_deref().unwrap_or(""), plan.full_cols);
    }
    let left = visual_rows(row.left_text.as_deref().unwrap_or(""), plan.left_cols);
    let right = visual_rows(row.right_text.as_deref().unwrap_or(""), plan.right_cols);
    left.max(right)
}

/// Rects, in galley space, covering the character span `from..to`.
///
/// One rect per visual row. A span that stays on one row is a single rect.
pub(super) fn visual_char_rects(galley: &egui::Galley, from: usize, to: usize) -> Vec<egui::Rect> {
    if from >= to || galley.rows.is_empty() {
        return Vec::new();
    }
    let mut rects = Vec::new();
    let mut cursor = 0usize;
    for placed in &galley.rows {
        let count = placed.char_count_excluding_newline().0;
        let row_start = cursor;
        let row_end = cursor.saturating_add(count);
        let lo = from.max(row_start);
        let hi = to.min(row_end);
        if lo < hi {
            rects.push(span_on_row(galley, placed.rect(), lo, hi));
        }
        cursor = row_end;
        if cursor >= to {
            break;
        }
    }
    rects
}

fn span_on_row(galley: &egui::Galley, row_rect: egui::Rect, lo: usize, hi: usize) -> egui::Rect {
    // The index at a soft break is the end of one row and the start of the next.
    // The inclusive start belongs on this row. The exclusive end stays on it.
    let start = galley.pos_from_cursor(egui::text::CCursor {
        index: lo.into(),
        prefer_next_row: true,
    });
    let end = galley.pos_from_cursor(egui::text::CCursor {
        index: hi.into(),
        prefer_next_row: false,
    });
    let mut x0 = start.min.x;
    let wrapped_away = (end.min.y - start.min.y).abs() > 0.5;
    let mut x1 = if wrapped_away {
        row_rect.right()
    } else {
        end.min.x
    };
    if x1 < x0 {
        std::mem::swap(&mut x0, &mut x1);
    }
    if x1 < x0 + 2.0 {
        x1 = x0 + 4.0;
    }
    egui::Rect::from_min_max(
        egui::pos2(x0, row_rect.top()),
        egui::pos2(x1.min(row_rect.right()), row_rect.bottom()),
    )
}

#[cfg(test)]
mod tests {
    use super::rows_before;
    use super::visual_rows;

    #[test]
    fn visual_rows_counts_a_line_that_fills_the_pane() {
        assert_eq!(visual_rows("", 10), 1);
        assert_eq!(visual_rows("hello", 10), 1);
        assert_eq!(visual_rows("hello", 5), 1);
        assert_eq!(visual_rows("hello!", 5), 2);
        assert_eq!(visual_rows("abcdefgh", 4), 2);
        assert_eq!(visual_rows(&"a".repeat(20), 8), 3);
        assert_eq!(visual_rows("x", 0), 1);
        assert_eq!(visual_rows("\t\t", 8), 1);
        assert_eq!(visual_rows("\t\t\t", 8), 2);
        assert_eq!(visual_rows("ab\t", 5), 2);
        assert_eq!(visual_rows("字字字", 4), 2);
        assert_eq!(rows_before("abcdefghij", 4, 0), 0);
        assert_eq!(rows_before("abcdefghij", 4, 3), 0);
        assert_eq!(rows_before("abcdefghij", 4, 4), 1);
        assert_eq!(rows_before("abcdefghij", 4, 5), 1);
    }
}
