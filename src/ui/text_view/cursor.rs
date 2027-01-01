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

pub(in crate::ui) fn hunk(painter: &Painter, rect: Rect, emphasis: f32) {
    super::row::paint_focus_border(painter, rect, emphasis, 6);
}

pub(in crate::ui) struct Row<'a> {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) rect: Rect,
    pub(in crate::ui) origin: Pos2,
    pub(in crate::ui) galley: &'a egui::Galley,
}

// Split columns have a fixed width and share the vertical scroller. Pan
// only the active pane's text, keeping gutter labels and hit targets fixed.
pub(super) fn split_offset(
    ui: &Ui,
    env: &super::PaintEnv<'_>,
    span: &super::Span<'_>,
    galley: &egui::Galley,
    width: f32,
    side: u8,
) -> f32 {
    let target = env
        .code
        .source_flash
        .as_ref()
        .and_then(|flash| Some((flash, flash.start(side)?)));
    let (line, range, id) = if let Some((flash, (line, col))) = target {
        (
            line,
            flash.columns(line, side, galley.end().index.0),
            ui.make_persistent_id(("source-pan", env.tab_id, side, line, col)),
        )
    } else if let Some(offset) = env.code.pan.offset(side) {
        return offset;
    } else if let Some(cursor) = env
        .zen_cursor
        .filter(|c| c.mode != LineMode::Lines && env.nav_split_focus == Some(side))
    {
        (
            cursor.line,
            None,
            ui.make_persistent_id(("zen-pan", env.tab_id, env.nav_split_focus)),
        )
    } else {
        return 0.;
    };
    let previous = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or_default();
    if span.no != Some(line) {
        return previous;
    }
    let Some(range) = range.or_else(|| env.zen_cursor?.block(span.text)) else {
        return 0.;
    };
    let row = Row {
        line,
        rect: Rect::ZERO,
        origin: Pos2::ZERO,
        galley,
    };
    let block = row.block(range);
    let offset = pan(previous, width, block);
    if (offset - previous).abs() > 0.01 {
        ui.data_mut(|d| d.insert_temp(id, offset));
        ui.ctx().request_repaint();
    }
    offset
}

fn pan(previous: f32, width: f32, block: Rect) -> f32 {
    previous
        .max(block.right() + 4. - width)
        .min(block.left() - 4.)
        .max(0.)
}

/// egui scrolls to the viewport edge. Reserve the fixed gutter when
/// revealing a target that has moved behind it.
pub(super) fn reveal(ui: &Ui, painter: &Painter, mut target: Rect, margin: f32) {
    let viewport = ui.clip_rect();
    let left = painter.clip_rect().left();
    if target.left() < left {
        target.min.x -= left - viewport.left();
    }
    if !viewport.contains_rect(target) {
        ui.scroll_to_rect(target.expand(margin), None);
    }
}

impl Row<'_> {
    pub(super) fn block(&self, range: std::ops::Range<usize>) -> Rect {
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
        let arrival = if active {
            let now = ui.input(|i| i.time);
            let start = ui.data_mut(|d| {
                let last = d.get_temp_mut_or_insert_with(id.with("arrival"), || (self.line, now));
                if last.0 != self.line {
                    *last = (self.line, now);
                }
                last.1
            });
            let t = crate::ui::kit::narrow_f32((now - start) / 0.16);
            if t < 1. {
                ui.ctx().request_repaint();
            }
            (1. - t).clamp(0., 1.)
        } else {
            0.
        };
        if cursor.mode == LineMode::Lines {
            if active {
                let t = ui
                    .ctx()
                    .animate_bool_with_time(id.with("block"), false, 0.12);
                painter.rect_filled(
                    self.rect,
                    0.,
                    color.gamma_multiply(0.14 * (1. - t) + 0.12 * arrival),
                );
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
        if moved {
            reveal(ui, painter, target, 4.);
        }
        // Animate the emphasis only. The endpoint must match the selection on every frame.
        let rect = target;
        painter.rect_filled(
            rect,
            1.,
            color.gamma_multiply(0.20 + 0.16 * t + 0.12 * arrival),
        );
        painter.rect_stroke(rect, 1., (1.4, color), egui::StrokeKind::Inside);
        painter.hline(rect.x_range(), rect.bottom() - 1., (2., color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_pan_reveals_both_ends_and_preserves_a_visible_cell() {
        let far = Rect::from_min_size(egui::pos2(800., 0.), egui::vec2(32., 18.));
        let offset = pan(0., 200., far);
        assert!(far.right() - offset <= 200. && far.left() - offset >= 0.);
        assert!((pan(offset, 200., far.translate(egui::vec2(-20., 0.))) - offset).abs() < 0.1);
        assert!(pan(offset, 200., Rect::from_min_size(Pos2::ZERO, far.size())) < 0.1);
    }

    #[test]
    fn block_lands_on_the_new_cell_in_the_first_frame() {
        let ctx = egui::Context::default();
        for (time, preferred) in [(0., 0), (0.01, 6)] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut target = Rect::NOTHING;
            let mut out = ctx.run_ui(input, |ui| {
                let galley = ui.painter().layout_no_wrap(
                    "one two".into(),
                    egui::FontId::monospace(14.),
                    Color32::WHITE,
                );
                let row = Row {
                    line: 1,
                    rect: ui.max_rect(),
                    origin: ui.min_rect().min,
                    galley: &galley,
                };
                target = row.block(preferred..preferred + 1);
                let cursor = Cursor {
                    line: 1,
                    mode: LineMode::Free {
                        preferred,
                        anchor: 0,
                    },
                    anchor: None,
                };
                row.paint(ui, ui.painter(), cursor, ui.scope_id());
            });
            out.textures_delta.clear();
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == target && r.stroke.width > 0.)));
        }
    }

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
