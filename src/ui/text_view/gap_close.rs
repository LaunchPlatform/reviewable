//! Unpaired deletions on the left pane of a split diff.
//!
//! Those rows have no review line beside them. Unified view drops them and
//! keeps a gutter mark instead. Closing the split used to keep the rows at
//! full height until the pane was gone, then delete them in one frame, so
//! everything under the gap jumped up. Their height now follows the same
//! reveal as the left pane. At `0` the review lines sit where unified draws
//! them, and the switch does not move the column again.

use crate::diff::LineKind;
use crate::diff::SplitRow;
use crate::ui::viewer::Strip;
use crate::ui::viewer::ViewerLayout;

/// A left-pane deletion with nothing in the review pane beside it.
pub(super) fn is_deletion_gap(row: &SplitRow) -> bool {
    row.left_kind == Some(LineKind::Removed) && row.right_kind.is_none()
}

/// Height of one deletion gap at `reveal`. `1` is the row's resting height. `0` is gone.
///
/// A wrapped deletion can be taller than one line. The close scales that height.
pub(super) fn gap_row_height(full: f32, reveal: f32) -> f32 {
    full.max(0.0) * unit_reveal(reveal)
}

/// `0` when this frame can share the resting split layout.
///
/// Any other value is one reveal sample, so two frames of the close do not
/// reuse each other's row positions.
pub(super) fn collapse_key(rows: &[SplitRow], reveal: f32) -> u32 {
    let reveal = unit_reveal(reveal);
    if reveal >= 1.0 - f32::EPSILON || !rows.iter().any(is_deletion_gap) {
        0
    } else {
        reveal.to_bits().wrapping_add(1)
    }
}

/// Code-row height while `rows` is the split table being painted.
///
/// `full` is the row's resting height, including any wrapped lines.
pub(super) fn row_height_at(rows: &[SplitRow], reveal: f32, row: usize, full: f32) -> f32 {
    if rows.get(row).is_some_and(is_deletion_gap) {
        gap_row_height(full, reveal)
    } else {
        full.max(0.0)
    }
}

/// Scroll offset that keeps the same document point at the top of the viewport.
///
/// `layout` is the document about to be painted, so its gap rows already have
/// [`gap_row_height`] of `to_reveal`. `offset_y` was measured at `from_reveal`.
pub(super) fn remap_gap_scroll(
    offset_y: f32,
    from_reveal: f32,
    to_reveal: f32,
    layout: &ViewerLayout,
    rows: &[SplitRow],
) -> f32 {
    if !offset_y.is_finite() || offset_y <= 0.0 {
        return 0.0;
    }
    let from_reveal = unit_reveal(from_reveal);
    let to_reveal = unit_reveal(to_reveal);
    if (from_reveal - to_reveal).abs() <= f32::EPSILON {
        return offset_y;
    }
    let mut from_y = 0.0;
    let mut to_y = 0.0;
    for placed in &layout.strips {
        let to_height = placed.height.max(0.0);
        let from_height = height_in_reveal(placed.strip, rows, from_reveal, to_reveal, to_height);
        let next_from = from_y + from_height;
        if from_height > f32::EPSILON && offset_y < next_from {
            let fraction = ((offset_y - from_y) / from_height).clamp(0.0, 1.0);
            return to_y + fraction * to_height;
        }
        from_y = next_from;
        to_y += to_height;
    }
    let past = offset_y - from_y;
    (to_y + past).max(0.0)
}

/// Where `offset_y` sits once split rows become the unified document.
///
/// `from_layout` is the split document the offset was measured in. A review
/// line maps to that same line. A deletion gap maps to the top of the next
/// review line, which is where the gap disappears. A note maps by its key,
/// because a note on a pure deletion hangs under that deletion in the split
/// and under the following line once the deletion is gone.
pub(super) fn remap_onto_unified(
    offset_y: f32,
    from_layout: &ViewerLayout,
    unified: &ViewerLayout,
    rows: &[SplitRow],
) -> f32 {
    if !offset_y.is_finite() || offset_y <= 0.0 {
        return 0.0;
    }
    for placed in &from_layout.strips {
        let height = placed.height.max(0.0);
        let next = placed.y + height;
        if height > f32::EPSILON && offset_y < next {
            let fraction = ((offset_y - placed.y) / height).clamp(0.0, 1.0);
            return unified_point(placed.strip, fraction, rows, unified);
        }
    }
    let past = offset_y - from_layout.height;
    (unified.height + past).max(0.0)
}

