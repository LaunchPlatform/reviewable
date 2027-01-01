//! Document layout that can insert a block between source lines.
//!
//! The code painter draws one row per source line. An inline annotation is not a
//! window on top of that list. It is a block in the same flow, under the end
//! line of the range, and the following lines continue after it.
//!
//! Only annotated rows need slots. Walk them in source order alongside the
//! code so reflow does not allocate empty vectors for every source line.

#[cfg(test)]
use crate::diff::DiffLine;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
#[cfg(test)]
use crate::diff::unified_model;

/// Widget id for the note that is still being written.
pub(super) const DRAFT_KEY: u64 = u64::MAX;

/// One source row the viewer can attach to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CodeRow {
    /// Unified After line, file line, or the left pane of a split diff.
    pub(super) single_or_left_line: Option<u32>,
    /// Right pane of a split diff. Empty in a one-column view.
    pub(super) right_line: Option<u32>,
    /// Before line number of a unified context row. Deletion anchors use
    /// [`MappedRows::omitted`] instead.
    pub(super) unified_before_anchor: Option<u32>,
}

/// Rows actually drawn, plus Before lines omitted in Unified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MappedRows {
    pub(super) rows: Vec<CodeRow>,
    /// Before line number and the surviving row that carries that deletion.
    pub(super) omitted: Vec<(u32, usize)>,
    /// 1 for unified and file view. 2 for a split diff.
    pub(super) columns: u8,
}

/// An inline annotation to place. The block sits under `end_line`, or before all rows for file focus (0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineAttachment {
    pub(super) end_line: u32,
    pub(super) source_side: crate::diff::SourceSide,
    pub(super) order: u32,
    pub(super) key: u64,
    pub(super) collapsed: bool,
    pub(super) editing: bool,
    pub(super) measured_height_bits: Option<u32>,
    pub(super) body_lines: usize,
}

/// Width of the minimap marker. The discussion itself spans the editor.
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
        rows_before: usize,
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
    order: u32,
    key: u64,
    span: BlockSpan,
    height: f32,
}

#[derive(Default)]
pub(super) struct LineSlots {
    below: Vec<BlockSpec>,
    /// Reserved for a gutter bookmark on this line.
    pub(super) gutter: Vec<u64>,
    /// Reserved for a fold anchored on this line.
    pub(super) fold: Option<u64>,
}

/// Position of an inline annotation in code-row coordinates, independent of wrapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AnnotationAnchor {
    pub(super) strip_index: usize,
    pub(super) key: u64,
    pub(super) rows_before: usize,
    pub(super) span: BlockSpan,
}

pub(super) struct ViewerLayout {
    pub(super) annotation_anchors: Vec<AnnotationAnchor>,
    pub(super) strips: Vec<PlacedStrip>,
    pub(super) height: f32,
    /// Per-row attachments. Annotation blocks are copied into `strips`. Tests and a
    /// later bookmark or fold read the slot itself.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by tests and by a later bookmark or fold")
    )]
    pub(super) slots: std::collections::BTreeMap<usize, LineSlots>,
}

impl ViewerLayout {
    /// Number of annotation slots above a viewport edge, including a partial card.
    pub(super) fn annotation_extent(&self, y: f32) -> f32 {
        let i = self.annotation_anchors.partition_point(|a| {
            let card = &self.strips[a.strip_index];
            card.y + card.height <= y
        });
        let partial = self.annotation_anchors.get(i).map_or(0., |a| {
            let card = &self.strips[a.strip_index];
            ((y - card.y) / card.height.max(1.)).clamp(0., 1.)
        });
        crate::count_f32(i) + partial
    }

