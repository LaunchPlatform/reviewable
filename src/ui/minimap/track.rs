//! Insert inline thread slots into the cached code image without rebuilding it.
use super::model::LaidOutHunk;
use super::model::MinimapHunk;
use super::model::rows_f32;
use crate::ui::viewer::AnnotationAnchor;

#[derive(Clone, Copy)]
pub(super) struct Track<'a> {
    pub(super) full: egui::Rect,
    pub(super) code: egui::Rect,
    annotations: &'a [AnnotationAnchor],
    rows: usize,
    slot: f32,
}

impl<'a> Track<'a> {
    pub(super) fn new(
        available: egui::Rect,
        height: f32,
        rows: usize,
        annotations: &'a [AnnotationAnchor],
    ) -> Self {
        // Keep at least half the rail for code in very dense discussions.
        let count = rows_f32(annotations.len());
        let slot = 10_f32.min(available.height() * 0.5 / count.max(1.));
        let mut code = available;
        code.set_height(height.min(available.height() - count * slot));
        let mut full = code;
        full.set_height(code.height() + count * slot);
        Self {
            full,
            code,
            annotations,
            rows,
            slot,
        }
    }

    fn boundary(self, anchor: &AnnotationAnchor) -> f32 {
        rows_f32(anchor.rows_before) / rows_f32(self.rows.max(1))
    }

    fn offset(self, index: usize) -> f32 {
        rows_f32(index) * self.slot
    }

    pub(super) fn slots(self) -> impl Iterator<Item = (&'a AnnotationAnchor, egui::Rect)> {
        self.annotations.iter().enumerate().map(move |(i, anchor)| {
            let y = self.code.top() + self.boundary(anchor) * self.code.height() + self.offset(i);
            let rect = egui::Rect::from_min_size(
                egui::pos2(self.full.left(), y),
                egui::vec2(self.full.width(), self.slot),
            );
            (anchor, rect)
        })
    }

    /// Remove slot heights before resolving ordinary row clicks or scrubs.
    pub(super) fn code_pos(self, pos: egui::Pos2) -> egui::Pos2 {
        let mut y = pos.y;
        for (_, slot) in self.slots() {
            if slot.top() >= pos.y {
                break;
            }
            y -= (pos.y - slot.top()).min(self.slot);
        }
        egui::pos2(pos.x, y)
    }

    pub(super) fn fraction(self, code: f32, annotations: f32) -> f32 {
        (code * self.code.height() + annotations * self.slot) / self.full.height()
    }

    pub(super) fn image(self, painter: &egui::Painter, rect: egui::Rect, id: egui::TextureId) {
        let mut start = 0.;
        let mut y = rect.top();
        for (end, bottom) in self
            .slots()
            .map(|(a, slot)| (self.boundary(a), slot.top()))
            .chain(std::iter::once((1., rect.bottom())))
        {
            if end > start {
                painter.image(
                    id,
                    egui::Rect::from_x_y_ranges(rect.x_range(), y..=bottom),
                    egui::Rect::from_x_y_ranges(0.0..=1., start..=end),
                    egui::Color32::WHITE,
                );
            }
            y = bottom + self.slot;
            start = end;
        }
    }

    /// Restrict expanded hunk hit targets to their own side of each break.
    /// A thread in the middle of a hunk splits the band into two pieces.
    pub(super) fn bands(self, laid: Vec<LaidOutHunk>, hunks: &[MinimapHunk]) -> Vec<LaidOutHunk> {
        if self.annotations.is_empty() {
            return laid;
        }
        let mut result = Vec::with_capacity(laid.len());
        for item in laid {
            let hunk = &hunks[item.hunk_index];
            let first = self
                .annotations
                .partition_point(|a| a.rows_before <= hunk.start_row);
            let end = hunk.start_row + hunk.row_span.max(1);
            let mut top = item.top;
            let cut =
                |a: &AnnotationAnchor| self.code.top() + self.boundary(a) * self.code.height();
            if first > 0 {
                top = top.max(cut(&self.annotations[first - 1]));
            }
            for i in first..=self.annotations.len() {
                let next = self.annotations.get(i);
                let bottom = next.map_or(item.bottom, |a| item.bottom.min(cut(a)));
                if bottom > top {
                    let shift = self.offset(i);
                    result.push(LaidOutHunk {
                        top: top + shift,
                        bottom: bottom + shift,
                        ..item
                    });
                }
                if bottom >= item.bottom || next.is_none_or(|a| a.rows_before >= end) {
                    break;
                }
                top = bottom;
            }
        }
        result
    }
}
