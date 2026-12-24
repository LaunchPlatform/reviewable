//! Single-line choices and the same interaction surface for richer rows.

use egui::{Color32, Response, Stroke, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum RowState {
    Idle,
    Selected,
}

impl From<bool> for RowState {
    fn from(selected: bool) -> Self {
        if selected { Self::Selected } else { Self::Idle }
    }
}

impl RowState {
    /// Left-aligned, truncated label. Only construct rich text inside the viewport.
    pub(in crate::ui) fn show(
        self,
        ui: &mut Ui,
        width: f32,
        name: &str,
        label: impl FnOnce(&Ui) -> egui::WidgetText,
    ) -> Response {
        let height = ui.spacing().interact_size.y;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        if ui.is_rect_visible(rect) {
            let color = self.paint(ui, &response);
            let inset = ui.spacing().button_padding.x;
            let galley = label(ui).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                (width - 2.0 * inset).max(0.0),
                egui::TextStyle::Button,
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    response.enabled(),
                    self == Self::Selected,
                    name,
                )
            });
            let pos = egui::pos2(rect.left() + inset, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, color);
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// Paint a visible row, returning the foreground for its custom content.
    pub(in crate::ui) fn paint(self, ui: &Ui, response: &Response) -> Color32 {
        self.paint_over(ui, response, Color32::TRANSPARENT)
    }

    /// Preserve the host's resting tint (e.g. commits within a comparison).
    pub(in crate::ui) fn paint_over(self, ui: &Ui, response: &Response, base: Color32) -> Color32 {
        let selected = self == Self::Selected;
        let visuals = ui.style().interact_selectable(response, selected);
        // Selection and keyboard focus must remain unambiguous, even when
        // stepping through a list faster than the hover fade.
        let focused = response.has_focus();
        let pressed = response.is_pointer_button_down_on();
        let hover = super::interaction(ui, response.id, response.hovered().into());
        let fill = if selected || focused || pressed {
            visuals.bg_fill
        } else if hover > 0. {
            base.lerp_to_gamma(ui.visuals().widgets.hovered.bg_fill, hover)
        } else {
            base
        };
        if fill != Color32::TRANSPARENT {
            let stroke = if focused || pressed {
                ui.visuals().selection.stroke
            } else if selected && hover > 0. {
                Stroke::new(1., visuals.text_color().gamma_multiply(0.35 * hover))
            } else {
                Stroke::NONE
            };
            ui.painter().rect(
                response.rect,
                visuals.corner_radius,
                fill,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        visuals.text_color()
    }
}
