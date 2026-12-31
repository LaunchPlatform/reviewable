//! Hover previews are independent of the gutter drag and the current draft.
use super::{CodeState, DiffMode};
use crate::diff::HunkMark;
use crate::shell::ComposerMode;
use crate::ui::{GutterDrag, RowGeom, kit};
use egui::{Rect, Ui, pos2, vec2};

#[derive(Clone, Copy)]
pub(in crate::ui) struct Preview {
    side: u8,
    first: u32,
    last: u32,
    gutter: Rect,
    pub(super) bar: Rect,
}

impl Preview {
    fn at(row: &RowGeom, marks: &[HunkMark], mode: DiffMode, viewport: Rect) -> Option<Self> {
        let mark = &marks[super::scroll::hunk_near_row(marks, mode, row.row)?];
        let (first, last) = if mode == DiffMode::Split && row.side == 0 {
            mark.removed?
        } else {
            mark.added?
        };
        // Nearest-hunk navigation also covers context and empty-side anchors.
        if !(first..=last).contains(&row.line_no?) {
            return None;
        }
        let gutter = Rect::from_x_y_ranges(row.rect.left()..=row.text_left, row.rect.y_range());
        let size = vec2(184., 32.);
        // Keep the gutter available for dragging even in a narrow right pane.
        let left = if viewport.right() - row.text_left < size.x
            && gutter.left() - viewport.left() >= size.x
        {
            gutter.left() - size.x
        } else {
            row.text_left
        };
        let top = (row.rect.center().y - size.y / 2.)
            .min(viewport.bottom() - size.y)
            .max(viewport.top());
        Some(Self {
            side: row.side,
            first,
            last,
            gutter,
            bar: Rect::from_min_size(pos2(left, top), size),
        })
    }

    fn paint_range(self, ui: &Ui, rows: &[RowGeom], viewport: Rect, opacity: f32) {
        let color = kit::accent(ui).gamma_multiply(opacity);
        let painter = ui.painter_at(viewport);
        let x = self.gutter.right() - 5.;
        let mut top = viewport.top();
        let mut bottom = viewport.bottom();
        for row in rows.iter().filter(|r| r.side == self.side) {
            if row.line_no == Some(self.first) {
                top = row.rect.top() + 4.;
                painter.circle_filled(pos2(x, top), 3., color);
            }
            if row.line_no == Some(self.last) {
                bottom = row.rect.bottom() - 4.;
                painter.circle_filled(pos2(x, bottom), 3., color);
            }
        }
        painter.vline(x, top..=bottom, (2., color));
    }

    fn toolbar(self, ui: &mut Ui, fade: kit::HoverActions, active: bool) -> Option<ComposerMode> {
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("hunk-actions", self.side, self.first))
                .max_rect(self.bar.shrink(4.))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if !active {
            bar.disable();
        }
        fade.show(&mut bar, |ui| {
            ui.painter().rect(
                self.bar,
                6.,
                ui.visuals().window_fill(),
                ui.visuals().window_stroke(),
                egui::StrokeKind::Inside,
            );
            let ask = kit::menu_button(ui, "sparkle", "Ask AI");
            let comment = kit::menu_button(ui, "chat-circle", "Comment");
            if ask.clicked() {
                Some(ComposerMode::Ask)
            } else if comment.clicked() {
                Some(ComposerMode::Review)
            } else {
                None
            }
        })
    }
}

impl CodeState {
    pub(super) fn over_hunk_bar(&self, pos: Option<egui::Pos2>) -> bool {
        self.hunk_preview
            .is_some_and(|p| pos.is_some_and(|pos| p.bar.contains(pos)))
    }

    pub(super) fn show_hunk_actions(&mut self, ui: &mut Ui, marks: &[HunkMark], mode: DiffMode) {
        let Some(viewport) = self.viewport else {
            self.hunk_preview = None;
            return;
        };
        // A drag release leaves the pointer in the gutter. Wait for a new hover
        // before covering the selected code or its composer.
        if self.hunk_preview.is_none()
            && !ui.input(|i| {
                i.events
                    .iter()
                    .any(|event| matches!(event, egui::Event::PointerMoved(_)))
            })
        {
            return;
        }
        let input = super::pointer_frame(ui.ctx());
        let on_bar = self.over_hunk_bar(input.pos);
        if self.frame.scrolled
            || self.divider_drag
            || egui::Popup::is_any_open(ui.ctx())
            || (!on_bar
                && (input.button.released
                    || input.button.down
                    || input.button.pressed
                    || self.frame.suppress_press))
        {
            self.hunk_preview = None;
            return;
        }
        let hovered = input
            .pos
            .filter(|pos| viewport.contains(*pos) && ui.rect_contains_pointer(viewport))
            .and_then(|pos| {
                if on_bar {
                    return self.hunk_preview;
                }
                let row = self
                    .geoms
                    .iter()
                    .find(|r| r.rect.contains(pos) && pos.x < r.text_left)?;
                Preview::at(row, marks, mode, viewport)
            });
        let Some(preview) = hovered.or(self.hunk_preview) else {
            return;
        };
        let region = hovered.map_or(preview.bar, |p| p.gutter.union(p.bar));
        let fade = kit::HoverActions::for_rect(ui, region);
        let opacity = fade.opacity(ui);
        self.hunk_preview = (opacity > 0.).then_some(preview);
        if opacity > 0. {
            preview.paint_range(ui, &self.geoms, viewport, opacity);
            if let Some(mode) = preview.toolbar(ui, fade, hovered.is_some()) {
                self.hunk_action = Some((
                    GutterDrag {
                        side: preview.side,
                        anchor: preview.first,
                        head: preview.last,
                    },
                    mode,
                ));
                self.hunk_preview = None;
                ui.ctx().request_repaint();
            }
        }
    }
}
