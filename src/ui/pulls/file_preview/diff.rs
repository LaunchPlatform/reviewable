//! Align whole Markdown blocks on the full-context patch's line coordinates.
//! Neither revision is sliced before parsing (references, lists and fences
//! may depend on text outside the edited lines).
use super::{Images, Markdown, Preview};
use crate::{
    diff::{DiffLine, HunkMark, LineKind},
    ui::{DiffMode, appearance::Shade, pulls::markdown::menu::Selection, text_view::line_colors},
};
use egui::{Align, Frame, RichText, Ui};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Row {
    before: Range<usize>,
    after: Range<usize>,
    hunks: Range<usize>,
    source: Vec<(LineKind, String)>,
    targets: Vec<Range<usize>>,
}

fn spans(doc: &Markdown, lines: &[usize]) -> Option<Vec<Range<usize>>> {
    let ends: Vec<_> = doc.source.match_indices('\n').map(|(i, _)| i).collect();
    let line = |byte| lines.get(ends.partition_point(|&end| end < byte)).copied();
    doc.offsets
        .iter()
        .map(|bytes| Some(line(bytes.start)?..line(bytes.end.saturating_sub(1))? + 1))
        .collect()
}

fn edit_spans(marks: &[HunkMark], old: &[usize], new: &[usize]) -> Option<Vec<Range<usize>>> {
    let mut edits = Vec::new();
    for mark in marks {
        let mut span = Range {
            start: usize::MAX,
            end: 0,
        };
        for (numbers, side) in [(mark.removed, old), (mark.added, new)] {
            if let Some((start, end)) = numbers {
                span.start = span
                    .start
                    .min(*side.get(usize::try_from(start).ok()?.checked_sub(1)?)?);
                span.end = span
                    .end
                    .max(side.get(usize::try_from(end).ok()?.checked_sub(1)?)? + 1);
            }
        }
        if span.is_empty() {
            span = 0..1;
        }
        edits.push(span);
    }
    Some(edits)
}

pub(super) fn align(
    before: &Markdown,
    after: &Markdown,
    lines: &[DiffLine],
    marks: &[HunkMark],
    cancel: &AtomicBool,
) -> Option<Vec<Row>> {
    // The source column also lays out lines that produce no Markdown
    // (e.g. unused link definitions). Bound those independently.
    if lines.len() > 16384 {
        return None;
    }
    let mut old = Vec::new();
    let mut new = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.old_no.is_some() {
            old.push(i);
        }
        if line.new_no.is_some() {
            new.push(i);
        }
    }
    let left = spans(before, &old)?;
    let right = spans(after, &new)?;
    let edits = edit_spans(marks, &old, &new)?;
    // Close over overlapping blocks and edits. A paragraph split or join
    // can associate several blocks on one side with one on the other.
    let mut rows: Vec<Row> = Vec::new();
    let (mut l, mut r, mut h, mut i) = (0, 0, 0, 0);
    while i < lines.len() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut end = i + 1;
        let (left_start, right_start, first_hunk) = (l, r, h);
        loop {
            let prior = end;
            for (ranges, cursor) in [(&left, &mut l), (&right, &mut r), (&edits, &mut h)] {
                while let Some(span) = ranges.get(*cursor).filter(|s| s.start < end) {
                    end = end.max(span.end);
                    *cursor += 1;
                }
            }
            if prior == end {
                break;
            }
        }
        let mut row = Row {
            before: left_start..l,
            after: right_start..r,
            hunks: first_hunk..h,
            ..Row::default()
        };
        let mut edit = first_hunk;
        for (offset, line) in lines[i..end].iter().enumerate() {
            if edits.get(edit).is_some_and(|span| span.start == i + offset) {
                let start = row.source.len();
                row.targets.push(start..start);
                edit += 1;
            }
            if line.kind == LineKind::Hunk {
                continue;
            }
            if row.source.last().is_none_or(|(kind, _)| *kind != line.kind) {
                row.source.push((line.kind, String::new()));
            }
            if matches!(line.kind, LineKind::Added | LineKind::Removed) {
                row.targets.last_mut()?.end = row.source.len();
            }
            let text = &mut row.source.last_mut()?.1;
            if !text.is_empty() {
                text.push('\n');
            }
            let prefix = match line.kind {
                LineKind::Removed => "− ",
                LineKind::Added => "+ ",
                _ => "  ",
            };
            text.push_str(prefix);
            text.push_str(&line.text);
        }
        if row.before.is_empty()
            && row.after.is_empty()
            && row.hunks.is_empty()
            && let Some(previous) = rows.last_mut()
        {
            for (kind, text) in row.source {
                if let Some((last, body)) = previous.source.last_mut()
                    && *last == kind
                {
                    body.push('\n');
                    body.push_str(&text);
                } else {
                    previous.source.push((kind, text));
                }
            }
        } else {
            rows.push(row);
            if rows.len() > 4096 {
                return None;
            }
        }
        i = end;
    }
    Some(rows)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum Layout {
    #[default]
    Unified,
    Split,
    Linked,
}

