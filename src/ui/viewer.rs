//! Document layout that can insert a block between source lines.
//!
//! The code painter draws one row per source line. A review note is not a
//! window on top of that list. It is a block in the same flow, under the end
//! line of the range, and the following lines continue after it.
//!
//! Each code row has slots for that block, for a later gutter bookmark, and
//! for a later fold. This module does not collapse rows and it does not draw
//! bookmarks. It records the empty slots so those can attach to a line without
//! a second layout.

#[cfg(test)]
use crate::diff::DiffLine;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
#[cfg(test)]
use crate::diff::unified_model;

/// Widget id for the note that is still being written.
pub(super) const DRAFT_KEY: u64 = u64::MAX;

/// Height of one text row inside the composer field.
const COMPOSER_LINE_H: f32 = 18.0;

/// Padding above the first line and below the last, inside the field chrome.
pub(super) const COMPOSER_PAD_Y: f32 = 8.0;

/// The field is at least this many lines, and grows with the draft.
pub(super) const COMPOSER_MIN_LINES: usize = 2;

/// Height of the composer's text field for a draft of `body_lines` rows.
///
/// An empty draft still reserves two lines.
pub(super) fn composer_field_height(body_lines: usize) -> f32 {
    let lines = body_lines.max(COMPOSER_MIN_LINES);
    let lines = u16::try_from(lines).unwrap_or(u16::MAX);
    f32::from(lines) * COMPOSER_LINE_H + COMPOSER_PAD_Y * 2.0
}

/// Height of the mode tabs that hang under the text field.
pub(super) const COMPOSER_TABS_H: f32 = 28.0;

/// One source row the viewer can attach to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CodeRow {
    /// Unified review line, file line, or the left pane of a split diff.
    pub(super) side0: Option<u32>,
    /// Right pane of a split diff. Empty in a one-column view.
    pub(super) side1: Option<u32>,
    /// Base line number of a unified context row. Deletion anchors use
    /// [`MappedRows::omitted`] instead.
    pub(super) base_line: Option<u32>,
}

/// Rows actually drawn, plus base lines the unified column dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MappedRows {
    pub(super) rows: Vec<CodeRow>,
    /// Old line number, and the surviving row that carries that deletion.
    pub(super) omitted: Vec<(u32, usize)>,
    /// 1 for unified and file view. 2 for a split diff.
    pub(super) columns: u8,
}

/// A review note to place. The block sits under `end_line`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineAttachment {
    pub(super) side: u8,
    pub(super) end_line: u32,
    pub(super) file_level: bool,
    pub(super) lines: crate::shell::LineOrigin,
    pub(super) order: u32,
    pub(super) key: u64,
    pub(super) editing: bool,
    pub(super) body_lines: usize,
    pub(super) question: bool,
}

/// How wide a block is. A split selection stays in its pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockSpan {
    Full,
    Pane(u8),
}

/// One step in the document, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Strip {
    Code {
        row: usize,
        /// A later fold would skip painting this row. None are attached yet.
        folded: bool,
        /// Gutter bookmarks attached to this row. Empty until one is added.
        bookmarks: usize,
    },
    Block {
        /// `None` is the top of the file (a whole-file note).
        after_row: Option<usize>,
        span: BlockSpan,
        key: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlacedStrip {
    pub(super) strip: Strip,
    pub(super) y: f32,
    pub(super) height: f32,
}

struct BlockSpec {
    key: u64,
    span: BlockSpan,
    height: f32,
}

pub(super) struct LineSlots {
    below: Vec<BlockSpec>,
    /// Reserved for a gutter bookmark on this line.
    pub(super) gutter: Vec<u64>,
    /// Reserved for a fold anchored on this line.
    pub(super) fold: Option<u64>,
}

pub(super) struct ViewerLayout {
    pub(super) strips: Vec<PlacedStrip>,
    pub(super) height: f32,
    /// Per-row attachments. Review blocks are copied into `strips`. Tests and a
    /// later bookmark or fold read the slot itself.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by tests and by a later bookmark or fold")
    )]
    pub(super) slots: Vec<LineSlots>,
}

