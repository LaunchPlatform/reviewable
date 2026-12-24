//! A fixed-width, vertically scrolling text preview. Each paragraph is one
//! selectable egui label inside one scope, as in Reviewable's Markdown view.
use crate::prose::Prepared;
use egui::{FontDefinitions, Label, Rect, Ui, Vec2, epaint::Fonts, text::LayoutJob, vec2};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Current,
    Prepared,
    Reuse,
}

/// Prepare in an isolated font store. Only numbers cross into the painter,
/// so background galleys cannot refer to the UI's texture atlas.
pub fn prepare(jobs: &[LayoutJob], scale: f32) -> Vec<Prepared> {
    let mut fonts = Fonts::new(Default::default(), FontDefinitions::default());
    jobs.iter()
        .map(|job| {
            let mut unwrapped = job.clone();
            unwrapped.wrap.max_width = f32::INFINITY;
            unwrapped.round_output_to_gui = false;
            let galley = fonts.layout_uncached(scale, Arc::new(unwrapped));
            Prepared::new(&galley, job)
        })
        .collect()
}

#[derive(Default)]
struct Measurement {
    size: Option<Vec2>,
    ends: Vec<usize>,
    // Ask egui for the old cache key only if every line still breaks in
    // the same place. Do not retain a galley across atlas invalidation.
    key: Option<f32>,
    last_visible_width: Option<f32>,
}

pub struct Preview<'a> {
    jobs: &'a [LayoutJob],
    prepared: &'a [Prepared],
    mode: Mode,
    width: Option<f32>,
    blocks: Vec<Measurement>,
    scratch: Vec<usize>,
    tops: Vec<f32>,
}

impl<'a> Preview<'a> {
    pub fn new(jobs: &'a [LayoutJob], prepared: &'a [Prepared], mode: Mode) -> Self {
        assert_eq!(jobs.len(), prepared.len());
        Self {
            jobs,
            prepared,
            mode,
            width: None,
            blocks: (0..jobs.len()).map(|_| Measurement::default()).collect(),
            scratch: vec![],
            tops: vec![0.; jobs.len() + 1],
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let changed = self.width.replace(width) != Some(width);
        if self.mode == Mode::Reuse {
            self.indexed(ui, width, changed);
            return;
        }
        for (index, block) in self.blocks.iter_mut().enumerate() {
            let job = &self.jobs[index];
            if changed {
                // Current file previews invalidate measurements on every
                // width change (src/ui/pulls/markdown/layout.rs).
                block.size = None;
                if self.mode == Mode::Prepared {
                    self.prepared[index].breaks(width, &mut self.scratch);
                    block.size = Some(vec2(
                        width,
                        height(job, ui.ctx().pixels_per_point(), self.scratch.len()),
                    ));
                }
            }
            if let Some(size) = block.size {
                let rect = Rect::from_min_size(ui.next_widget_position(), size);
                if !ui.is_rect_visible(rect) {
                    ui.advance_cursor_after_rect(rect);
                    continue;
                }
            }
            let response = ui
                .scope(|ui| {
                    ui.add(Label::new(job.clone()).wrap().selectable(true));
                })
                .response;
            block.size = Some(response.rect.size());
        }
    }

    fn indexed(&mut self, ui: &mut Ui, width: f32, changed: bool) {
        let scale = ui.ctx().pixels_per_point();
        let gap = ui.spacing().item_spacing.y;
        if changed {
            for (i, p) in self.prepared.iter().enumerate() {
                p.breaks(width, &mut self.scratch);
                self.tops[i + 1] =
                    self.tops[i] + height(&self.jobs[i], scale, self.scratch.len()) + gap;
            }
        }
        let y = ui.next_widget_position().y;
        let first =
            self.tops[1..].partition_point(|bottom| y + bottom - gap < ui.clip_rect().top());
        let end =
            self.tops[..self.jobs.len()].partition_point(|top| y + top <= ui.clip_rect().bottom());
        // One egui scope per paragraph. Preserve the IDs of labels used
        // for selection even when skipping entire ranges on either side.
        let skip = |ui: &mut Ui, from: usize, to: usize| {
            if to > from {
                let h = self.tops[to] - self.tops[from] - gap;
                ui.advance_cursor_after_rect(Rect::from_min_size(
                    ui.next_widget_position(),
                    vec2(width, h),
                ));
                ui.skip_ahead_auto_ids(to - from - 1);
            }
        };
        skip(ui, 0, first);
        for i in first..end {
            let block = &mut self.blocks[i];
            if block.last_visible_width.replace(width) != Some(width) {
                self.prepared[i].breaks(width, &mut self.scratch);
                if block.ends != self.scratch || block.size.is_some_and(|s| s.x >= width.round()) {
                    block.key = None;
                    block.ends.clone_from(&self.scratch);
                }
            }
            let mut job = self.jobs[i].clone();
            job.wrap.max_width = *block.key.get_or_insert(width);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            block.size = Some(galley.size());
            // egui may clamp the final label width. A clamped label must
            // be remeasured even if its line breaks stay unchanged.
            if galley.size().x >= block.key.unwrap().round() {
                block.key = None;
            }
            ui.scope(|ui| {
                ui.add(Label::new(galley).selectable(true));
            });
        }
        skip(ui, end.max(first), self.jobs.len());
    }
}

fn height(job: &LayoutJob, scale: f32, rows: usize) -> f32 {
    use egui::emath::GuiRounding as _;
    let pitch = job.sections[0].format.line_height.unwrap();
    ((pitch * scale).round() * rows as f32 / scale).round_ui()
}
