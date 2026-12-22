//! Retain the settled label selection across a secondary press. egui clears
//! its selection when the popup takes focus. Only the open preview owns text.
use egui::{OutputCommand, Ui};
use std::sync::{Arc, OnceLock, Weak};

#[derive(Default)]
pub(in crate::ui::pulls) struct Selection(Arc<OnceLock<String>>);

#[derive(Default)]
struct Capture(Weak<OnceLock<String>>);

impl egui::Plugin for Capture {
    fn debug_name(&self) -> &'static str {
        "Markdown selection"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        if ui.input(|i| i.pointer.primary_pressed()) {
            self.0 = Weak::new();
        }
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if let Some(selection) = self.0.upgrade() {
            for command in &output.platform_output.commands {
                if let OutputCommand::TextSelectionSettled(text) = command {
                    let _ = selection.set(text.clone());
                    self.0 = Weak::new();
                    break;
                }
            }
        }
    }
}

impl Selection {
    pub(super) fn copy_item(&self, ui: &mut Ui) {
        let selected = self.0.get();
        if ui
            .add_enabled(selected.is_some(), egui::Button::new("Copy"))
            .clicked()
            && let Some(text) = selected
        {
            ui.ctx().copy_text(text.clone());
            ui.close();
        }
    }

    pub(in crate::ui::pulls) fn menu(&mut self, ui: &mut Ui, rect: egui::Rect, source: &str) {
        let area = ui.interact(rect, ui.auto_id_with("document-menu"), egui::Sense::hover());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *self = Self::default();
        }
        if ui.input(|i| i.pointer.primary_pressed()) && !egui::Popup::is_any_open(ui.ctx()) {
            *self = Self::default();
            if area.container_contains_pointer() {
                ui.ctx().plugin_or_default::<Capture>().lock().0 = Arc::downgrade(&self.0);
            }
        }
        // A diagram or a code block gets first choice of its own menu.
        if egui::Popup::is_any_open(ui.ctx()) && !area.context_menu_opened() {
            return;
        }
        area.container_context_menu(|ui| {
            self.copy_item(ui);
            if ui.button("Copy Markdown source").clicked() {
                ui.ctx().copy_text(source.to_owned());
                ui.close();
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Shape, pos2};

    #[test]
    fn selection_survives_opening_the_menu_and_blank_space_offers_source() {
        let ctx = egui::Context::default();
        let mut selection = Selection::default();
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(500., 400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let rect = ui.max_rect();
                    ui.add(egui::Label::new("Selected words").selectable(true));
                    selection.menu(ui, rect, "**Selected words**");
                },
            );
            out.textures_delta.clear();
            out
        };
        let position = |output: &egui::FullOutput, label: &str| {
            let shape = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            shape.galley.rect.translate(shape.pos.to_vec2())
        };
        let button = |pos, button, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = |pos, key| {
            vec![
                Event::PointerMoved(pos),
                button(pos, key, true),
                button(pos, key, false),
            ]
        };
        let line = position(&frame(vec![]), "Selected words");
        let start = line.left_center() + egui::vec2(1., 0.);
        let end = line.right_center() - egui::vec2(1., 0.);
        frame(vec![
            Event::PointerMoved(start),
            button(start, PointerButton::Primary, true),
        ]);
        frame(vec![Event::PointerMoved(end)]);
        frame(vec![button(end, PointerButton::Primary, false)]);
        frame(vec![]);
        for (pos, action, expected) in [
            (line.center(), "Copy", "Selected words"),
            (
                pos2(180., 180.),
                "Copy Markdown source",
                "**Selected words**",
            ),
        ] {
            frame(vec![Event::PointerMoved(pos)]);
            frame(click(pos, PointerButton::Secondary));
            frame(vec![]);
            let item = position(&frame(vec![]), action);
            let out = frame(click(item.center(), PointerButton::Primary));
            assert!(
                out.platform_output
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd,OutputCommand::CopyText(text) if text == expected)),
                "{action} did not copy {expected}"
            );
        }
    }
}