/// `Some` when the remap would move the viewport by more than a sliver.
pub(super) fn changed_scroll_y(
    offset_y: f32,
    from_reveal: f32,
    to_reveal: f32,
    layout: &ViewerLayout,
    rows: &[SplitRow],
) -> Option<f32> {
    let next = remap_gap_scroll(offset_y, from_reveal, to_reveal, layout, rows);
    ((next - offset_y).abs() > 0.25).then_some(next)
}

fn height_in_reveal(
    strip: Strip,
    rows: &[SplitRow],
    from_reveal: f32,
    to_reveal: f32,
    painted: f32,
) -> f32 {
    let Strip::Code { row, .. } = strip else {
        return painted;
    };
    if !rows.get(row).is_some_and(is_deletion_gap) {
        return painted;
    }
    // `painted` is the gap at `to_reveal`. Recover the resting height so a
    // wrapped deletion scales by the same fraction as a one-line deletion.
    if to_reveal <= f32::EPSILON {
        return 0.0;
    }
    gap_row_height(painted / to_reveal, from_reveal)
}

fn unified_point(strip: Strip, fraction: f32, rows: &[SplitRow], unified: &ViewerLayout) -> f32 {
    match strip {
        Strip::Code { row, .. } => {
            let review = rows
                .iter()
                .take(row)
                .filter(|row| !is_deletion_gap(row))
                .count();
            let fraction = if rows.get(row).is_some_and(is_deletion_gap) {
                0.0
            } else {
                fraction
            };
            code_point(unified, review, fraction).unwrap_or(unified.height)
        }
        Strip::Block { key, .. } => block_point(unified, key, fraction).unwrap_or(unified.height),
    }
}

fn code_point(layout: &ViewerLayout, row: usize, fraction: f32) -> Option<f32> {
    layout.strips.iter().find_map(|placed| match placed.strip {
        Strip::Code { row: found, .. } if found == row => {
            Some(placed.y + fraction * placed.height.max(0.0))
        }
        _ => None,
    })
}

fn block_point(layout: &ViewerLayout, key: u64, fraction: f32) -> Option<f32> {
    let placed = layout.strip_for_key(key)?;
    Some(placed.y + fraction * placed.height.max(0.0))
}

