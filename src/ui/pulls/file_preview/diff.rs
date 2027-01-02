//! Align whole Markdown blocks on the full-context patch's line coordinates.
//! Neither revision is sliced before parsing (references, lists and fences
//! may depend on text outside the edited lines).
use super::super::markdown::edits;
use super::{Images, Markdown, Preview, Version};
use crate::{
    diff::{DiffLine, HunkMark, Intraline, LineKind, ParsedDiff},
    ui::{appearance::Shade, pulls::markdown::menu::Selection, text_view::line_colors},
};
use egui::{Align, Frame, RichText, Ui, class::HasClasses as _};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Row {
    revision: Option<Box<edits::Revision>>,
    table_rows: Vec<(Option<usize>, Option<usize>)>,
    before: Range<usize>,
    after: Range<usize>,
    hunks: Range<usize>,
    source: Vec<SourceRun>,
    old_line: Option<u32>,
    new_line: Option<u32>,
    targets: Vec<Range<usize>>,
}

struct SourceRun {
    first: Option<u32>,
    kind: LineKind,
    text: String,
    edits: Vec<Range<usize>>,
}

impl Row {
    fn push_line(&mut self, line: &DiffLine, intraline: &Intraline) {
        if line.kind == LineKind::HunkHeader {
            return;
        }
        if self.source.last().is_none_or(|run| run.kind != line.kind) {
            self.source.push(SourceRun {
                first: line.new_no.or(line.old_no),
                kind: line.kind,
                text: String::new(),
                edits: Vec::new(),
            });
        }
        let run = self.source.last_mut().expect("just inserted a run");
        if !run.text.is_empty() {
            run.text.push('\n');
        }
        run.text.push_str(match line.kind {
            LineKind::Removed => "− ",
            LineKind::Added => "+ ",
            _ => "  ",
        });
        if let Some(number) = line.old_no.or(line.new_no) {
            run.edits.extend(edits::byte_ranges(
                &line.text,
                intraline.ranges(line.kind, number),
                run.text.len(),
            ));
        }
        run.text.push_str(&line.text);
    }
}

fn spans(doc: &Markdown, lines: &[usize]) -> Option<Vec<Range<usize>>> {
    let ends: Vec<_> = doc.source.match_indices('\n').map(|(i, _)| i).collect();
    let line = |byte| lines.get(ends.partition_point(|&end| end < byte)).copied();
    doc.offsets
        .iter()
        .map(|bytes| {
            // Item end events can include the blank separator after a list.
            // Counting it would pull a deleted last item into its neighbour.
            let content = doc.source.as_bytes().get(bytes.clone())?.trim_ascii_end();
            let last = bytes.start + content.len().saturating_sub(1);
            Some(line(bytes.start)?..line(last)? + 1)
        })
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
    before: &mut Markdown,
    after: &mut Markdown,
    parsed: &ParsedDiff,
    marks: &[HunkMark],
    cancel: &AtomicBool,
) -> Option<Vec<Row>> {
    let lines = &parsed.lines;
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
        if left_start == l
            && right_start == r
            && first_hunk == h
            && let Some(previous) = rows.last_mut()
        {
            previous.push_line(&lines[i], &parsed.intraline);
            i = end;
            continue;
        }
        let mut row = Row {
            before: left_start..l,
            after: right_start..r,
            hunks: first_hunk..h,
            ..Row::default()
        };
        if !row.hunks.is_empty() && (row.before.len() > 1 || row.after.len() > 1) {
            row.revision = edits::Revision::group(
                &before.document.0[row.before.clone()],
                &after.document.0[row.after.clone()],
                cancel,
            )
            .map(Box::new);
        }
        // Never zip shifted groups. Keep block comparisons for pairs and
        // for equal-sized groups when paragraph alignment is unavailable.
        if !row.hunks.is_empty() && row.revision.is_none() && row.before.len() == row.after.len() {
            for (old_block, new_block) in std::sync::Arc::get_mut(&mut before.document)?.0
                [row.before.clone()]
            .iter_mut()
            .zip(&mut std::sync::Arc::get_mut(&mut after.document)?.0[row.after.clone()])
            {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if row.before.len() == 1 && row.after.len() == 1 {
                    // Translate one-based source lines to zero-based table rows.
                    // The delimiter line belongs to the header.
                    let relative = |side: &[usize], start, line: Option<(u32, u32)>| {
                        let first = side.partition_point(|&pos| pos < start);
                        let offset = crate::idx(line?.0).checked_sub(first + 1)?;
                        Some(offset.saturating_sub(1))
                    };
                    let targets = marks[row.hunks.clone()].iter().map(|mark| {
                        (
                            relative(&old, left[left_start].start, mark.removed),
                            relative(&new, right[right_start].start, mark.added),
                        )
                    });
                    row.revision =
                        edits::Revision::merge(old_block, new_block, targets.clone()).map(Box::new);
                    if matches!(row.revision.as_deref(), Some(edits::Revision::Table(..))) {
                        row.table_rows = targets.collect();
                    }
                    if row.revision.is_some() {
                        continue;
                    }
                }
                edits::compare(old_block, new_block);
            }
        }
        let mut edit = first_hunk;
        for (offset, line) in lines[i..end].iter().enumerate() {
            if edits.get(edit).is_some_and(|span| span.start == i + offset) {
                let start = row.source.len();
                row.targets.push(start..start);
                edit += 1;
            }
            row.push_line(line, &parsed.intraline);
            if matches!(line.kind, LineKind::Added | LineKind::Removed) {
                row.old_line = row.old_line.or(line.old_no);
                row.new_line = row.new_line.or(line.new_no);
                row.targets.last_mut()?.end = row.source.len();
            }
        }
        if let Some(previous) = rows.last_mut()
            && previous.before.len() == 1
            && previous.after.len() == 1
            && row.before.len() == 1
            && row.after.len() == 1
            && matches!(
                (
                    previous.old_line,
                    previous.new_line,
                    row.old_line,
                    row.new_line
                ),
                (Some(_), None, None, Some(_)) | (None, Some(_), Some(_), None)
            )
            && let Some([first, second]) = edits::Revision::moved_break(
                &before.document.0[previous.before.start..row.before.end],
                &after.document.0[previous.after.start..row.after.end],
            )
        {
            previous.revision = Some(first);
            row.revision = Some(second);
        }
        rows.push(row);
        if rows.len() > 4096 {
            return None;
        }
        i = end;
    }
    Some(rows)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum Layout {
    #[default]
    Unified,
    Linked,
}

