//! Reuse egui's label selection without letting widgets move the diagram.
use egui::{Galley, Pos2, Response, Sense, Stroke, Ui, text_selection::LabelSelectionState};
use std::sync::Arc;

pub(super) fn label(
    ui: &Ui,
    canvas: &mut Response,
    key: impl egui::AsIdSalt,
    center: Pos2,
    galley: Arc<Galley>,
) {
    let pos = center - galley.rect.center().to_vec2();
    let rect = galley.rect.translate(pos.to_vec2());
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Use scene indices so scrolling past earlier labels preserves the selection.
    let sense = if ui.input(egui::InputState::has_touch_screen) {
        Sense::click()
    } else {
        Sense::click_and_drag()
    };
    let response = ui.interact(rect, canvas.id.with(key), sense - Sense::FOCUSABLE);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text())
    });
    LabelSelectionState::label_text_selection(
        ui,
        &response,
        pos,
        galley,
        ui.visuals().text_color(),
        Stroke::NONE,
    );
    // Keep the source context menu available over the text, too.
    *canvas |= response;
}

// egui's text cursors assume horizontal lines. Select a rotated axis title as
// one unit so a horizontal galley cannot intercept drags over adjacent ticks.
pub(super) fn rotated(
    ui: &Ui,
    canvas: &mut Response,
    index: usize,
    bounds: egui::Rect,
    text: &str,
) {
    let response = ui
        .interact(bounds, canvas.id.with(index), Sense::click_and_drag())
        .on_hover_and_drag_cursor(egui::CursorIcon::Text);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
    if response.clicked() || response.drag_started_by(egui::PointerButton::Primary) {
        response.request_focus();
    }
    if response.has_focus() {
        ui.painter()
            .rect_filled(bounds, 0., ui.visuals().selection.bg_fill);
        if ui.input(|i| i.events.contains(&egui::Event::Copy)) {
            ui.ctx().copy_text(text.to_owned());
        }
    }
    *canvas |= response;
}
