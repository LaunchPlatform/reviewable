//! Select a range within a diagram label without moving the diagram.
use egui::{
    Galley, Id, PointerButton, Pos2, Rect, Response, Sense, Ui,
    text_selection::{CCursorRange, TextCursorState, visuals::paint_text_selection},
};
use std::sync::Arc;

// egui's global label selection resets on a secondary press. Keep the cursor
// on the diagram so the menu and keyboard use the same range.
#[derive(Clone)]
struct Selection {
    label: Id,
    cursor: TextCursorState,
    job: Arc<egui::text::LayoutJob>,
    pass: u64,
}

pub(super) fn copy_item(ui: &mut Ui, canvas: &Response) {
    let Some(selection) = ui.data(|data| data.get_temp::<Selection>(canvas.id)) else {
        return;
    };
    if selection.pass == ui.ctx().cumulative_pass_nr()
        && let Some(range) = selection.cursor.char_range()
        && !range.is_empty()
    {
        let text = range.slice_str(&selection.job.text);
        if crate::ui::kit::menu_button(ui, "copy", "Copy").clicked() {
            ui.ctx().copy_text(text.to_owned());
            ui.close();
        }
        crate::ui::context::quotes::menu(ui, text, diagram_origin(canvas));
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Horizontal(Pos2),
    Vertical { origin: f32, scale: f32 },
}

fn interact(
    ui: &Ui,
    canvas: &mut Response,
    key: impl egui::AsIdSalt,
    rect: Rect,
    galley: &Galley,
    axis: Axis,
) -> Option<CCursorRange> {
    let sense = if ui.input(egui::InputState::has_touch_screen) {
        Sense::click()
    } else {
        Sense::click_and_drag()
    };
    let response = ui
        .interact(rect, canvas.id.with(key), sense - Sense::FOCUSABLE)
        .on_hover_and_drag_cursor(egui::CursorIcon::Text);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text())
    });
    *canvas |= response.clone();
    let pass = ui.ctx().cumulative_pass_nr();
    let active = ui
        .data(|data| data.get_temp::<Selection>(canvas.id))
        .filter(|s| s.label == response.id && s.pass + 1 >= pass);
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    let start = pressed && response.hovered();
    if active.is_none() && !start && !response.clicked() {
        return None;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape))
        || (pressed && !start && !canvas.context_menu_opened())
        || (ui.input(|i| i.pointer.secondary_pressed()) && !canvas.container_contains_pointer())
    {
        ui.data_mut(|data| data.remove::<Selection>(canvas.id));
        return None;
    }

    let mut cursor = active.map(|s| s.cursor).unwrap_or_default();
    let drag = response.dragged_by(PointerButton::Primary)
        || response.drag_stopped_by(PointerButton::Primary);
    if response.clicked() && matches!(axis, Axis::Vertical { .. }) && !response.double_clicked() {
        cursor.set_char_range(Some(CCursorRange::select_all(galley)));
    } else if (start || drag || response.double_clicked() || response.triple_clicked())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let local = match axis {
            Axis::Horizontal(origin) => pos - origin,
            Axis::Vertical { origin, scale } => {
                egui::vec2((pos.y - origin) / scale, galley.rect.center().y)
            }
        };
        cursor.pointer_interaction(ui, &response, galley.cursor_from_pos(local), galley, drag);
    }
    let mut range = cursor.range(galley)?;
    let os = ui.ctx().os();
    ui.input(|i| {
        for event in &i.events {
            if range.on_event(os, event, galley, response.id) {
                cursor.set_char_range(Some(range));
            }
        }
    });
    ui.data_mut(|data| {
        data.insert_temp(
            canvas.id,
            Selection {
                label: response.id,
                cursor,
                job: Arc::clone(&galley.job),
                pass,
            },
        )
    });
    if range.is_empty() {
        return None;
    }
    if ui.input(|i| i.events.contains(&egui::Event::Copy)) {
        ui.ctx()
            .copy_text(range.slice_str(galley.text()).to_owned());
    }
    Some(range)
}

pub(super) fn label(
    ui: &Ui,
    canvas: &mut Response,
    key: impl egui::AsIdSalt,
    center: Pos2,
    mut galley: Arc<Galley>,
) {
    let pos = center - galley.rect.center().to_vec2();
    let rect = galley.rect.translate(pos.to_vec2());
    if !ui.is_rect_visible(rect) {
        return;
    }
    if let Some(range) = interact(ui, canvas, key, rect, &galley, Axis::Horizontal(pos)) {
        paint_text_selection(&mut galley, ui.visuals(), &range, None);
    }
    ui.painter().galley(pos, galley, ui.visuals().text_color());
}

pub(super) fn vertical(
    ui: &Ui,
    canvas: &mut Response,
    index: usize,
    bounds: Rect,
    galley: &Galley,
    direction: f32,
) {
    // Project the pointer onto the SVG's transformed x axis. Use the inverse
    // mapping for the highlight, including when the origin is at the bottom.
    if galley.size().x <= 0. || bounds.height() <= 0. {
        return;
    }
    let scale = direction * bounds.height() / galley.size().x;
    let origin = bounds.center().y - galley.rect.center().x * scale;
    let axis = Axis::Vertical { origin, scale };
    if let Some(range) = interact(ui, canvas, index, bounds, galley, axis) {
        let [a, b] = range
            .sorted_cursors()
            .map(|c| origin + galley.pos_from_cursor(c).center().x * scale);
        let highlight =
            Rect::from_two_pos(egui::pos2(bounds.left(), a), egui::pos2(bounds.right(), b));
        ui.painter()
            .rect_filled(highlight, 0., ui.visuals().selection.bg_fill);
    }
}

fn diagram_origin(canvas: &Response) -> crate::ui::context::quotes::Origin {
    crate::ui::context::quotes::Origin::at(&canvas.ctx, canvas)
}

#[test]
fn diagram_quote_belongs_to_the_panel_that_painted_it() {
    use crate::ui::context::quotes::{Origin, page_bounds};
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let canvas = ui.label("Diagram");
        page_bounds(ui, canvas.rect, None);
        assert!(matches!(diagram_origin(&canvas), Origin::Page));
        page_bounds(ui, canvas.rect.translate(egui::vec2(-200., 0.)), None);
        assert!(matches!(diagram_origin(&canvas), Origin::ContextPanel));
    })
    .drop_without_applying_deltas();
}