impl Preview {
    pub(in crate::ui) fn layout(&self, mode: DiffMode) -> Layout {
        if self.linked {
            Layout::Linked
        } else if mode == DiffMode::Split {
            Layout::Split
        } else {
            Layout::Unified
        }
    }
}

// A change marker takes up part of the column. Keep each recurring
// width independent so alternating edits and context retain measurements.
#[derive(Default)]
pub(super) struct Measurements {
    before: super::super::markdown::Layout,
    before_context: super::super::markdown::Layout,
    after: super::super::markdown::Layout,
    context: super::super::markdown::Layout,
}

pub(super) struct View<'a> {
    pub measurements: &'a mut Measurements,
    pub before: &'a Markdown,
    pub after: &'a Markdown,
    pub images: &'a Images,
    pub selection: &'a Selection,
    pub layout: Layout,
    pub focus: Option<usize>,
}

impl View<'_> {
    pub(super) fn show(&mut self, ui: &mut Ui, rows: &[Row], jump: Option<usize>) {
        let width = ui.available_width();
        let paired = self.layout != Layout::Unified;
        let gap = 16.;
        let column = ((width - gap) * 0.5).max(1.);
        if paired {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for title in if self.layout == Layout::Split {
                    ["Before", "After"]
                } else {
                    ["Source", "Preview"]
                } {
                    ui.allocate_ui(egui::vec2(column, 18.), |ui| {
                        ui.set_width(column);
                        ui.strong(title);
                    });
                }
            });
        }
        for row in rows {
            if self.layout != Layout::Linked
                && row.before.is_empty()
                && row.after.is_empty()
                && row.hunks.is_empty()
            {
                continue;
            }
            let active = self.focus.filter(|i| row.hunks.contains(i));
            let mut target = None;
            let response = ui
                .scope(|ui| {
                    ui.set_width(width);
                    if row.hunks.len() > 1 && self.layout != Layout::Linked {
                        target = row.excerpts(ui, active);
                    }
                    if paired {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for side in 0..2 {
                                ui.vertical(|ui| {
                                    ui.set_width(column);
                                    ui.shrink_clip_rect(egui::Rect::from_x_y_ranges(
                                        ui.max_rect().expand(2.).x_range(),
                                        ui.clip_rect().y_range(),
                                    ));
                                    ui.spacing_mut().item_spacing.x = 8.;
                                    match (self.layout, side) {
                                        (Layout::Linked, 0) => {
                                            target = row.code(ui, active);
                                        }
                                        (Layout::Linked, _) => self.unified(ui, row),
                                        (Layout::Split, 0) => {
                                            self.block(ui, row, LineKind::Removed);
                                        }
                                        _ => self.block(ui, row, LineKind::Added),
                                    }
                                });
                            }
                        });
                    } else {
                        self.unified(ui, row);
                    }
                })
                .response;
            let rect = response.rect.expand(3.);
            if paired {
                ui.painter().vline(
                    rect.center().x,
                    rect.y_range(),
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
            }
            if row.hunks.is_empty() {
                continue;
            }
            if active.is_some() || (paired && response.container_contains_pointer()) {
                ui.painter().rect_stroke(
                    rect,
                    4.,
                    (
                        if active.is_some() { 2. } else { 1. },
                        ui.visuals().hyperlink_color,
                    ),
                    egui::StrokeKind::Inside,
                );
            }
            if jump.is_some_and(|i| row.hunks.contains(&i)) {
                let rect = target.unwrap_or(rect);
                ui.scroll_to_rect(
                    rect,
                    Some(if rect.height() > ui.clip_rect().height() {
                        Align::Min
                    } else {
                        Align::Center
                    }),
                );
            }
        }
    }

    fn unified(&mut self, ui: &mut Ui, row: &Row) {
        if row.changed() {
            self.block(ui, row, LineKind::Removed);
        }
        self.block(ui, row, LineKind::Added);
    }

    fn block(&mut self, ui: &mut Ui, row: &Row, side: LineKind) {
        let (doc, blocks, sign) = if side == LineKind::Removed {
            (self.before, row.before.clone(), "−")
        } else {
            (self.after, row.after.clone(), "+")
        };
        let changed = row.changed();
        if blocks.is_empty() && !row.source.iter().any(|(kind, _)| *kind == side) {
            return;
        }
        let (bg, fg) = line_colors(changed.then_some(side), Shade::current(ui));
        Frame::NONE
            .fill(bg)
            .corner_radius(4)
            .inner_margin(5)
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.));
                ui.horizontal_top(|ui| {
                    if changed {
                        ui.label(RichText::new(sign).monospace().strong().color(fg));
                    }
                    ui.vertical(|ui| {
                        if blocks.is_empty() {
                            for (kind, text) in &row.source {
                                if *kind == side {
                                    if text.trim() == sign {
                                        ui.weak("Blank line");
                                    } else {
                                        ui.add(
                                            egui::Label::new(RichText::new(text).monospace())
                                                .wrap(),
                                        );
                                    }
                                }
                            }
                        } else {
                            let cache = if !changed && side == LineKind::Added {
                                &mut self.measurements.context
                            } else if !changed {
                                &mut self.measurements.before_context
                            } else if side == LineKind::Added {
                                &mut self.measurements.after
                            } else {
                                &mut self.measurements.before
                            };
                            doc.show_blocks(ui, self.images, self.selection, cache, blocks);
                        }
                    });
                });
            });
    }
}

