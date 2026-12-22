//! Zen cursors paint independently of the transient navigation HUD.
use crate::ui::nav::{Cursor, LineMode};
use egui::{Color32, Painter, Pos2, Rect, Ui};

fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(113, 197, 255)
    } else {
        Color32::from_rgb(16, 92, 178)
    }
}

pub(in crate::ui) fn hunk(ui: &Ui, painter: &Painter, rect: Rect, emphasis: f32) {
    painter.rect_stroke(
        rect,
        6.,
        (2. + emphasis * 1.5, accent(ui)),
        egui::StrokeKind::Inside,
    );
}

pub(in crate::ui) struct Row<'a> {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) rect: Rect,
    pub(in crate::ui) origin: Pos2,
    pub(in crate::ui) galley: &'a egui::Galley,
}

impl Row<'_> {
    fn block(&self, range: std::ops::Range<usize>) -> Rect {
        let mut rect = super::wrap::visual_char_rects(self.galley, range.start, range.end)
            .into_iter()
            .next()
            .unwrap_or_else(|| self.galley.pos_from_cursor(egui::text::CCursor::new(0)));
        if rect.width() < 1. {
            rect.set_width(7.);
        }
        rect.translate(self.origin.to_vec2())
    }

    pub(in crate::ui) fn paint(&self, ui: &Ui, painter: &Painter, cursor: Cursor, id: egui::Id) {
        let color = accent(ui);
        let active = self.line == cursor.line;
        let visible = self.rect.intersect(ui.clip_rect());
        if cursor.mode == LineMode::Lines {
            if active {
                let t = ui
                    .ctx()
                    .animate_bool_with_time(id.with("block"), false, 0.12);
                painter.rect_filled(self.rect, 0., color.gamma_multiply(0.14 * (1. - t)));
                let mut edge = self.rect;
                edge.set_left(visible.left());
                edge.set_width(4.);
                painter.rect_filled(edge, 1., color);
            }
            return;
        }
        let text = self.galley.text();
        if cursor.anchor.is_some()
            && let Some(cols) = cursor.columns(self.line, text)
        {
            let fill = color.gamma_multiply(0.28);
            if cols.is_empty() {
                painter.rect_filled(self.block(cols), 1., fill);
            } else {
                for rect in super::wrap::visual_char_rects(self.galley, cols.start, cols.end) {
                    painter.rect_filled(rect.translate(self.origin.to_vec2()), 1., fill);
                }
            }
        }
        if !active {
            return;
        }
        let Some(cell) = cursor.block(text) else {
            return;
        };
        let target = self.block(cell);
        let t = ui
            .ctx()
            .animate_bool_with_time(id.with("block"), true, 0.12);
        let motion = id.with("position");
        let moved = ui.data_mut(|data| {
            let prev = data.get_temp::<Cursor>(motion);
            data.insert_temp(motion, cursor);
            prev != Some(cursor)
        });
        if moved && !ui.clip_rect().contains_rect(target) {
            ui.scroll_to_rect(target.expand(4.), None);
        }
        let x = ui
            .ctx()
            .animate_value_with_time(id.with("x"), target.left() - self.origin.x, 0.08);
        let y = ui
            .ctx()
            .animate_value_with_time(id.with("y"), target.top() - self.origin.y, 0.08);
        let rect = Rect::from_min_size(self.origin + egui::vec2(x, y), target.size());
        painter.rect_filled(rect, 1., color.gamma_multiply(0.20 + 0.16 * t));
        painter.rect_stroke(rect, 1., (1.4, color), egui::StrokeKind::Inside);
        painter.hline(rect.x_range(), rect.bottom() - 1., (2., color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_at_soft_break_starts_on_the_next_visual_row() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.painter().layout(
                "abc def ghi".into(),
                egui::FontId::monospace(14.),
                Color32::WHITE,
                40.,
            );
            let first = galley.rows[0].char_count_excluding_newline().0;
            let origin = egui::pos2(17., 20.);
            let row = Row {
                line: 1,
                rect: ui.max_rect(),
                origin,
                galley: &galley,
            };
            let block = row.block(first..first + 1);
            assert!((block.left() - origin.x).abs() < 1.);
            assert!(block.top() >= origin.y + galley.rows[1].rect().top() - 1.);
            assert!(block.width() > 1.);
        })
        .drop_without_applying_deltas();
    }
}