impl Preview {
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn sample_source(&self, ui: &mut Ui, mode: crate::ui::DiffMode) {
        let Some(doc) = &self.ready else {
            return;
        };
        let Some((before, rows)) = &doc.comparison else {
            return;
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            if mode == crate::ui::DiffMode::Split {
                ui.columns(2, |cols| {
                    cols[0].monospace(&before.source);
                    cols[1].monospace(&doc.after.source);
                });
            } else {
                for row in rows {
                    row.code(ui, None);
                }
            }
        });
    }

    pub(in crate::ui) fn layout(&self) -> Layout {
        if self.linked {
            Layout::Linked
        } else {
            Layout::Unified
        }
    }
}

// A change marker takes up part of the column. Keep each recurring
// width independent so alternating edits and context retain measurements.
#[derive(Default)]
pub(super) struct Measurements {
    revisions: super::super::markdown::Layout,
    table_offset: Option<(usize, f32)>,
    source: super::super::markdown::Layout,
    before: super::super::markdown::Layout,
    rows: [super::super::markdown::Layout; 2],
    gutter: f32,
    after: super::super::markdown::Layout,
    context: super::super::markdown::Layout,
}

impl Measurements {
    pub(super) fn poll(&mut self) {
        self.before.poll();
        self.after.poll();
        self.context.poll();
    }
}

pub(super) struct View<'a> {
    pub measurements: &'a mut Measurements,
    pub before: &'a Markdown,
    pub after: &'a Markdown,
    pub images: &'a Images,
    pub selection: &'a Selection,
    pub layout: Layout,
    pub version: Version,
    pub gutter: f32,
    pub focus: Option<usize>,
}

