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
