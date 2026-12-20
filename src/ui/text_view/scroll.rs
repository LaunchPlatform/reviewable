//! Follow manual scrolling without treating animated reveals as user input.
use super::{CodeState, DiffMode};
use crate::ui::LayoutKind;

#[derive(Clone, Copy)]
pub(in crate::ui) struct ScrollInput {
    previous_y: f32,
    wheel: bool,
}

impl ScrollInput {
    pub(in crate::ui) fn moved(self, ui: &egui::Ui, code: &CodeState) -> bool {
        code.scroll_offset
            .is_some_and(|offset| (offset.y - self.previous_y).abs() > f32::EPSILON)
            && (!self.wheel || ui.input(|i| i.smooth_scroll_delta.y == 0.0))
    }
}

impl CodeState {
    pub(in crate::ui) fn scroll_input(
        &self,
        ui: &egui::Ui,
        last_navigation: Option<f64>,
    ) -> Option<ScrollInput> {
        let previous_y = self.scroll_offset?.y;
        let viewport = self.viewport?;
        let scrub = matches!(
            self.pending_minimap_scroll,
            Some(crate::ui::PendingMinimapScroll::Fraction(_))
        );
        let bar_width = ui.spacing().scroll.bar_width;
        ui.input_mut(|input| {
            // egui smooths a wheel notch over several frames. Once navigation takes
            // over, discard that tail only inside the code viewport.
            if input.smooth_scroll_delta.y != 0.0
                && input
                    .pointer
                    .hover_pos()
                    .is_some_and(|pos| viewport.contains(pos))
                && last_navigation.is_some_and(|key| {
                    input.time - f64::from(input.time_since_last_scroll()) <= key
                })
            {
                input.smooth_scroll_delta.y = 0.0;
            }
            let dragging = input.pointer.primary_down()
                && input.pointer.press_origin().is_some_and(|pos| {
                    viewport.contains(pos) && pos.x >= viewport.right() - bar_width
                });
            let wheel = !scrub && !dragging;
            (!wheel || input.smooth_scroll_delta.y != 0.0)
                .then_some(ScrollInput { previous_y, wheel })
        })
    }

    /// Distances to the viewport midpoint use placed strips so wraps and notes count.
    pub(in crate::ui) fn visible_rows(&self) -> Option<impl Iterator<Item = (f32, usize)> + '_> {
        let viewport = self.viewport?;
        let offset = self.scroll_offset?;
        let strips = &self.viewer_layout.as_ref()?.layout.strips;
        let first = strips.partition_point(|strip| strip.y + strip.height <= offset.y);
        let middle = offset.y + viewport.height() * 0.5;
        Some(
            strips[first..]
                .iter()
                .take_while(move |strip| strip.y < offset.y + viewport.height())
                .filter_map(move |strip| {
                    let crate::ui::viewer::Strip::Code { row, .. } = strip.strip else {
                        return None;
                    };
                    let distance = (middle - middle.clamp(strip.y, strip.y + strip.height)).abs();
                    Some((distance, row))
                }),
        )
    }

    pub(in crate::ui) fn visible_hunk(
        &self,
        marks: &[crate::diff::HunkMark],
        mode: DiffMode,
        clicked: Option<usize>,
    ) -> Option<usize> {
        let kind = self.viewer_layout.as_ref()?.key.kind;
        if !matches!(
            (kind, mode),
            (LayoutKind::Unified, DiffMode::Unified) | (LayoutKind::Split, DiffMode::Split)
        ) {
            return None;
        }
        let row = clicked.or_else(|| {
            self.visible_rows()?
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, row)| row)
        })?;
        hunk_near_row(marks, mode, row)
    }
}

/// Hunk spans are ordered in display space, even when edits share a source line.
fn hunk_near_row(marks: &[crate::diff::HunkMark], mode: DiffMode, row: usize) -> Option<usize> {
    let span = |mark: &crate::diff::HunkMark| {
        if mode == DiffMode::Split {
            (mark.split_row, mark.split_end_row)
        } else {
            (mark.unified_row, mark.unified_end_row)
        }
    };
    let next = marks.partition_point(|mark| span(mark).1 < row);
    match (next.checked_sub(1), marks.get(next)) {
        (Some(prev), Some(mark))
            if row - span(&marks[prev]).1 < span(mark).0.saturating_sub(row) =>
        {
            Some(prev)
        }
        (_, Some(_)) => Some(next),
        (prev, None) => prev,
    }
}