impl ViewerLayout {
    pub(super) fn strip_for_key(&self, key: u64) -> Option<&PlacedStrip> {
        self.strips
            .iter()
            .find(|placed| matches!(placed.strip, Strip::Block { key: found, .. } if found == key))
    }
}

/// Unified column. Deleted lines are not rows. Their old numbers stay in
/// [`MappedRows::omitted`], on the row the deletion mark already uses.
pub(super) fn map_unified_model(model: &UnifiedModel) -> MappedRows {
    let mut omitted = Vec::new();
    for mark in &model.marks {
        for line in &mark.lines {
            if let Some(old) = line.old_no {
                omitted.push((old, mark.row));
            }
        }
    }
    let rows = model
        .rows
        .iter()
        .map(|row| CodeRow {
            side0: row.new_no,
            side1: None,
            base_line: row.old_no,
        })
        .collect();
    MappedRows {
        rows,
        omitted,
        columns: 1,
    }
}

#[cfg(test)]
pub(super) fn map_unified(lines: &[DiffLine]) -> MappedRows {
    map_unified_model(&unified_model(lines))
}

pub(super) fn map_split(rows: &[SplitRow]) -> MappedRows {
    let rows = rows
        .iter()
        .map(|row| CodeRow {
            side0: row.left_no,
            side1: row.right_no,
            base_line: None,
        })
        .collect();
    MappedRows {
        rows,
        omitted: Vec::new(),
        columns: 2,
    }
}

pub(super) fn map_file(line_count: usize) -> MappedRows {
    let rows = (0..line_count)
        .map(|index| CodeRow {
            side0: u32::try_from(index).ok().map(|line| line.saturating_add(1)),
            side1: None,
            base_line: None,
        })
        .collect();
    MappedRows {
        rows,
        omitted: Vec::new(),
        columns: 1,
    }
}

/// How many visual rows `body` occupies. An empty body is zero. A trailing
/// newline is another row, so the editor grows when the cursor moves down.
pub(super) fn note_text_rows(body: &str) -> usize {
    if body.is_empty() {
        0
    } else {
        body.split('\n').count()
    }
}

/// Strip height for one note: the header, the address, the body, and the
/// buttons, plus the frame padding. A short note does not reserve the height
/// of a tall one.
pub(super) fn review_block_height(note: &LineAttachment) -> f32 {
    // One text row, the gap egui inserts after each widget, the frame's
    // inner margin, and the painter's inset around the frame.
    const ROW: f32 = 18.0;
    const GAP: f32 = 4.0;
    const FRAME: f32 = 8.0;
    const INSET: f32 = 2.0;
    if note.editing {
        // The field and the tabs under it. No checkbox, label, or button row.
        return FRAME * 2.0
            + INSET * 2.0
            + composer_field_height(note.body_lines)
            + COMPOSER_TABS_H
            + 2.0;
    }
    let mut items = 1u32;
    if note.question {
        items += 1;
    }
    items += u32::try_from(note.body_lines).unwrap_or(0);
    items += 1;
    let rows = f32::from(u16::try_from(items).unwrap_or(u16::MAX));
    // egui inserts the gap between widgets, not after the last one inside the frame.
    let gaps = f32::from(u16::try_from(items.saturating_sub(1)).unwrap_or(u16::MAX)) * GAP;
    FRAME * 2.0 + INSET * 2.0 + rows * ROW + gaps
}

#[cfg(test)]
pub(super) fn layout_document(
    mapped: &MappedRows,
    attachments: &[LineAttachment],
    row_height: f32,
    block_height: impl Fn(&LineAttachment) -> f32,
) -> ViewerLayout {
    layout_rows(mapped, attachments, |_| row_height, block_height)
}

