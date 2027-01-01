//! Soft wrap for source lines that are wider than the pane.
//!
//! Scroll mode keeps one source line on one row. Wrap mode breaks a line onto
//! the next row once it passes the text column, including a token with no
//! spaces. Heights are counted from the monospace cell width so the document
//! can place rows before those rows are painted.

use crate::diff::LineKind;
use crate::diff::SplitRow;
use crate::diff::UnifiedRow;

mod index;
use super::GUTTER_W;
use super::ROW_H;
pub(super) use index::Source;
pub(in crate::ui) use index::WrapIndex;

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
pub(in crate::ui) enum WrapLines<'a> {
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
    gutter: f32,
    pane: f32,
    full_cols: u32,
    left_cols: u32,
    right_cols: u32,
    full_width: f32,
    left_width: f32,
    right_width: f32,
    /// The pane is narrower than [`MIN_COLUMNS`], so the galley is wider than the column.
    overflow: bool,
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
            gutter: GUTTER_W,
            pane: 0.0,
            full_cols: 0,
            left_cols: 0,
            right_cols: 0,
            full_width: 0.0,
            left_width: 0.0,
            right_width: 0.0,
            overflow: false,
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

    /// Horizontal inset of review text. Split wrap is measured after the
    /// deletion gutter has gone, so the glyphs stay on that plan while the
    /// panes move.
    pub(super) fn text_inset(self, column: WrapSpan, live: f32) -> f32 {
        match column {
            WrapSpan::Side(0) => 0.0,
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
            return self.full_width + self.gutter + TEXT_PAD;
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
            return self.pitch;
        }
        let visual = match lines {
            WrapLines::File(lines) => {
                visual_rows(lines.get(row).map_or("", String::as_str), self.full_cols)
            }
            WrapLines::Unified(rows) => visual_rows(
                rows.get(row).map_or("", |line| line.text.as_str()),
                self.full_cols,
            ),
            WrapLines::Split(rows) => split_visual(rows.get(row), self),
        };
        self.height(visual)
    }

    fn height(self, visual: u32) -> f32 {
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
    let metrics = crate::ui::appearance::code_metrics(ui.ctx());
    let scroll = WrapPlan {
        pitch: metrics.row_h,
        gutter: metrics.gutter_w,
        ..WrapPlan::scroll()
    };
    if mode == LineWrap::Scroll {
        return scroll;
    }
    let font = metrics.font;
    let (glyph, natural) = ui
        .ctx()
        .fonts_mut(|fonts| (fonts.glyph_width(&font, '0'), fonts.row_height(&font)));
    if !glyph.is_finite() || glyph <= 0.0 {
        return scroll;
    }
    let pane = (pane - BAR_RESERVE).max(1.0);
    let pitch = round_px(natural.max(metrics.row_h), ui.ctx().pixels_per_point());
    let (full_budget, left_budget, right_budget) = budgets(pane, kind, metrics.gutter_w);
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
        gutter: metrics.gutter_w,
        pane,
        full_cols: full.columns,
        left_cols: left.columns,
        right_cols: right.columns,
        full_width: wrap_limit(full.columns, glyph),
        left_width: wrap_limit(left.columns, glyph),
        right_width: wrap_limit(right.columns, glyph),
        overflow,
    }
}

fn budgets(pane: f32, kind: PaneKind, gutter: f32) -> (f32, f32, f32) {
    match kind {
        PaneKind::Single { gutter_extra } => {
            let full = column_budget(gutter, pane, gutter_extra);
            (full, full, 0.0)
        }
        PaneKind::Split {
            ratio,
            reveal,
            gutter_extra,
        } => {
            let columns = super::split_columns(pane, ratio, reveal);
            (
                column_budget(gutter, pane, gutter_extra),
                column_budget(gutter, columns.left, 0.0),
                column_budget(gutter, columns.right, gutter_extra),
            )
        }
    }
}

fn column_budget(gutter: f32, width: f32, gutter_extra: f32) -> f32 {
    (width - gutter - gutter_extra - TEXT_PAD).max(1.0)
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
    #[cfg(test)]
    SCANS.set(SCANS.get() + 1);
    if columns == 0 || text.is_empty() {
        return 1;
    }
    // Ordinary source uses one cell per byte. Tabs and wide characters
    // can straddle a break, so keep the exact packing walk for those.
    if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
        return u32::try_from(text.len().div_ceil(crate::idx(columns))).unwrap_or(u32::MAX);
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
    if matches!(row.left_kind, Some(LineKind::HunkHeader)) {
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
            // Row-local offsets avoid rescanning the whole galley for every
            // fragment and keep both ends on this side of a soft break.
            let x = |col: usize| placed.pos.x + placed.x_offset((col - row_start).into());
            rects.push(span_on_row(placed.rect(), x(lo), x(hi)));
        }
        cursor = row_end;
        if cursor >= to {
            break;
        }
    }
    rects
}

fn span_on_row(row_rect: egui::Rect, mut x0: f32, mut x1: f32) -> egui::Rect {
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

#[cfg(test)]
thread_local! {
    pub(super) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
