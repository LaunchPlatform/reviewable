//! Native controls with fixed hit targets.
use super::{Story, StoryState};
use crate::ui::kit;
use egui::{CursorIcon, Ui, vec2};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Controls",
            group: "Buttons",
            tags: &["hover", "keyboard", "icons"],
            name: "Text, icons and disabled actions",
            make: || Box::new(Buttons(0)),
        },
        Story {
            folder: "Components/Controls",
            group: "Resize handle",
            tags: &["drag", "layout"],
            name: "Resize adjacent panes",
            make: || Box::new(Resize(0.5)),
        },
    ]
}

struct Buttons(u32);
impl StoryState for Buttons {
    fn ui(&mut self, ui: &mut Ui) {
        ui.label("Hover, hold or tab to an action. Enter or Space activates it.");
        ui.add_space(10.);
        ui.horizontal_wrapped(|ui| {
            for response in [
                ui.add(kit::button("Refresh")),
                kit::menu_button(ui, "arrow-clockwise", "Refresh"),
                kit::icon_button(ui, "arrow-clockwise", "Refresh"),
                kit::compact_icon_button(ui, "arrow-clockwise", "↻", "Refresh"),
                ui.add_enabled(false, kit::button("Unavailable")),
            ] {
                if response.clicked() {
                    self.0 += 1;
                }
            }
        });
        ui.weak(format!("Refreshes · {}", self.0));
    }
}

struct Resize(f32);
impl StoryState for Resize {
    fn ui(&mut self, ui: &mut Ui) {
        ui.label("Drag the divider to resize the panes.");
        ui.add_space(8.);
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 180.), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 6., ui.visuals().faint_bg_color);
        let divider = egui::Rect::from_center_size(
            egui::pos2(rect.left() + rect.width() * self.0, rect.center().y),
            vec2(8., rect.height()),
        );
        ui.painter().vline(
            divider.center().x,
            rect.y_range(),
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        if let Some(pointer) = kit::drag_handle(ui, "resize", divider, CursorIcon::ResizeHorizontal)
        {
            self.0 = ((pointer.x - rect.left()) / rect.width().max(1.)).clamp(0.1, 0.9);
        }
    }
}