    pub(super) fn strip_for_key(&self, key: u64) -> Option<&PlacedStrip> {
        if key != DRAFT_KEY {
            let anchor = self.annotation_anchors.iter().find(|a| a.key == key)?;
            return self.strips.get(anchor.strip_index);
        }
        self.strips
            .iter()
            .find(|placed| matches!(placed.strip, Strip::Block { key: DRAFT_KEY, .. }))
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
            single_or_left_line: row.new_no,
            right_line: None,
            unified_before_anchor: row.old_no,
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
            single_or_left_line: row.left_no,
            right_line: row.right_no,
            unified_before_anchor: None,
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
            single_or_left_line: u32::try_from(index).ok().map(|line| line.saturating_add(1)),
            right_line: None,
            unified_before_anchor: None,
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
pub(super) fn comment_text_rows(body: &str) -> usize {
    if body.is_empty() {
        0
    } else {
        body.split('\n').count()
    }
}

/// Reserve space before the first paint. Once visible, use the measured card
/// height, including wrapped text, Markdown, replies and controls.
pub(super) fn annotation_block_height(block: &LineAttachment) -> f32 {
    if let Some(bits) = block.measured_height_bits {
        return f32::from_bits(bits);
    }
    if block.key == DRAFT_KEY {
        return 178.;
    }
    if block.collapsed {
        return 56.;
    }
    let footer = if block.editing { 180. } else { 28. };
    70. + footer + 18. * crate::count_f32(block.body_lines)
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
    let mut slots = std::collections::BTreeMap::<usize, LineSlots>::new();
    let mut leading = Vec::new();
    for comment in attachments {
        let blocks = if comment.end_line == 0 {
            &mut leading
        } else if let Some(row) = find_row(mapped, comment) {
            &mut slots.entry(row).or_default().below
        } else {
            continue;
        };
        blocks.push(BlockSpec {
            order: comment.order,
            key: comment.key,
            span: span_for(mapped, comment),
            height: block_height(comment),
        });
    }
    let mut strips = Vec::with_capacity(mapped.rows.len() + attachments.len());
    let mut annotation_anchors = Vec::with_capacity(attachments.len());
    let mut y = 0.0;
    let mut annotated = slots.iter_mut().peekable();
    for rows_before in 0..=mapped.rows.len() {
        let blocks = if rows_before == 0 {
            &mut leading
        } else {
            let row = rows_before - 1;
            let height = row_height(row);
            let slot = annotated
                .next_if(|(index, _)| **index == row)
                .map(|(_, slot)| slot);
            strips.push(PlacedStrip {
                strip: Strip::Code {
                    row,
                    folded: slot.as_ref().is_some_and(|slot| slot.fold.is_some()),
                    bookmarks: slot.as_ref().map_or(0, |slot| slot.gutter.len()),
                },
                y,
                height,
            });
            y += height;
            let Some(slot) = slot else { continue };
            &mut slot.below
        };
        blocks.sort_by_key(|block| block.order);
        for block in blocks {
            if block.key != DRAFT_KEY {
                annotation_anchors.push(AnnotationAnchor {
                    strip_index: strips.len(),
                    key: block.key,
                    rows_before,
                    span: block.span,
                });
            }
            push_block(&mut strips, &mut y, rows_before, block.key, block.height);
        }
    }
    ViewerLayout {
        annotation_anchors,
        strips,
        height: y,
        slots,
    }
}

fn push_block(
    strips: &mut Vec<PlacedStrip>,
    y: &mut f32,
    rows_before: usize,
    key: u64,
    height: f32,
) {
    strips.push(PlacedStrip {
        strip: Strip::Block { rows_before, key },
        y: *y,
        height,
    });
    *y += height;
}

fn find_row(mapped: &MappedRows, note: &LineAttachment) -> Option<usize> {
    let line = note.end_line;
    if mapped.columns >= 2 {
        return mapped.rows.iter().rposition(|row| {
            pane_line(row, crate::ui::CodePane::split_index(note.source_side)) == Some(line)
        });
    }
    if note.source_side.is_before() {
        if let Some((_, row)) = mapped.omitted.iter().find(|(old, _)| *old == line) {
            return Some(*row);
        }
        return mapped
            .rows
            .iter()
            .rposition(|row| row.unified_before_anchor == Some(line));
    }
    if let Some(row) = mapped
        .rows
        .iter()
        .rposition(|row| row.single_or_left_line == Some(line))
    {
        return Some(row);
    }
    mapped
        .omitted
        .iter()
        .find(|(old, _)| *old == line)
        .map(|(_, row)| *row)
}

fn pane_line(row: &CodeRow, side: u8) -> Option<u32> {
    if side == 1 {
        row.right_line
    } else {
        row.single_or_left_line
    }
}

fn span_for(mapped: &MappedRows, note: &LineAttachment) -> BlockSpan {
    if note.end_line == 0 || mapped.columns < 2 {
        BlockSpan::Full
    } else {
        BlockSpan::Pane(crate::ui::CodePane::split_index(note.source_side))
    }
}

#[cfg(test)]
mod tests {
    use super::BlockSpan;
    use super::LineAttachment;
    use super::PlacedStrip;
    use super::Strip;
    use super::ViewerLayout;
    use super::annotation_block_height;
    use super::layout_document;
    use super::map_file;
    use super::map_unified;
    use crate::diff::LineKind;
    use crate::diff::parse_unified;

    fn note(
        key: u64,
        end_line: u32,
        order: u32,
        source_side: crate::diff::SourceSide,
    ) -> LineAttachment {
        LineAttachment {
            end_line,
            source_side,
            order,
            key,
            collapsed: false,
            editing: false,
            measured_height_bits: None,
            body_lines: 1,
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
    fn file_discussion_precedes_code_and_line_one_in_both_views() {
        use crate::diff::SourceSide::{After, Before};
        for columns in [1, 2] {
            let mut mapped = map_file(2);
            mapped.columns = columns;
            mapped.rows[0].right_line = Some(1);
            mapped.rows[0].unified_before_anchor = Some(1);
            let notes = [
                note(1, 1, 1, After),
                note(2, 0, 2, After),
                note(3, 1, 3, Before),
            ];
            let layout = layout_document(&mapped, &notes, 18., |_| 900.);
            assert_eq!(block_keys(&layout), [2, 1, 3]);
            assert!(matches!(
                layout.strips[0].strip,
                Strip::Block { key: 2, .. }
            ));
            assert!(matches!(layout.strips[1].strip, Strip::Code { row: 0, .. }));
            assert_eq!(layout.strips[1].y, 900.);
            assert_eq!(layout.annotation_anchors[0].strip_index, 0);
        }
    }

    #[test]
    fn resize_allocates_attachment_slots_only_for_annotated_rows() {
        let mapped = map_file(10_000);
        let notes = [note(7, 9010, 0, crate::diff::SourceSide::After)];
        let layout = super::layout_rows(
            &mapped,
            &notes,
            |row| if row < 9000 { 36. } else { 18. },
            |_| 64.,
        );
        assert_eq!(layout.strip_for_key(7).expect("note").y, 324_180.);
        assert_eq!(layout.slots.len(), 1, "empty rows must not allocate slots");
    }

    #[test]
    fn a_range_note_is_a_block_after_that_range() {
        let mapped = map_file(110);
        let notes = [note(7, 101, 0, crate::diff::SourceSide::After)];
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
                    rows_before: 101,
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
        assert!(!layout.slots.contains_key(&97));
        assert_eq!(
            layout.slots[&100]
                .below
                .iter()
                .map(|block| block.key)
                .collect::<Vec<_>>(),
            vec![7]
        );
        assert_eq!(layout.slots[&100].gutter, Vec::<u64>::new());
        assert!(layout.slots[&100].fold.is_none());
    }

    #[test]
    fn two_notes_on_different_ranges_stay_in_order() {
        let mapped = map_file(60);
        // Stored with the later range first.
        let notes = [
            note(1, 40, 0, crate::diff::SourceSide::After),
            note(2, 12, 1, crate::diff::SourceSide::After),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 30.0);
        assert_eq!(block_keys(&layout), vec![2, 1]);
        let earlier = layout.strip_for_key(2).expect("line 12");
        let later = layout.strip_for_key(1).expect("line 40");
        assert!(earlier.y < later.y);
        assert!(matches!(
            earlier.strip,
            Strip::Block {
                rows_before: 12,
                ..
            }
        ));
        assert!(matches!(
            later.strip,
            Strip::Block {
                rows_before: 40,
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
            .position(|row| row.single_or_left_line == Some(40))
            .expect("before");
        let new_41 = mapped
            .rows
            .iter()
            .position(|row| row.single_or_left_line == Some(41))
            .expect("mid");
        let new_42 = mapped
            .rows
            .iter()
            .position(|row| row.single_or_left_line == Some(42))
            .expect("after");
        let diff_42 = parsed
            .lines
            .iter()
            .position(|line| line.new_no == Some(42))
            .expect("after in the diff");
        assert_ne!(diff_42, new_42);
        assert!(
            mapped
                .rows
                .iter()
                .all(|row| row.single_or_left_line != Some(21))
        );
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
            note(3, 42, 2, crate::diff::SourceSide::After),
            note(2, 21, 1, crate::diff::SourceSide::Before),
            note(1, 40, 0, crate::diff::SourceSide::After),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 40.0);
        assert_eq!(block_keys(&layout), vec![1, 2, 3]);
        assert_eq!(
            layout.annotation_anchors[1],
            super::AnnotationAnchor {
                strip_index: new_41 + 2,
                key: 2,
                rows_before: new_41 + 1,
                span: BlockSpan::Full
            }
        );
        let gone = layout.strip_for_key(2).expect("deleted line");
        let after = layout.strip_for_key(3).expect("line 42");
        assert!(matches!(
            gone.strip,
            Strip::Block {
                rows_before: row,
                ..
            } if row == 1 + new_41
        ));
        assert!(matches!(
            after.strip,
            Strip::Block {
                rows_before: row,
                ..
            } if row == 1 + new_42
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
                rows_before: row,
                ..
            } if row == 1 + new_40
        ));
    }

    #[test]
    fn draft_and_unmapped_notes_have_no_annotation_marker() {
        let notes = [
            note(super::DRAFT_KEY, 1, 0, crate::diff::SourceSide::After),
            note(1, 2, 1, crate::diff::SourceSide::After),
        ];
        let layout = layout_document(&map_file(1), &notes, 18., |_| 40.);
        assert_eq!(block_keys(&layout), [super::DRAFT_KEY]);
        assert_eq!(layout.annotation_anchors, Vec::new());
    }

    #[test]
    fn split_minimap_markers_stay_on_the_selected_side() {
        let mapped = super::MappedRows {
            rows: vec![
                super::CodeRow {
                    single_or_left_line: Some(4),
                    right_line: Some(10),
                    unified_before_anchor: None,
                },
                super::CodeRow {
                    single_or_left_line: None,
                    right_line: Some(11),
                    unified_before_anchor: None,
                },
            ],
            omitted: Vec::new(),
            columns: 2,
        };
        let notes = [
            note(1, 4, 1, crate::diff::SourceSide::Before),
            note(2, 11, 2, crate::diff::SourceSide::After),
            note(3, 4, 3, crate::diff::SourceSide::After),
        ];
        let layout = layout_document(&mapped, &notes, 18.0, |_| 24.0);
        assert_eq!(block_keys(&layout), vec![1, 2]);
        assert!(matches!(
            layout.strip_for_key(1).expect("left").strip,
            Strip::Block { rows_before: 1, .. }
        ));
        assert!(matches!(
            layout.strip_for_key(2).expect("right").strip,
            Strip::Block { rows_before: 2, .. }
        ));
        assert_eq!(layout.annotation_anchors[0].span, BlockSpan::Pane(0));
        assert_eq!(layout.annotation_anchors[1].span, BlockSpan::Pane(1));
        assert!(layout.strip_for_key(3).is_none());
    }

    #[test]
    fn two_notes_on_one_line_do_not_leave_a_hole_between_them() {
        let mapped = map_file(20);
        let first = note(1, 10, 0, crate::diff::SourceSide::After);
        let mut second = note(2, 10, 1, crate::diff::SourceSide::After);
        second.body_lines = 0;
        let layout = layout_document(&mapped, &[first, second], 18.0, annotation_block_height);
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
            annotation_anchors: Vec::new(),
            strips: vec![
                code(0, 0.0, 80.0),
                code(1, 80.0, 80.0),
                code(2, 160.0, 18.0),
            ],
            height: 178.0,
            slots: std::collections::BTreeMap::new(),
        };
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 178.0));
        let count = crate::ui::text_view::visible_line_count(Some(viewport), Some((&layout, 0.0)))
            .expect("rows");
        assert_eq!(count, 3);
    }
}