impl Row {
    fn changed(&self) -> bool {
        !self.hunks.is_empty()
            && self
                .source
                .iter()
                .any(|(kind, _)| matches!(kind, LineKind::Added | LineKind::Removed))
    }

    fn excerpts(&self, ui: &mut Ui, focus: Option<usize>) -> Option<egui::Rect> {
        let mut target = None;
        for (index, range) in self.hunks.clone().zip(&self.targets) {
            let rect = ui
                .horizontal(|ui| {
                    ui.weak(format!("Change {}", index + 1));
                    for (kind, text) in &self.source[range.clone()] {
                        let (bg, fg) = line_colors(Some(*kind), Shade::current(ui));
                        let first = text.lines().next().unwrap_or_default();
                        ui.add(
                            egui::Label::new(
                                RichText::new(first)
                                    .monospace()
                                    .color(fg)
                                    .background_color(bg),
                            )
                            .truncate(),
                        );
                    }
                })
                .response
                .rect;
            if Some(index) == focus {
                target = Some(rect);
                outline(ui, rect);
            }
        }
        target
    }

    fn code(&self, ui: &mut Ui, focus: Option<usize>) -> Option<egui::Rect> {
        let active = focus.and_then(|i| self.targets.get(i.checked_sub(self.hunks.start)?));
        let mut target = egui::Rect::NOTHING;
        ui.spacing_mut().item_spacing.y = 0.;
        for (index, (kind, text)) in self.source.iter().enumerate() {
            let (bg, fg) = line_colors(Some(*kind), Shade::current(ui));
            let rect = Frame::NONE
                .fill(bg)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.));
                    ui.add(egui::Label::new(RichText::new(text).monospace().color(fg)).wrap());
                })
                .response
                .rect;
            if active.is_some_and(|range| range.contains(&index)) {
                target = target.union(rect);
            }
        }
        if target.is_positive() && self.hunks.len() > 1 {
            outline(ui, target);
            Some(target)
        } else {
            None
        }
    }
}

fn outline(ui: &Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect.expand(1.),
        2.,
        (2., ui.visuals().hyperlink_color),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(before: &str, after: &str) -> Vec<Row> {
        let patch = crate::git::full_file_diff(Some(before), Some(after)).unwrap();
        let parsed = crate::diff::parse_unified(&patch);
        let doc = |text: &str| {
            let mut doc = Markdown::parse(text);
            text.clone_into(&mut doc.source);
            doc
        };
        align(
            &doc(before),
            &doc(after),
            &parsed.lines,
            &crate::diff::hunk_marks(&parsed.lines),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn shifted_duplicate_paragraphs_keep_the_correct_deletion_and_replacement() {
        let rows = compare(
            "# Intro\n\nSame\n\nGone\n\nSame\n\nLast\n",
            "# Intro\n\nSame\n\nSame\n\nNew\n",
        );
        let edits: Vec<_> = rows.iter().filter(|row| row.changed()).collect();
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].before, 2..3);
        assert!(edits[0].after.is_empty());
        assert_eq!(edits[1].before, 4..5);
        assert_eq!(edits[1].after, 3..4);
        assert_eq!(edits[1].hunks, 1..2);
    }

    #[test]
    fn changing_table_contents_does_not_duplicate_following_prose() {
        let rows = compare(
            "| col |\n| --- |\n| old |\n\nEnd",
            "| col |\n| --- |\n| new |\n\nEnd",
        );
        assert_eq!(rows[0].after, 0..1);
        assert!(rows[0].changed());
        assert!(!rows.last().unwrap().changed());
    }

    #[test]
    fn source_retains_blank_lines_between_blocks() {
        let rows = compare("A\n\nB", "A\n\nC");
        let source: Vec<_> = rows
            .iter()
            .flat_map(|row| &row.source)
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(source.join("\n"), "  A\n  \n− B\n+ C");
    }

    #[test]
    fn separate_edits_in_one_fence_have_distinct_focus_targets() {
        let rows = compare(
            "```\none\ncontext\ntwo\n```",
            "```\nfirst\ncontext\nsecond\n```",
        );
        let ctx = egui::Context::default();
        let paint = |index| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                rows[0].code(ui, Some(index));
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.stroke.width > 0. => Some(r.rect.top()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_ne!(paint(0), paint(1));
    }
}