/// Same document as [`layout_document`], with a height for each source row.
pub(super) fn layout_rows(
    mapped: &MappedRows,
    attachments: &[LineAttachment],
    mut row_height: impl FnMut(usize) -> f32,
    block_height: impl Fn(&LineAttachment) -> f32,
) -> ViewerLayout {
    let mut top = Vec::new();
    let mut slots = Vec::new();
    slots.resize_with(mapped.rows.len(), || LineSlots {
        below: Vec::new(),
        gutter: Vec::new(),
        fold: None,
    });
    for note in attachments {
        match anchor_of(mapped, note) {
            Anchor::Drop => {}
            Anchor::Top => top.push(note),
            Anchor::Row(row) => slots[row].below.push(BlockSpec {
                key: note.key,
                span: span_for(mapped, note),
                height: block_height(note),
            }),
        }
    }
    top.sort_by_key(|note| note.order);
    for slot in &mut slots {
        slot.below.sort_by_key(|block| {
            attachments
                .iter()
                .find(|note| note.key == block.key)
                .map_or(0, |note| note.order)
        });
    }

    let mut strips = Vec::new();
    let mut y = 0.0;
    for note in &top {
        push_block(
            &mut strips,
            &mut y,
            None,
            span_for(mapped, note),
            note.key,
            block_height(note),
        );
    }
    for (row, slot) in slots.iter().enumerate() {
        let height = row_height(row);
        strips.push(PlacedStrip {
            strip: Strip::Code {
                row,
                folded: slot.fold.is_some(),
                bookmarks: slot.gutter.len(),
            },
            y,
            height,
        });
        y += height;
        for block in &slot.below {
            push_block(
                &mut strips,
                &mut y,
                Some(row),
                block.span,
                block.key,
                block.height,
            );
        }
    }
    ViewerLayout {
        strips,
        height: y,
        slots,
    }
}

fn push_block(
    strips: &mut Vec<PlacedStrip>,
    y: &mut f32,
    after_row: Option<usize>,
    span: BlockSpan,
    key: u64,
    height: f32,
) {
    strips.push(PlacedStrip {
        strip: Strip::Block {
            after_row,
            span,
            key,
        },
        y: *y,
        height,
    });
    *y += height;
}

enum Anchor {
    Top,
    Row(usize),
    Drop,
}

fn anchor_of(mapped: &MappedRows, note: &LineAttachment) -> Anchor {
    if note.file_level {
        return Anchor::Top;
    }
    if let Some(row) = find_row(mapped, note) {
        return Anchor::Row(row);
    }
    if mapped.columns >= 2 {
        return Anchor::Drop;
    }
    match mapped.rows.len().checked_sub(1) {
        Some(row) => Anchor::Row(row),
        None => Anchor::Top,
    }
}

fn find_row(mapped: &MappedRows, note: &LineAttachment) -> Option<usize> {
    let line = note.end_line;
    if mapped.columns >= 2 {
        return mapped
            .rows
            .iter()
            .rposition(|row| pane_line(row, note.side) == Some(line));
    }
    if note.lines.is_base() {
        if let Some((_, row)) = mapped.omitted.iter().find(|(old, _)| *old == line) {
            return Some(*row);
        }
        return mapped
            .rows
            .iter()
            .rposition(|row| row.base_line == Some(line));
    }
    if let Some(row) = mapped.rows.iter().rposition(|row| row.side0 == Some(line)) {
        return Some(row);
    }
    mapped
        .omitted
        .iter()
        .find(|(old, _)| *old == line)
        .map(|(_, row)| *row)
}

fn pane_line(row: &CodeRow, side: u8) -> Option<u32> {
    if side == 1 { row.side1 } else { row.side0 }
}

fn span_for(mapped: &MappedRows, note: &LineAttachment) -> BlockSpan {
    if mapped.columns < 2 || note.file_level {
        BlockSpan::Full
    } else {
        BlockSpan::Pane(note.side)
    }
}

#[cfg(test)]
mod tests {
    use super::BlockSpan;
    use super::LineAttachment;
    use super::PlacedStrip;
    use super::Strip;
    use super::ViewerLayout;
    use super::layout_document;
    use super::map_file;
    use super::map_unified;
    use super::review_block_height;
    use crate::diff::LineKind;
    use crate::diff::parse_unified;

    fn note(
        key: u64,
        side: u8,
        end_line: u32,
        order: u32,
        lines: crate::shell::LineOrigin,
    ) -> LineAttachment {
        LineAttachment {
            side,
            end_line,
            file_level: false,
            lines,
            order,
            key,
            editing: false,
            body_lines: 1,
            question: false,
        }
    }

