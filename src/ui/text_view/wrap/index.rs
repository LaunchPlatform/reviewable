//! Source lines with the same sequence of cell widths wrap identically.
//! Intern each sequence in the document worker. Only the counts depend on
//! pane width, so a layout miss does not require reading the text again.

use super::{LineKind, WrapLines, WrapPlan, WrapSpan, cells_of};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

// Bound retained storage per layout, including hostile inputs with alternating
// cell widths. A missing id falls back to the regular scalar counter.
const MAX_IDS: usize = 1 << 20;
const MAX_SHAPES: usize = 1 << 16;
const MAX_RUNS: usize = 1 << 18;
const MAX_LINE_BYTES: usize = 1 << 16;
const UNINDEXED: u32 = u32::MAX;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Run {
    width: u32,
    count: u32,
}

fn encode(text: &str, runs: &mut Vec<Run>) {
    runs.clear();
    if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
        if !text.is_empty() {
            runs.push(Run {
                width: 1,
                count: u32::try_from(text.len()).expect("bounded source line"),
            });
        }
        return;
    }
    for width in text.chars().map(cells_of) {
        if let Some(last) = runs.last_mut()
            && last.width == width
        {
            last.count += 1;
        } else {
            runs.push(Run { width, count: 1 });
        }
    }
}

fn packed(runs: &[Run], columns: u32) -> u32 {
    if columns == 0 {
        return 1;
    }
    let mut rows = 1u32;
    let mut free = columns;
    for run in runs {
        let width = run.width.min(columns);
        let fit = free / width;
        if run.count <= fit {
            free -= run.count * width;
        } else {
            // Fill the partial row, then skip homogeneous full rows. Keep
            // the final cell out of the division so an exact fill stays put.
            let remaining = run.count - fit - 1;
            let per_row = columns / width;
            rows += 1 + remaining / per_row;
            free = columns - (1 + remaining % per_row) * width;
        }
    }
    rows
}

#[derive(Default)]
pub(in crate::ui) struct WrapIndex {
    // Split has two consecutive ids per row, even for full-width hunk headers.
    ids: Vec<u32>,
    shapes: Vec<(WrapSpan, Box<[Run]>)>,
}

#[derive(Default)]
struct Builder {
    index: WrapIndex,
    maps: [HashMap<Box<[Run]>, u32>; 3],
    scratch: Vec<Run>,
    run_count: usize,
}

impl Builder {
    fn id(&mut self, text: &str, span: WrapSpan) -> u32 {
        if text.len() > MAX_LINE_BYTES {
            return UNINDEXED;
        }
        encode(text, &mut self.scratch);
        let map = &mut self.maps[match span {
            WrapSpan::Full => 0,
            WrapSpan::Side(0) => 1,
            WrapSpan::Side(_) => 2,
        }];
        if let Some(&id) = map.get(self.scratch.as_slice()) {
            return id;
        }
        if self.index.shapes.len() >= MAX_SHAPES || self.run_count + self.scratch.len() > MAX_RUNS {
            return UNINDEXED;
        }
        self.run_count += self.scratch.len();
        let id = u32::try_from(self.index.shapes.len()).expect("bounded shape count");
        map.insert(self.scratch.as_slice().into(), id);
        self.index
            .shapes
            .push((span, self.scratch.as_slice().into()));
        id
    }
}

pub(in crate::ui::text_view) struct Source<'a> {
    lines: WrapLines<'a>,
    index: &'a WrapIndex,
}

