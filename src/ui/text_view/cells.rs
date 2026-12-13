//! The text cells the code view paints, and the pane rects overlays anchor to.
//!
//! Find searches these cells, so a hit's row and side are the row and pane the
//! text view draws.

use super::super::Center;
use super::super::DiffMode;
use super::SPLIT_GAP;
use crate::diff::DiffLine;
use crate::diff::LineKind;

/// Code viewport from the previous frame. Split view stores each pane.
#[derive(Clone, Copy)]
pub(in crate::ui) struct PaneFrame {
    whole: egui::Rect,
    left: Option<egui::Rect>,
    right: Option<egui::Rect>,
}

impl PaneFrame {
    pub(super) fn unified(viewport: egui::Rect) -> Self {
        Self {
            whole: viewport,
            left: None,
            right: None,
        }
    }

    pub(super) fn split(viewport: egui::Rect, left_width: f32) -> Self {
        let left_edge = (viewport.left() + left_width.max(0.0)).min(viewport.right());
        let right_edge = (left_edge + SPLIT_GAP).min(viewport.right());
        Self {
            whole: viewport,
            left: Some(egui::Rect::from_min_max(
                viewport.left_top(),
                egui::pos2(left_edge, viewport.bottom()),
            )),
            right: Some(egui::Rect::from_min_max(
                egui::pos2(right_edge, viewport.top()),
                viewport.right_bottom(),
            )),
        }
    }

    /// The pane on `side`. Unified view uses the whole frame.
    pub(in crate::ui) fn pane(self, side: u8) -> egui::Rect {
        if side == 1 {
            self.right.unwrap_or(self.whole)
        } else if let (Some(left), Some(_)) = (self.left, self.right) {
            left
        } else {
            self.whole
        }
    }
}

/// Cells the text view paints, in that order, as `(row, side, text)`.
/// Split yields both panes. A split hunk row is only its left cell.
/// Unified rows omit deletions, which are gutter marks.
pub(in crate::ui) fn painted_cells(
    center: &Center,
    mode: DiffMode,
) -> impl Iterator<Item = (usize, u8, &str)> {
    let file = match center {
        Center::File { lines, .. } => Some(lines.as_ref()),
        _ => None,
    };
    let diff = match center {
        Center::Diff { parsed, .. } => Some(parsed),
        _ => None,
    };
    let split = diff.filter(|_| mode == DiffMode::Split);
    let unified = diff.filter(|_| mode != DiffMode::Split);
    let file_cells = file.into_iter().flat_map(|lines| {
        lines
            .iter()
            .enumerate()
            .map(|(row, line)| (row, 0, line.as_str()))
    });
    let split_cells = split.into_iter().flat_map(|parsed| {
        parsed.rows.iter().enumerate().flat_map(|(row, split)| {
            let hunk = matches!(split.left_kind, Some(LineKind::Hunk));
            let left = split.left_text.as_deref().map(|text| (row, 0, text));
            let right = split
                .right_text
                .as_deref()
                .filter(|_| !hunk)
                .map(|text| (row, 1, text));
            left.into_iter().chain(right)
        })
    });
    let unified_cells = unified.into_iter().flat_map(|parsed| {
        painted_unified_lines(&parsed.lines)
            .enumerate()
            .map(|(row, text)| (row, 0, text))
    });
    file_cells.chain(split_cells).chain(unified_cells)
}

/// Text of one painted cell. Borrows the center. Does not copy the file.
pub(in crate::ui) fn line_at(center: &Center, mode: DiffMode, row: usize, side: u8) -> &str {
    match center {
        Center::None => "",
        Center::File { lines, .. } => lines.get(row).map_or("", String::as_str),
        Center::Diff { parsed, .. } => {
            if mode == DiffMode::Split {
                let Some(split) = parsed.rows.get(row) else {
                    return "";
                };
                if side == 1 {
                    split.right_text.as_deref().unwrap_or("")
                } else {
                    split.left_text.as_deref().unwrap_or("")
                }
            } else {
                painted_unified_lines(&parsed.lines).nth(row).unwrap_or("")
            }
        }
    }
}

/// Review lines the unified column paints, in that order. Deleted lines are gutter marks.
fn painted_unified_lines(lines: &[DiffLine]) -> impl Iterator<Item = &str> {
    lines
        .iter()
        .filter(|line| line.kind != LineKind::Removed)
        .map(|line| line.text.as_str())
}

#[cfg(test)]
mod tests {
    use super::PaneFrame;
    use super::line_at;
    use super::painted_cells;
    use crate::ui::Center;
    use crate::ui::DiffMode;

    #[test]
    fn split_find_anchor_stays_on_its_pane() {
        let viewport = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(410.0, 500.0));
        let frame = PaneFrame::split(viewport, 180.0);
        let left = frame.pane(0);
        let right = frame.pane(1);
        assert!(left.right() <= right.left());
        assert!(right.left() > viewport.left() + 100.0);
        assert!(left.right() < viewport.right() - 100.0);
        assert!(left.width() > 40.0);
        assert!(right.width() > 40.0);
        assert_eq!(PaneFrame::unified(viewport).pane(1), viewport);
    }

    #[test]
    fn split_cells_skip_the_right_side_of_a_hunk_row() {
        let diff = "\
@@ -1,2 +1,2 @@
 same
-old
+new
@@ -20,2 +20,2 @@ fn later
 tail
";
        let center = Center::Diff {
            path: "src/a.rs".to_owned(),
            parsed: crate::diff::parse_unified(diff),
            fallback: false,
        };
        let cells: Vec<_> = painted_cells(&center, DiffMode::Split).collect();
        let hunk: Vec<_> = cells
            .iter()
            .filter(|(_, _, text)| *text == "fn later")
            .collect();
        assert_eq!(hunk.len(), 1);
        assert_eq!(hunk[0].1, 0);
        assert!(cells.contains(&(1, 0, "old")));
        assert!(cells.contains(&(1, 1, "new")));
        for (row, side, text) in &cells {
            assert_eq!(line_at(&center, DiffMode::Split, *row, *side), *text);
        }
    }

    #[test]
    fn unified_cells_are_the_painted_rows_after_deletions() {
        let diff = "\
@@ -1,4 +1,3 @@
 keep
-removed alpha
 pre alpha mid
 tail alpha end
";
        let center = Center::Diff {
            path: "src/a.rs".to_owned(),
            parsed: crate::diff::parse_unified(diff),
            fallback: false,
        };
        let cells: Vec<_> = painted_cells(&center, DiffMode::Unified).collect();
        assert!(cells.iter().all(|(_, _, text)| *text != "removed alpha"));
        for (row, side, text) in &cells {
            assert_eq!(line_at(&center, DiffMode::Unified, *row, *side), *text);
        }
    }
}