impl View<'_> {
    pub(super) fn show(&mut self, ui: &mut Ui, rows: &[Row], jump: Option<usize>) {
        let width = ui.available_width();
        let paired = self.layout != Layout::Unified;
        let gap = 16.;
        let column = ((width - gap) * 0.5).max(1.);
        self.column_titles(ui, gap, column);
        if matches!(self.version, Version::Before) && self.before.source.is_empty()
            || matches!(self.version, Version::After) && self.after.source.is_empty()
        {
            ui.weak("No content in this version.");
        }
        // The two views wrap independently. Images can change height while loading.
        let fixed = self.before.sources.is_empty() && self.after.sources.is_empty();
        let slot = usize::from(paired);
        if fixed {
            if !paired && self.measurements.gutter.to_bits() != self.gutter.to_bits() {
                self.measurements.gutter = self.gutter;
                self.measurements.rows[slot] = super::super::markdown::Layout::default();
            }
            self.measurements.rows[slot].prepare(ui, rows.len());
        }
        for (index, row) in rows.iter().enumerate() {
            if !paired
                && match self.version {
                    Version::Diff => {
                        row.before.is_empty() && row.after.is_empty() && row.hunks.is_empty()
                    }
                    Version::Before => row.before.is_empty(),
                    Version::After => row.after.is_empty(),
                }
            {
                continue;
            }
            if fixed
                && !jump.is_some_and(|i| row.hunks.contains(&i))
                && self.measurements.rows[slot].skip(ui, index)
            {
                continue;
            }
            let active = self.focus.filter(|i| row.hunks.contains(i));
            let mut target = None;
            let response = ui
                .scope(|ui| {
                    ui.set_width(width);
                    if !paired && self.version == Version::Diff && row.changed() {
                        target = row.annotations(ui, active, self.gutter);
                    }
                    if paired {
                        let offset = self
                            .measurements
                            .table_offset
                            .filter(|(hunk, _)| Some(*hunk) == active)
                            .map_or(0., |(_, y)| y);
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
                                    if side == 0 {
                                        ui.add_space(offset.max(0.));
                                        target = self.source(ui, rows, index, active);
                                    } else {
                                        ui.add_space((-offset).max(0.));
                                        if let Some(rendered) = self.rendered(ui, row, active)
                                            && let (Some(hunk), Some(source)) = (active, target)
                                        {
                                            // Align the two edits when different wrapping or row
                                            // heights would put one outside the viewport.
                                            let delta = rendered.top() - source.top();
                                            if delta.abs() > ui.clip_rect().height() * 0.25 {
                                                self.measurements.table_offset =
                                                    Some((hunk, offset + delta));
                                                ui.ctx().request_discard("align linked table edit");
                                            }
                                            target =
                                                Some(if delta > 0. { rendered } else { source });
                                        }
                                    }
                                });
                            }
                        });
                    } else {
                        target = self.rendered(ui, row, active).or(target);
                    }
                })
                .response;
            if fixed {
                self.measurements.rows[slot].record(index, response.rect.size());
            }
            let rect = response.rect.expand(3.);
            if paired {
                ui.painter().vline(
                    rect.center().x,
                    rect.y_range(),
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
            }
            if !row.changed() {
                if self.layout == Layout::Linked && response.container_contains_pointer() {
                    ui.painter().rect_stroke(
                        rect,
                        4.,
                        (1., ui.visuals().weak_text_color()),
                        egui::StrokeKind::Inside,
                    );
                }
                continue;
            }
            if (active.is_some() && (paired || self.version == Version::Diff))
                || (paired && response.container_contains_pointer())
            {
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

    fn source(
        &mut self,
        ui: &mut Ui,
        rows: &[Row],
        index: usize,
        active: Option<usize>,
    ) -> Option<egui::Rect> {
        let row = &rows[index];
        if active.is_some() {
            return row.code(ui, active);
        }
        self.measurements
            .source
            .static_row(ui, rows.len(), index, |ui| {
                row.code(ui, None);
            });
        None
    }

    fn column_titles(&self, ui: &mut Ui, gap: f32, column: f32) {
        if self.layout != Layout::Unified {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for title in ["Source", "Preview"] {
                    ui.allocate_ui(egui::vec2(column, 18.), |ui| {
                        ui.set_width(column);
                        ui.strong(title);
                    });
                }
            });
        }
    }

    fn rendered(&mut self, ui: &mut Ui, row: &Row, active: Option<usize>) -> Option<egui::Rect> {
        if self.version != Version::Diff {
            let (doc, blocks, cache) = match self.version {
                Version::Before => (
                    self.before,
                    row.before.clone(),
                    &mut self.measurements.before,
                ),
                _ => (self.after, row.after.clone(), &mut self.measurements.after),
            };
            if blocks.is_empty() {
                return None;
            }
            let origin = ui.next_widget_position();
            let index = blocks.start;
            doc.show_blocks(ui, self.images, self.selection, cache, blocks);
            let &(old, new) = row.table_rows.get(active? - row.hunks.start)?;
            let target = if self.version == Version::Before {
                old
            } else {
                new
            };
            return cache.table_target(index, origin, target?);
        }
        if let Some(revision) = &row.revision {
            let mut target = None;
            let rect = Frame::NONE
                .inner_margin(5)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.));
                    target = revision.show(
                        ui,
                        self.selection,
                        &mut self.measurements.revisions,
                        self.after.document.0.len(),
                        row.after.start,
                        active.map(|i| i - row.hunks.start),
                    );
                })
                .response
                .rect;
            ui.painter().vline(
                rect.left() + 1.,
                rect.y_range(),
                (2., ui.visuals().hyperlink_color),
            );
            if self.gutter >= 100.
                && row.hunks.len() == 1
                && let (Some(old), Some(new)) = (row.old_line, row.new_line)
            {
                ui.painter().text(
                    rect.left_top() + egui::vec2(-12., 6.),
                    egui::Align2::RIGHT_TOP,
                    format!("{old} → {new}"),
                    egui::TextStyle::Monospace.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            }
            return target;
        }
        if row.changed() {
            self.block(ui, row, LineKind::Removed);
        }
        self.block(ui, row, LineKind::Added);
        None
    }

    fn block(&mut self, ui: &mut Ui, row: &Row, side: LineKind) {
        let (doc, blocks, sign) = if side == LineKind::Removed {
            (self.before, row.before.clone(), "−")
        } else {
            (self.after, row.after.clone(), "+")
        };
        let changed = row.changed();
        if blocks.is_empty() && !row.source.iter().any(|run| run.kind == side) {
            return;
        }
        let (bg, fg) = line_colors(changed.then_some(side), Shade::current(ui));
        let margin = changed && self.layout == Layout::Unified && self.gutter >= 32.;
        if margin {
            let line = if side == LineKind::Removed {
                row.old_line
            } else {
                row.new_line
            };
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let label = line
                .filter(|_| self.gutter >= font.size * 6. + 16.)
                .map_or_else(|| sign.to_owned(), |n| format!("{sign} {n}"));
            ui.painter().text(
                ui.next_widget_position() + egui::vec2(-12., 6.),
                egui::Align2::RIGHT_TOP,
                label,
                font,
                fg,
            );
        }
        Frame::NONE
            .fill(bg)
            .corner_radius(4)
            .inner_margin(5)
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.));
                ui.horizontal_top(|ui| {
                    if changed && !margin {
                        ui.label(RichText::new(sign).monospace().strong().color(fg));
                    }
                    ui.vertical(|ui| {
                        if blocks.is_empty() {
                            for SourceRun { kind, text, .. } in &row.source {
                                if *kind == side {
                                    if text.trim() == sign {
                                        ui.weak("Blank line");
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    text.strip_prefix(sign)
                                                        .unwrap_or(text)
                                                        .trim_start(),
                                                )
                                                .monospace(),
                                            )
                                            .wrap(),
                                        );
                                    }
                                }
                            }
                        } else {
                            let cache = if !changed {
                                &mut self.measurements.context
                            } else if side == LineKind::Added {
                                &mut self.measurements.after
                            } else {
                                &mut self.measurements.before
                            };
                            ui.scope_builder(
                                egui::UiBuilder::new().with_class(edits::DIFF_BLOCK),
                                |ui| {
                                    doc.show_blocks(ui, self.images, self.selection, cache, blocks);
                                },
                            );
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
                .any(|run| matches!(run.kind, LineKind::Added | LineKind::Removed))
    }

    // Leave the reading column intact. A narrow viewport keeps excerpts
    // inline, while a wide one has enough room for a separate margin note.
    fn annotations(&self, ui: &mut Ui, focus: Option<usize>, gutter: f32) -> Option<egui::Rect> {
        // Merged tables already show every edit and provide their own jump targets.
        if matches!(self.revision.as_deref(), Some(edits::Revision::Table(..))) {
            return None;
        }
        let multiple = self.hunks.len() > 1;
        let em = egui::TextStyle::Body.resolve(ui.style()).size;
        if gutter < (if multiple { 12. } else { 6. }) * em + 24. {
            return if multiple {
                self.excerpts(ui, focus)
            } else {
                None
            };
        }
        let top = ui.next_widget_position();
        let origin = egui::pos2(ui.max_rect().right() + 16., top.y + 4.);
        let size = egui::vec2((gutter - 28.).min(20. * em), f32::INFINITY);
        let mut notes = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(origin, size))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        notes.spacing_mut().item_spacing.y = 3.;
        let mut target = None;
        for (index, range) in self.hunks.clone().zip(&self.targets) {
            let rect = notes
                .vertical(|ui| {
                    let label = RichText::new(format!("Change {}", index + 1)).size(em * 0.85);
                    ui.label(if Some(index) == focus {
                        label.color(ui.visuals().hyperlink_color)
                    } else {
                        label.weak()
                    });
                    if multiple {
                        for run in &self.source[range.clone()] {
                            let (bg, fg) = line_colors(Some(run.kind), Shade::current(ui));
                            let first = run.text.lines().next().unwrap_or_default();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(first)
                                        .monospace()
                                        .size(em * 0.85)
                                        .color(fg)
                                        .background_color(bg),
                                )
                                .truncate(),
                            )
                            .on_hover_text(first);
                        }
                    }
                })
                .response
                .rect;
            if multiple && Some(index) == focus {
                outline(ui, rect);
                target = Some(rect);
            }
            notes.add_space(6.);
        }
        ui.set_min_height(notes.min_rect().bottom() - top.y);
        target
    }

    fn excerpts(&self, ui: &mut Ui, focus: Option<usize>) -> Option<egui::Rect> {
        let mut target = None;
        for (index, range) in self.hunks.clone().zip(&self.targets) {
            let rect = ui
                .horizontal(|ui| {
                    ui.weak(format!("Change {}", index + 1));
                    for SourceRun { kind, text, .. } in &self.source[range.clone()] {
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
        for (
            index,
            SourceRun {
                kind,
                text,
                edits,
                first,
            },
        ) in self.source.iter().enumerate()
        {
            let (bg, fg) = line_colors(Some(*kind), Shade::current(ui));
            let rect = Frame::NONE
                .fill(bg)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(1.));
                    let font = egui::TextStyle::Monospace.resolve(ui.style());
                    let gutter = font.size * 3.5;
                    let mut job = egui::text::LayoutJob::simple(
                        text.clone(),
                        font.clone(),
                        fg,
                        (ui.available_width() - gutter).max(1.),
                    );
                    edits::highlight(ui.style(), &mut job, 0, 0, *kind, edits);
                    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    ui.horizontal_top(|ui| {
                        ui.add_space(gutter);
                        let origin = ui
                            .add(egui::Label::new(std::sync::Arc::clone(&galley)))
                            .rect
                            .min;
                        // Only physical lines advance the gutter, never soft wraps.
                        if let Some(mut number) = *first {
                            let mut start = true;
                            for row in &galley.rows {
                                if start {
                                    ui.painter().text(
                                        origin + egui::vec2(-8., row.pos.y),
                                        egui::Align2::RIGHT_TOP,
                                        number.to_string(),
                                        font.clone(),
                                        ui.visuals().weak_text_color(),
                                    );
                                    number = number.saturating_add(1);
                                }
                                start = row.ends_with_newline;
                            }
                        }
                    });
                })
                .response
                .rect;
            if active.is_some_and(|range| range.contains(&index)) {
                target = target.union(rect);
            }
        }
        if target.is_positive() && self.hunks.len() > 1 {
            outline(ui, target);
        }
        target.is_positive().then_some(target)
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
            &mut doc(before),
            &mut doc(after),
            &parsed,
            &crate::diff::hunk_marks(&parsed.lines),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn destination_edits_keep_the_label_once_and_mark_only_changed_path_words() {
        use crate::shell::markdown::Link;
        for (old, new) in [
            ("../src/context/chat_store.rs", "../src/ai/chat_store.rs"),
            (
                "https://example.org/context/guide",
                "https://example.org/ai/guide",
            ),
        ] {
            let source = |path| {
                format!(
                    "1. Store settings like [**chat**`_store.rs`]({path}). See [docs](guide.md)."
                )
            };
            let rows = compare(&source(old), &source(new));
            let Some(edits::Revision::Prose(cells)) = rows[0].revision.as_deref() else {
                panic!("expected one tracked list item");
            };
            let [cell] = cells.as_slice() else {
                panic!("duplicated list item")
            };
            let text: String = cell.spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(text, "1. Store settings like chat_store.rs. See docs.");
            let labels: Vec<_> = cell
                .spans
                .iter()
                .filter_map(|s| {
                    let Some(Link::Changed(change)) = &s.link else {
                        return None;
                    };
                    assert_eq!(change.before.as_ref(), old);
                    assert_eq!(change.after.as_ref(), new);
                    assert_eq!(
                        change
                            .removed
                            .iter()
                            .map(|r| &old[r.clone()])
                            .collect::<Vec<_>>(),
                        ["context"]
                    );
                    assert_eq!(
                        change
                            .added
                            .iter()
                            .map(|r| &new[r.clone()])
                            .collect::<Vec<_>>(),
                        ["ai"]
                    );
                    assert_eq!(
                        change.web_target(),
                        new.starts_with("https://").then_some(new)
                    );
                    Some(s.text.as_str())
                })
                .collect();
            assert_eq!(labels, ["chat", "_store.rs"]);
            assert!(cell.spans.iter().all(|s| s.revision.is_none()));
        }
    }

    #[test]
    fn glossary_cell_keeps_shared_prose_across_new_code_spans() {
        let table = |value| format!("| Term | Definition |\n| --- | --- |\n| Provider | {value} |");
        let rows = compare(
            &table(
                "Integration that makes models available. A **direct API provider** uses a configured endpoint or Bedrock.",
            ),
            &table(
                "An integration that makes AI models available (`ModelProvider`). An **API provider** uses a configured endpoint or Bedrock.",
            ),
        );
        let Some(edits::Revision::Table(_, rows, _)) = rows[0].revision.as_deref() else {
            panic!("expected one tracked table");
        };
        let spans = &rows[1][1].spans;
        assert!(
            spans
                .iter()
                .any(|s| s.text == "ModelProvider" && s.revision == Some(LineKind::Added))
        );
        let context: String = spans
            .iter()
            .filter(|s| s.revision.is_none())
            .map(|s| s.text.as_str())
            .collect();
        assert!(context.ends_with("API provider uses a configured endpoint or Bedrock."));
    }

    #[test]
    fn shifted_copy_leaves_the_first_code_line_selectable() {
        let markdown = format!("```\n{}\n```", "x ".repeat(60));
        let mut parsed = Markdown::parse(&markdown);
        parsed.source.clone_from(&markdown);
        let mut doc = super::super::Prepared::from(parsed);
        doc.comparison = Some((Markdown::parse(&markdown), compare(&markdown, &markdown)));
        let mut preview = Preview {
            ready: Some(doc),
            version: Version::After,
            ..Preview::default()
        };
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 400.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| preview.show(ui, Layout::Unified, None),
            )
        };
        frame(vec![]).drop_without_applying_deltas();
        frame(vec![egui::Event::PointerMoved(egui::pos2(100., 35.))])
            .drop_without_applying_deltas();
        let mut out = frame(vec![]);
        out.textures_delta.clear();
        let text = |prefix: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with(prefix) => Some(t),
                    _ => None,
                })
                .unwrap()
        };
        let code = text("x ");
        let copy = text(&crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string());
        let line_end = code.pos.x + code.galley.rows[0].rect().right();
        let button = copy.pos + copy.galley.rect.center().to_vec2();
        assert!(
            line_end < button.x - 16.,
            "code ends at {line_end}, Copy is at {button:?}"
        );
    }

    #[test]
    fn first_diagram_copy_is_clear_of_the_floating_version_switch() {
        let source = "flowchart LR\nA --> B\n";
        let markdown = format!("```mermaid\n{source}```");
        let document = || {
            let mut doc = Markdown::parse(&markdown);
            doc.source.clone_from(&markdown);
            doc
        };
        for (version, width) in [
            (Version::Before, 600.),
            (Version::After, 600.),
            (Version::After, 290.),
        ] {
            let mut doc = super::super::Prepared::from(document());
            doc.comparison = Some((document(), compare(&markdown, &markdown)));
            let mut preview = Preview {
                ready: Some(doc),
                version,
                ..Preview::default()
            };
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            ctx.global_style_mut(|style| style.animation_time = 0.);
            let mut paint = |events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 400.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| preview.show(ui, Layout::Unified, None),
                );
                out.textures_delta.clear();
                out
            };
            let position = |output: &egui::FullOutput, label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos + t.galley.rect.center().to_vec2())
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let initial = paint(vec![]);
            let title = position(&initial, "Flowchart");
            let name = match version {
                Version::Before => "arrow-counter-clockwise",
                Version::After => "arrow-clockwise",
                Version::Diff => unreachable!(),
            };
            let trigger = crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
            let circle = position(&initial, &trigger);
            assert!(circle.y < title.y, "the diagram displaced the switch");
            let open = paint(vec![egui::Event::PointerMoved(circle)]);
            assert_eq!(position(&open, "Flowchart"), title);
            assert_eq!(position(&open, &trigger), circle);
            let icon = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
            let expanded = paint(vec![]);
            let pos = position(&expanded, &icon);
            assert!(
                pos.x + 28. < position(&expanded, "Diff").x || pos.y > circle.y + 28.,
                "Copy did not clear the pill"
            );
            paint(vec![egui::Event::PointerMoved(pos)]);
            assert_eq!(
                position(&paint(vec![]), &icon),
                pos,
                "Copy moved away from the pointer"
            );
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let out = paint(vec![
                egui::Event::PointerMoved(pos),
                click(true),
                click(false),
            ]);
            assert!(
                out.platform_output.commands.iter().any(
                    |cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text == source)
                ),
                "copy was covered at {pos:?}"
            );
        }
    }

    #[test]
    fn prose_replacements_keep_the_long_tail_once() {
        let old = "Tracing is off by default. Time is\nrelative to the first traced client. Check `None`.";
        let new = "Use `TRACE=1` for stderr. Both forms are off by default.\nTime is\nrelative to the first traced client. Check `None`.";
        for (a, b) in [(old, new), (new, old)] {
            let rows = compare(a, b);
            let Some(edits::Revision::Prose(cells)) = rows[0].revision.as_deref() else {
                panic!("expected one tracked paragraph");
            };
            let [cell] = cells.as_slice() else {
                panic!("expected exactly one paragraph")
            };
            let context: String = cell
                .spans
                .iter()
                .filter(|s| s.revision.is_none())
                .map(|s| s.text.as_str())
                .collect();
            assert!(context.ends_with("Time is relative to the first traced client. Check None."));
            assert_eq!(cell.spans.iter().filter(|s| s.text == "None").count(), 1);
            assert!(
                cell.spans
                    .iter()
                    .any(|s| s.text == "TRACE=1" && s.revision.is_some())
            );
        }
    }

    #[test]
    fn splitting_and_joining_prose_does_not_rewrite_the_sentences() {
        let joined = "First **sentence**.\nSecond `sentence`.";
        let split = "First **sentence**.\n\nSecond `sentence`.";
        for (a, b, count) in [(joined, split, 2), (split, joined, 1)] {
            let rows = compare(a, b);
            assert_eq!(rows.len(), 1);
            let Some(edits::Revision::Prose(cells)) = rows[0].revision.as_deref() else {
                panic!("expected a reflow")
            };
            assert_eq!(cells.len(), count);
            let mut paragraphs = Vec::new();
            for cell in cells {
                assert!(cell.spans.iter().all(|s| s.revision.is_none()));
                paragraphs.push(
                    cell.spans
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<String>(),
                );
            }
            assert_eq!(paragraphs.join(" "), "First sentence. Second sentence.");
        }
    }

    #[test]
    fn unchanged_strikethrough_does_not_hide_list_edits() {
        let rows = compare(
            "- Keep ~~old~~ item one\n- Keep ~~old~~ item two",
            "- Keep ~~old~~ item A\n- Keep ~~old~~ item B",
        );
        let mut changes = Vec::new();
        for row in rows.iter().filter(|r| r.changed()) {
            let Some(edits::Revision::Prose(cells)) = row.revision.as_deref() else {
                panic!("expected list revisions")
            };
            for cell in cells {
                changes.extend(
                    cell.spans
                        .iter()
                        .filter(|s| s.revision.is_some())
                        .map(|s| s.text.as_str()),
                );
            }
        }
        assert_eq!(changes, ["one", "A", "two", "B"]);
    }

    #[test]
    fn moving_a_break_keeps_the_middle_sentence_once() {
        let rows = compare("First.\nMiddle.\n\nLast.", "First.\n\nMiddle.\nLast.");
        assert_eq!(rows.len(), 2, "keep both source hunk targets");
        let mut paragraphs = Vec::new();
        for row in &rows {
            let Some(edits::Revision::Prose(cells)) = row.revision.as_deref() else {
                panic!("expected a reflow")
            };
            for cell in cells {
                paragraphs.push(
                    cell.spans
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<String>(),
                );
                assert!(cell.spans.iter().all(|s| s.revision.is_none()));
            }
        }
        assert_eq!(paragraphs, ["First.", "Middle. Last."]);
    }

    #[test]
    fn prose_pairs_with_its_edited_successor_after_inserted_paragraphs() {
        let rows = compare(
            "Direct chat starts with the question. Read the guide.",
            "Queue a message.\n\nKeep working.\n\nDirect chat starts with a question. Read the guide.",
        );
        assert_eq!(rows.len(), 1);
        let Some(edits::Revision::Prose(cells)) = rows[0].revision.as_deref() else {
            panic!("expected aligned paragraphs")
        };
        let [first, second, last] = cells.as_slice() else {
            panic!("expected three paragraphs")
        };
        assert!(
            first
                .spans
                .iter()
                .chain(&second.spans)
                .all(|s| s.revision == Some(LineKind::Added))
        );
        assert!(
            last.spans
                .iter()
                .any(|s| s.text == "the" && s.revision == Some(LineKind::Removed))
        );
        assert!(
            last.spans
                .iter()
                .any(|s| s.text == "a" && s.revision == Some(LineKind::Added))
        );
    }

    #[test]
    fn inserted_sentence_keeps_one_paragraph_and_marks_only_new_text() {
        use crate::shell::markdown::{Link, Style};

        let before = "Check **support**.\nThe adapters work offline.";
        for url in [
            "docs/diagnostics.md#capture-one-run-for-sharing",
            "https://example.org/diagnostics",
        ] {
            let after = format!(
                "Check **support**.\nFor missing models or protocol errors, [capture one Codex session]({url})\n\
                 with `--codex-log FILE` and review the file before sharing.\nThe adapters work offline."
            );
            let rows = compare(before, &after);
            let [row] = rows.as_slice() else {
                panic!("expected a single paragraph");
            };
            let Some(edits::Revision::Prose(cells)) = row.revision.as_deref() else {
                panic!("expected an inline revision instead of two blocks");
            };
            let [cell] = cells.as_slice() else {
                panic!("expected exactly one paragraph")
            };
            let text = |kind| {
                cell.spans
                    .iter()
                    .filter(|s| s.revision == kind)
                    .map(|s| s.text.as_str())
                    .collect::<String>()
            };
            assert_eq!(text(None), "Check support. The adapters work offline.");
            assert_eq!(text(Some(LineKind::Removed)), "");
            assert_eq!(
                text(Some(LineKind::Added)).trim(),
                "For missing models or protocol errors, capture one Codex session with --codex-log FILE and review the file before sharing."
            );
            assert!(cell.spans.iter().any(|s| s.text == "--codex-log FILE"
                && s.style == Style::Code
                && s.revision == Some(LineKind::Added)));
            if url.starts_with("https") {
                assert!(
                    cell.spans
                        .iter()
                        .any(|s| s.text == "capture one Codex session"
                            && s.link == Some(Link::Web(url.into()))
                            && s.revision == Some(LineKind::Added))
                );
            }
        }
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
    fn deleting_the_last_task_does_not_mark_the_preceding_task_as_replaced() {
        let rows = compare(
            "- [ ] Keep\n- [ ] Remove\n\n## Next",
            "- [ ] Keep\n\n## Next",
        );
        let edit = rows.iter().find(|row| row.changed()).unwrap();
        assert_eq!(edit.before, 1..2);
        assert!(edit.after.is_empty());
        assert!(!rows[0].changed());
    }

    #[test]
    fn single_table_edit_is_one_revision_in_both_preview_modes() {
        let old = "| Component | Props | Stories |\n| --- | --- | --- |\n| Sidebar | A | Empty |\n| Commands | B | Files |\n| Tabs | C | Many |";
        let new = old.replace("Files", "Files, Zen");
        for mode in [Layout::Unified, Layout::Linked] {
            let rows = compare(old, &new);
            assert_eq!((rows[0].old_line, rows[0].new_line), (Some(4), Some(4)));
            assert_eq!(rows[0].targets.len(), 1);
            let mut doc = super::super::Prepared::from(Markdown::parse(&new));
            doc.comparison = Some((Markdown::parse(old), rows));
            let mut preview = Preview {
                ready: Some(doc),
                ..Preview::default()
            };
            let mut output = egui::Context::default().run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 900.),
                    )),
                    ..Default::default()
                },
                |ui| preview.show(ui, mode, None),
            );
            output.textures_delta.clear();
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                labels.iter().filter(|&&s| s == "Component").count(),
                1,
                "{labels:?}"
            );
            assert!(
                labels.contains(&"Commands") && labels.contains(&"Files, Zen"),
                "{labels:?}"
            );
            for label in ["Sidebar", "Tabs", "Props", "A", "B", "C"] {
                assert_eq!(
                    labels.iter().filter(|&&s| s == label).count(),
                    1,
                    "{labels:?}"
                );
            }
        }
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
    fn source_numbers_follow_each_revision_across_a_deletion() {
        let rows = compare("before\ndeleted\nshared\nold", "before\nshared\nnew");
        let lines: Vec<_> = rows
            .iter()
            .flat_map(|row| &row.source)
            .map(|run| (run.text.as_str(), run.first))
            .collect();
        assert_eq!(
            lines,
            [
                ("  before", Some(1)),
                ("− deleted", Some(2)),
                ("  shared", Some(2)),
                ("− old", Some(4)),
                ("+ new", Some(3))
            ]
        );
    }

    #[test]
    fn source_retains_blank_lines_between_blocks() {
        let rows = compare("A\n\nB", "A\n\nC");
        let source: Vec<_> = rows
            .iter()
            .flat_map(|row| &row.source)
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(source.join("\n"), "  A\n  \n− B\n+ C");
    }

    #[test]
    fn linked_target_reveals_one_late_edit_in_a_long_fence() {
        let prefix = "same\n".repeat(150);
        let rows = compare(
            &format!("```\n{prefix}old\n```"),
            &format!("```\n{prefix}new\n```"),
        );
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                let rect = rows[0].code(ui, Some(0)).expect("late edit target");
                assert!(rect.top() > 1000. && rect.height() < 100.);
            })
            .drop_without_applying_deltas();
    }

    #[test]
    fn table_edits_render_once_without_inline_or_margin_excerpts() {
        let old = "| Platform |\n| --- |\n| Linux |\n| macOS |\n| Windows |\n| Linux VM |";
        let new = "| Platform |\n| --- |\n| Linux |\n| Steam Deck |\n| macOS |\n| Windows |";
        let rows = compare(old, new);
        assert_eq!(rows[0].hunks, 0..2);
        let mut doc = super::super::Prepared::from(Markdown::parse(new));
        doc.comparison = Some((Markdown::parse(old), rows));
        let mut preview = Preview {
            ready: Some(doc),
            ..Preview::default()
        };
        for width in [600., 1500.] {
            let mut output = egui::Context::default().run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.),
                    )),
                    ..Default::default()
                },
                |ui| preview.show(ui, Layout::Unified, Some(1)),
            );
            output.textures_delta.clear();
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect();
            assert!(
                !labels
                    .iter()
                    .any(|s| s.starts_with("Change ") || s.contains(['|', '→'])),
                "{labels:?}"
            );
            for name in ["Steam Deck", "Linux VM"] {
                assert_eq!(
                    labels.iter().filter(|&&s| s == name).count(),
                    1,
                    "{labels:?}"
                );
            }
        }
    }

    #[test]
    fn table_header_and_first_row_have_distinct_jump_targets() {
        let old = format!(
            "| Name | Count |\n| --- | --- |\n| First | 1 |\n{}| Last | 100 |",
            "| Same | 5 |\n".repeat(90)
        );
        let new = old
            .replace("Count", "Total")
            .replace("First | 1", "First | 2")
            .replace("100", "200");
        let rows = compare(&old, &new);
        assert_eq!(rows[0].hunks, 0..3);
        let Some(edits::Revision::Table(_, _, targets)) = rows[0].revision.as_deref() else {
            panic!("expected one table");
        };
        assert_eq!(targets, &[0, 1, 92]);
    }

    #[test]
    fn linked_table_keeps_the_edit_beside_its_source() {
        for version in [Version::Diff, Version::Before, Version::After] {
            check_linked_table(version);
        }
    }

    fn check_linked_table(version: Version) {
        let old = format!(
            "| Name | Count |\n| --- | --- |\n{}| Last | 100 |",
            "| Same | 1 |\n".repeat(90)
        );
        let new = old.replace("100", "200");
        let mut doc = super::super::Prepared::from(Markdown::parse(&new));
        doc.comparison = Some((Markdown::parse(&old), compare(&old, &new)));
        let mut preview = Preview {
            ready: Some(doc),
            version,
            ..Preview::default()
        };
        let ctx = egui::Context::default();
        let mut visible = false;
        let mut source_visible = false;
        for frame in 0..12 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 300.),
                    )),
                    time: Some(f64::from(frame) * 0.1),
                    ..Default::default()
                },
                |ui| preview.show(ui, Layout::Linked, Some(0)),
            );
            let contains = |label| {
                output.shapes.iter().any(|item| {
                matches!(&item.shape, egui::Shape::Text(t) if t.galley.text() == label && item.clip_rect.contains(t.pos))
            })
            };
            visible = contains("Last");
            source_visible = contains("+ | Last | 200 |");
            output.drop_without_applying_deltas();
        }
        assert!(visible, "the linked edit scrolled out of view");
        assert!(source_visible, "the source edit scrolled out of view");
    }

    #[test]
    fn warm_revisions_skip_offscreen_paragraphs() {
        use std::fmt::Write as _;
        let mut old = String::new();
        for i in 0..500 {
            writeln!(old, "Item {i} old.\n").unwrap();
        }
        let new = old.replace("old", "new");
        for mode in [Layout::Unified, Layout::Linked] {
            let mut doc = super::super::Prepared::from(Markdown::parse(&new));
            doc.comparison = Some((Markdown::parse(&old), compare(&old, &new)));
            let mut preview = Preview {
                ready: Some(doc),
                ..Preview::default()
            };
            let ctx = egui::Context::default();
            for _ in 0..4 {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480., 300.),
                        )),
                        ..Default::default()
                    },
                    |ui| preview.show(ui, mode, None),
                )
                .drop_without_applying_deltas();
            }
            ctx.fonts(|fonts| {
                let count = fonts.num_galleys_in_cache();
                assert!(count < 100, "preview retained {count} layouts");
            });
        }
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