fn unit_reveal(reveal: f32) -> f32 {
    if reveal.is_finite() {
        reveal.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::changed_scroll_y;
    use super::is_deletion_gap;
    use super::remap_gap_scroll;
    use super::remap_onto_unified;
    use super::row_height_at;
    use crate::diff::parse_unified;
    use crate::diff::unified_model;
    use crate::ui::text_view::ROW_H;
    use crate::ui::viewer::Strip;
    use crate::ui::viewer::layout_document;
    use crate::ui::viewer::layout_rows;
    use crate::ui::viewer::map_split;
    use crate::ui::viewer::map_unified_model;

    fn sample() -> &'static str {
        "\
@@ -1,7 +1,5 @@
 keep_a
-old_1
-old_2
-old_3
+new_1
 keep_b
 keep_c
 keep_d
"
    }

    fn code_y(layout: &crate::ui::viewer::ViewerLayout, row: usize) -> f32 {
        layout
            .strips
            .iter()
            .find_map(|placed| match placed.strip {
                Strip::Code { row: found, .. } if found == row => Some(placed.y),
                _ => None,
            })
            .expect("code row")
    }

    #[test]
    fn only_an_unpaired_left_deletion_is_a_gap() {
        let parsed = parse_unified(sample());
        let gaps: Vec<bool> = parsed.rows.iter().map(is_deletion_gap).collect();
        assert_eq!(gaps, vec![false, false, true, true, false, false, false]);
        assert!((row_height_at(&parsed.rows, 1.0, 2, ROW_H) - ROW_H).abs() < 0.01);
        assert!(row_height_at(&parsed.rows, 0.0, 2, ROW_H).abs() < 0.01);
        assert!((row_height_at(&parsed.rows, 0.0, 1, ROW_H) - ROW_H).abs() < 0.01);
        assert!((row_height_at(&parsed.rows, 0.5, 2, ROW_H * 3.0) - ROW_H * 1.5).abs() < 0.01);
    }

    #[test]
    fn a_closed_gap_lands_on_the_unified_row() {
        let parsed = parse_unified(sample());
        let unified = unified_model(&parsed.lines);
        let split = layout_rows(
            &map_split(&parsed.rows),
            &[],
            |row| row_height_at(&parsed.rows, 0.0, row, ROW_H),
            |_| 0.0,
        );
        let review = layout_document(&map_unified_model(&unified), &[], ROW_H, |_| 0.0);
        let mut review_row = 0;
        for (index, row) in parsed.rows.iter().enumerate() {
            if is_deletion_gap(row) {
                let height = split
                    .strips
                    .iter()
                    .find_map(|placed| match placed.strip {
                        Strip::Code { row: found, .. } if found == index => Some(placed.height),
                        _ => None,
                    })
                    .expect("gap row");
                assert!(height.abs() < 0.01, "gap row {index} still takes space");
                continue;
            }
            let split_y = code_y(&split, index);
            let review_y = code_y(&review, review_row);
            assert!(
                (split_y - review_y).abs() < 0.01,
                "split row {index} at {split_y} is unified row {review_row} at {review_y}"
            );
            review_row += 1;
        }
        assert_eq!(review_row, unified.rows.len());
    }

    #[test]
    fn scrolling_past_a_gap_stays_on_that_line_as_it_closes() {
        let parsed = parse_unified(sample());
        let rows = &parsed.rows;
        let mapped = map_split(rows);
        let open = layout_rows(
            &mapped,
            &[],
            |row| row_height_at(rows, 1.0, row, ROW_H),
            |_| 0.0,
        );
        let mid = layout_rows(
            &mapped,
            &[],
            |row| row_height_at(rows, 0.4, row, ROW_H),
            |_| 0.0,
        );
        let keep_b = parsed
            .rows
            .iter()
            .position(|row| row.right_text.as_deref() == Some("keep_b"))
            .expect("keep_b");
        let open_y = code_y(&open, keep_b);
        let moved = remap_gap_scroll(open_y, 1.0, 0.4, &mid, rows);
        let mid_y = code_y(&mid, keep_b);
        assert!(
            (moved - mid_y).abs() < 0.01,
            "the line under the gap should stay at the top, offset {moved} vs row {mid_y}"
        );
        assert!(
            mid_y < open_y - ROW_H,
            "the gap above that line should already be shorter, {open_y} -> {mid_y}"
        );
        let unchanged = changed_scroll_y(0.0, 1.0, 0.4, &mid, rows);
        assert!(unchanged.is_none(), "the top of the file does not scroll");
    }

    #[test]
    fn a_note_on_a_deletion_does_not_shift_the_following_line() {
        let parsed = parse_unified(
            "\
@@ -1,4 +1,2 @@
 keep_a
-old_1
-old_2
 keep_b
",
        );
        let rows = &parsed.rows;
        let note = crate::ui::viewer::LineAttachment {
            side: 0,
            end_line: 3,
            file_level: false,
            lines: crate::shell::LineOrigin::Base,
            order: 0,
            key: 7,
            editing: false,
            body_lines: 6,
            question: false,
        };
        let attachments = [note];
        let open = layout_rows(
            &map_split(rows),
            &attachments,
            |row| row_height_at(rows, 1.0, row, ROW_H),
            crate::ui::viewer::review_block_height,
        );
        let unified = unified_model(&parsed.lines);
        let review = layout_document(
            &map_unified_model(&unified),
            &attachments,
            ROW_H,
            crate::ui::viewer::review_block_height,
        );
        let keep_b = rows
            .iter()
            .position(|row| row.right_text.as_deref() == Some("keep_b"))
            .expect("keep_b");
        let closed = layout_rows(
            &map_split(rows),
            &attachments,
            |row| row_height_at(rows, 0.0, row, ROW_H),
            crate::ui::viewer::review_block_height,
        );
        let open_y = code_y(&open, keep_b);
        let closed_y = code_y(&closed, keep_b);
        let review_row = rows
            .iter()
            .take(keep_b)
            .filter(|row| !is_deletion_gap(row))
            .count();
        let review_y = code_y(&review, review_row);
        assert!(
            closed_y > review_y + ROW_H,
            "a closed split still hangs the note above the next line, {closed_y} vs {review_y}"
        );
        let landed = remap_onto_unified(open_y, &open, &review, rows);
        assert!(
            (landed - review_y).abs() < 0.01,
            "the following line should land on its unified row, {landed} vs {review_y}"
        );
    }
}