impl<'a> WrapLines<'a> {
    pub(in crate::ui::text_view) fn indexed(self, index: &'a WrapIndex) -> Source<'a> {
        Source { lines: self, index }
    }

    pub(in crate::ui) fn prepare(self, cancel: &AtomicBool) -> WrapIndex {
        let (len, panes) = match self {
            Self::File(lines) => (lines.len(), 1),
            Self::Unified(rows) => (rows.len(), 1),
            Self::Split(rows) => (rows.len(), 2),
        };
        let mut builder = Builder::default();
        let limit = len.min(MAX_IDS / panes);
        builder.index.ids.reserve_exact(limit * panes);
        for i in 0..limit {
            if cancel.load(Ordering::Relaxed) {
                return WrapIndex::default();
            }
            let id = match self {
                Self::File(lines) => builder.id(&lines[i], WrapSpan::Full),
                Self::Unified(rows) => builder.id(&rows[i].text, WrapSpan::Full),
                Self::Split(rows) => {
                    let row = &rows[i];
                    let left = row.left_text.as_deref().unwrap_or("");
                    if row.left_kind == Some(LineKind::HunkHeader) {
                        let full = builder.id(left, WrapSpan::Full);
                        builder.index.ids.push(full);
                        full
                    } else {
                        let left = builder.id(left, WrapSpan::Side(0));
                        builder.index.ids.push(left);
                        builder.id(row.right_text.as_deref().unwrap_or(""), WrapSpan::Side(1))
                    }
                }
            };
            builder.index.ids.push(id);
        }
        builder.index
    }
}

impl Source<'_> {
    pub(in crate::ui::text_view) fn heights(self, plan: WrapPlan) -> impl Fn(usize) -> f32 {
        let counts = if plan.is_wrap() {
            self.index
                .shapes
                .iter()
                .map(|(span, runs)| {
                    let columns = match span {
                        WrapSpan::Full => plan.full_cols,
                        WrapSpan::Side(0) => plan.left_cols,
                        WrapSpan::Side(_) => plan.right_cols,
                    };
                    packed(runs, columns)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        move |row| {
            if !plan.is_wrap() {
                return plan.pitch;
            }
            let count = |i| counts.get(crate::idx(*self.index.ids.get(i)?)).copied();
            let visual = if matches!(self.lines, WrapLines::Split(_)) {
                count(row * 2)
                    .zip(count(row * 2 + 1))
                    .map(|(a, b)| a.max(b))
            } else {
                count(row)
            };
            visual.map_or_else(
                || plan.row_height(self.lines, row),
                |rows| plan.height(rows),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LineWrap, SCANS, visual_rows};
    use super::*;

    fn plan(full: u32) -> WrapPlan {
        WrapPlan {
            mode: LineWrap::Wrap,
            full_cols: full,
            left_cols: full / 3,
            right_cols: full - full / 3,
            ..WrapPlan::scroll()
        }
    }

    #[test]
    fn mixed_runs_match_scalar_wrapping_for_all_short_sequences() {
        let mut runs = Vec::new();
        for mut bits in 0..3usize.pow(7) {
            let text: String = (0..7)
                .map(|_| {
                    let ch = ['x', '界', '\t'][bits % 3];
                    bits /= 3;
                    ch
                })
                .collect();
            encode(&text, &mut runs);
            for cols in 0..=28 {
                assert_eq!(
                    packed(&runs, cols),
                    visual_rows(&text, cols),
                    "{text:?} at {cols}"
                );
            }
        }
    }

    #[test]
    fn unequal_panes_wrap_hunks_at_full_width_and_keep_trailing_deletions() {
        let parsed = crate::diff::parse_unified(
            "@@ -1,4 +1,3 @@ long hunk title\n same\n-\tbefore字字\n+longer line of text\n same\n-removed\n",
        );
        assert_eq!(parsed.rows[0].left_kind, Some(LineKind::HunkHeader));
        let unified = crate::diff::unified_model(&parsed.lines);
        for (lines, len) in [
            (WrapLines::Split(&parsed.rows), parsed.rows.len()),
            (WrapLines::Unified(&unified.rows), unified.rows.len()),
        ] {
            let index = lines.prepare(&AtomicBool::new(false));
            for width in 8..=48 {
                let plan = plan(width);
                let expected: Vec<_> = (0..len).map(|row| plan.row_height(lines, row)).collect();
                SCANS.set(0);
                let actual: Vec<_> = (0..len).map(lines.indexed(&index).heights(plan)).collect();
                assert_eq!(actual, expected, "width {width}");
                assert_eq!(SCANS.get(), 0, "diff reflow scanned text");
            }
        }
    }

    #[test]
    fn oversized_lines_fall_back_individually_and_cancellation_discards_work() {
        let source = [
            "ab\tcd".to_owned(),
            "x".repeat(MAX_LINE_BYTES + 1),
            "xy\tzw".to_owned(),
        ];
        let lines = WrapLines::File(&source);
        let index = lines.prepare(&AtomicBool::new(false));
        assert_eq!(index.shapes.len(), 1, "equal cell sequences share a shape");
        let expected: Vec<_> = (0..source.len())
            .map(|row| plan(4).row_height(lines, row))
            .collect();
        SCANS.set(0);
        let actual: Vec<_> = (0..source.len())
            .map(lines.indexed(&index).heights(plan(4)))
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(SCANS.get(), 1, "only the oversized line is rescanned");
        let cancelled = lines.prepare(&AtomicBool::new(true));
        assert!(
            cancelled.ids.is_empty(),
            "cancelled jobs cannot install a partial index"
        );
    }
}