    fn block_keys(layout: &super::ViewerLayout) -> Vec<u64> {
        layout
            .strips
            .iter()
            .filter_map(|placed| match placed.strip {
                Strip::Block { key, .. } => Some(key),
                Strip::Code { .. } => None,
            })
            .collect()
    }

    #[test]
    fn a_range_note_is_a_block_after_that_range() {
        let mapped = map_file(110);
        let notes = [note(7, 0, 101, 0, crate::shell::LineOrigin::Review)];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 64.0);
        let at = layout
            .strips
            .iter()
            .position(|placed| matches!(placed.strip, Strip::Code { row: 100, .. }))
            .expect("line 101");
        assert!(
            matches!(
                layout.strips[at + 1].strip,
                Strip::Block {
                    after_row: Some(100),
                    span: BlockSpan::Full,
                    key: 7,
                }
            ),
            "the note is the next strip after line 101"
        );
        assert!(matches!(
            layout.strips[at + 2].strip,
            Strip::Code { row: 101, .. }
        ));
        // A floating window would leave the two code rows one row apart.
        assert_eq!(layout.strips[at + 2].y - layout.strips[at].y, 18.0 + 64.0);
        assert!(layout.strips[at + 1].y + layout.strips[at + 1].height <= layout.height);
        assert!(layout.slots[97].below.is_empty());
        assert_eq!(
            layout.slots[100]
                .below
                .iter()
                .map(|block| block.key)
                .collect::<Vec<_>>(),
            vec![7]
        );
        assert_eq!(layout.slots[100].gutter, Vec::<u64>::new());
        assert!(layout.slots[100].fold.is_none());
    }

    #[test]
    fn two_notes_on_different_ranges_stay_in_order() {
        let mapped = map_file(60);
        // Stored with the later range first.
        let notes = [
            note(1, 0, 40, 0, crate::shell::LineOrigin::Review),
            note(2, 0, 12, 1, crate::shell::LineOrigin::Review),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 30.0);
        assert_eq!(block_keys(&layout), vec![2, 1]);
        let earlier = layout.strip_for_key(2).expect("line 12");
        let later = layout.strip_for_key(1).expect("line 40");
        assert!(earlier.y < later.y);
        assert!(matches!(
            earlier.strip,
            Strip::Block {
                after_row: Some(11),
                ..
            }
        ));
        assert!(matches!(
            later.strip,
            Strip::Block {
                after_row: Some(39),
                ..
            }
        ));
    }

    #[test]
    fn a_note_survives_when_unified_omits_pure_deletion_rows() {
        let diff = "\
@@ -20,4 +40,3 @@ fn keep
 before
-gone
 mid
 after
";
        let parsed = parse_unified(diff);
        assert!(parsed.lines.iter().any(|line| {
            line.kind == LineKind::Removed && line.old_no == Some(21) && line.text == "gone"
        }));
        let mapped = map_unified(&parsed.lines);
        let new_40 = mapped
            .rows
            .iter()
            .position(|row| row.side0 == Some(40))
            .expect("before");
        let new_41 = mapped
            .rows
            .iter()
            .position(|row| row.side0 == Some(41))
            .expect("mid");
        let new_42 = mapped
            .rows
            .iter()
            .position(|row| row.side0 == Some(42))
            .expect("after");
        let diff_42 = parsed
            .lines
            .iter()
            .position(|line| line.new_no == Some(42))
            .expect("after in the diff");
        assert_ne!(diff_42, new_42);
        assert!(mapped.rows.iter().all(|row| row.side0 != Some(21)));
        assert_eq!(
            mapped
                .omitted
                .iter()
                .find(|(line, _)| *line == 21)
                .map(|(_, row)| *row),
            Some(new_41)
        );
        assert!(new_41 + 1 < mapped.rows.len());

        let notes = [
            note(3, 0, 42, 2, crate::shell::LineOrigin::Review),
            note(2, 0, 21, 1, crate::shell::LineOrigin::Base),
            note(1, 0, 40, 0, crate::shell::LineOrigin::Review),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 40.0);
        assert_eq!(block_keys(&layout), vec![1, 2, 3]);
        let gone = layout.strip_for_key(2).expect("deleted line");
        let after = layout.strip_for_key(3).expect("line 42");
        assert!(matches!(
            gone.strip,
            Strip::Block {
                after_row: Some(row),
                ..
            } if row == new_41
        ));
        assert!(matches!(
            after.strip,
            Strip::Block {
                after_row: Some(row),
                ..
            } if row == new_42
        ));
        let gone_at = layout
            .strips
            .iter()
            .position(|placed| matches!(placed.strip, Strip::Block { key: 2, .. }))
            .expect("gone block");
        assert!(
            matches!(layout.strips[gone_at + 1].strip, Strip::Code { .. }),
            "the deleted line's note is not dropped onto the end of the file"
        );
        assert!(matches!(
            layout.strip_for_key(1).expect("line 40").strip,
            Strip::Block {
                after_row: Some(row),
                ..
            } if row == new_40
        ));
    }

    #[test]
    fn a_split_note_stays_on_the_selected_pane() {
        let mapped = super::MappedRows {
            rows: vec![
                super::CodeRow {
                    side0: Some(4),
                    side1: Some(10),
                    base_line: None,
                },
                super::CodeRow {
                    side0: None,
                    side1: Some(11),
                    base_line: None,
                },
            ],
            omitted: Vec::new(),
            columns: 2,
        };
        let mut file = note(9, 0, 0, 0, crate::shell::LineOrigin::Review);
        file.file_level = true;
        let notes = [
            file,
            note(1, 0, 4, 1, crate::shell::LineOrigin::Base),
            note(2, 1, 11, 2, crate::shell::LineOrigin::Review),
            note(3, 1, 4, 3, crate::shell::LineOrigin::Review),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 24.0);
        assert_eq!(block_keys(&layout), vec![9, 1, 2]);
        assert!(matches!(
            layout.strips[0].strip,
            Strip::Block {
                after_row: None,
                span: BlockSpan::Full,
                key: 9,
            }
        ));
        assert!(matches!(
            layout.strip_for_key(1).expect("left").strip,
            Strip::Block {
                after_row: Some(0),
                span: BlockSpan::Pane(0),
                ..
            }
        ));
        assert!(matches!(
            layout.strip_for_key(2).expect("right").strip,
            Strip::Block {
                after_row: Some(1),
                span: BlockSpan::Pane(1),
                ..
            }
        ));
        assert!(layout.strip_for_key(3).is_none());
    }

    #[test]
    fn two_notes_on_one_line_do_not_leave_a_hole_between_them() {
        let mapped = map_file(20);
        let first = note(1, 0, 10, 0, crate::shell::LineOrigin::Review);
        let mut second = note(2, 0, 10, 1, crate::shell::LineOrigin::Review);
        second.body_lines = 0;
        let layout = layout_document(&mapped, &[first, second], 18.0, review_block_height);
        let earlier = layout.strip_for_key(1).expect("first note");
        let later = layout.strip_for_key(2).expect("second note");
        assert!(
            (later.y - (earlier.y + earlier.height)).abs() < 0.5,
            "gap between notes is {}",
            later.y - (earlier.y + earlier.height)
        );
        assert!(earlier.height < 120.0, "{}", earlier.height);
        assert!(later.height < earlier.height, "{}", later.height);
        let next_code = layout
            .strips
            .iter()
            .find(|placed| matches!(placed.strip, Strip::Code { row: 10, .. }))
            .expect("line 11");
        assert!((next_code.y - (later.y + later.height)).abs() < 0.5);
        assert!(
            earlier.height + later.height < 220.0,
            "two short notes reserved {}",
            earlier.height + later.height
        );
    }

    #[test]
    fn a_page_counts_tall_source_rows() {
        let code = |row, y, height| PlacedStrip {
            strip: Strip::Code {
                row,
                folded: false,
                bookmarks: 0,
            },
            y,
            height,
        };
        let layout = ViewerLayout {
            strips: vec![
                code(0, 0.0, 80.0),
                code(1, 80.0, 80.0),
                code(2, 160.0, 18.0),
            ],
            height: 178.0,
            slots: Vec::new(),
        };
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 178.0));
        let count = crate::ui::text_view::visible_line_count(Some(viewport), Some((&layout, 0.0)))
            .expect("rows");
        assert_eq!(count, 3);
    }
}
