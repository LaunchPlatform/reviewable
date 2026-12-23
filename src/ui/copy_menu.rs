//! Fallback context menu for egui labels and text fields.
use egui::{Context, Id, OutputCommand, Popup, Ui, text_selection::LabelSelectionState};
use std::sync::Arc;

#[derive(Default)]
struct Selection {
    owners: Vec<Id>,
    restore: Option<Highlight>,
    text: Option<Arc<str>>,
}

enum Highlight {
    Labels(LabelSelectionState),
    Editor(Id, egui::text_selection::TextCursorState),
}

fn menu_id() -> Id {
    Id::unique("selected-text-menu")
}

impl egui::Plugin for Selection {
    fn debug_name(&self) -> &'static str {
        "Selected text"
    }

    // egui places a caret on any button press. Save just the selection
    // state so the view still receives normal secondary clicks.
    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if self.text.is_some()
            && ctx.input(|i| i.pointer.secondary_pressed())
            && let Some(id) = ctx.interaction_snapshot(|i| {
                self.owners
                    .iter()
                    .copied()
                    .find(|id| i.contains_pointer.contains(id))
            })
        {
            self.restore = Some(match egui::TextEdit::load_state(ctx, id) {
                Some(state) => Highlight::Editor(id, state.cursor),
                None => Highlight::Labels(ctx.plugin::<LabelSelectionState>().lock().clone()),
            });
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if let Some(highlight) = self.restore.take() {
            match highlight {
                Highlight::Labels(labels) => *ctx.plugin::<LabelSelectionState>().lock() = labels,
                Highlight::Editor(id, cursor) => {
                    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
                        state.cursor = cursor;
                        state.store(ctx, id);
                    }
                }
            }
            ctx.request_discard("Keep selected text highlighted on secondary press");
        }
        // A secondary press can collapse the selection before the click is
        // delivered. Freeze the last settled text through the menu click.
        if Popup::is_id_open(ctx, menu_id())
            || ctx.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released())
        {
            return;
        }
        if ctx.input(|i| i.pointer.primary_pressed() || i.key_pressed(egui::Key::Escape)) {
            *self = Self::default();
        }

        let editor = ctx.memory(egui::Memory::focused).filter(|&id| {
            egui::TextEdit::load_state(ctx, id)
                .and_then(|s| s.cursor.char_range())
                .is_some_and(|r| !r.is_empty())
        });
        if let Some(id) = editor {
            if self.owners != [id] {
                self.owners = vec![id];
                self.text = None;
            }
        } else if ctx.plugin::<LabelSelectionState>().lock().has_selection() {
            self.track_labels(ctx);
        } else {
            *self = Self::default();
        }

        // egui assembles multi-label selections and excludes password fields.
        if !self.owners.is_empty()
            && let Some(text) = ctx.output(|o| {
                o.commands.iter().find_map(|cmd| match cmd {
                    OutputCommand::TextSelectionSettled(text) => Some(Arc::from(text.as_str())),
                    _ => None,
                })
            })
        {
            self.text = Some(text);
        }
    }
}

impl Selection {
    fn track_labels(&mut self, ctx: &Context) {
        // A single click creates an empty caret, for which egui reports the
        // entire label. Only accept gestures that can select a range.
        if let Some(id) = ctx.dragged_id().or_else(|| ctx.drag_stopped_id()) {
            if self.owners.is_empty() {
                self.owners.push(id);
            }
            // A drag can cross several selectable labels. The drag target
            // remains the first widget, even on release over another one.
            let hits = ctx.interaction_snapshot(|i| i.contains_pointer.clone());
            for hit in hits {
                if !self.owners.contains(&hit)
                    && ctx.read_response(hit).is_some_and(|r| {
                        r.sense.senses_drag() && r.sense.senses_click() && !r.sense.is_focusable()
                    })
                {
                    self.owners.push(hit);
                }
            }
        } else if let Some(id) = ctx.interaction_snapshot(|i| i.clicked)
            && let Some(r) = ctx.read_response(id)
            && (r.double_clicked() || r.triple_clicked() || ctx.input(|i| i.modifiers.shift))
        {
            self.owners.push(id);
        }
    }
}

/// Call after the view so specialized menus get first choice.
pub(super) fn show(ctx: &Context) {
    let selection = ctx.plugin_or_default::<Selection>();
    let open = Popup::is_id_open(ctx, menu_id());
    if !open && (!ctx.input(|i| i.pointer.secondary_clicked()) || Popup::is_any_open(ctx)) {
        return;
    }
    let (response, text) = {
        let state = selection.lock();
        let response = state
            .owners
            .iter()
            .filter_map(|&id| ctx.read_response(id))
            .find(|r| open || r.secondary_clicked());
        (response, state.text.clone())
    };
    let (Some(response), Some(text)) = (response, text) else {
        Popup::close_id(ctx, menu_id());
        return;
    };
    Popup::context_menu(&response).id(menu_id()).show(|ui| {
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, FullOutput, OutputCommand, PointerButton, Pos2, Rect, Shape};

    fn text_rect(out: &FullOutput, text: &str) -> Option<Rect> {
        out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
    }

    fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn fixture(ctx: &Context) -> impl FnMut(Vec<Event>) -> FullOutput {
        let mut draft = "Edit résumé here".to_owned();
        let mut password = "private".to_owned();
        let mut time = 0.;
        move |events| {
            time += if events.is_empty() { 0.5 } else { 0.02 };
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 400.))),
                    ..Default::default()
                },
                |ui| {
                    ui.label("First résumé here");
                    ui.text_edit_singleline(&mut draft);
                    ui.label("First");
                    ui.label("Second");
                    ui.label("Custom").context_menu(|ui| {
                        ui.label("Existing menu");
                    });
                    ui.add(egui::TextEdit::singleline(&mut password).password(true));
                    super::show(ui.ctx());
                },
            );
            out.textures_delta.clear();
            out
        }
    }

    fn click(
        frame: &mut impl FnMut(Vec<Event>) -> FullOutput,
        pos: Pos2,
        key: PointerButton,
    ) -> FullOutput {
        frame(vec![Event::PointerMoved(pos), button(pos, key, true)]);
        frame(vec![button(pos, key, false)])
    }

    fn copy(frame: &mut impl FnMut(Vec<Event>) -> FullOutput, opened: &FullOutput, expected: &str) {
        let item = text_rect(opened, "Copy")
            .expect("missing Copy menu")
            .center();
        let out = click(frame, item, PointerButton::Primary);
        assert!(
            out.platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(text) if text == expected)),
            "expected {expected}, got {:?}",
            out.platform_output.commands
        );
    }

    #[test]
    fn copy_selected_word_from_label_and_editor() {
        for target in ["First résumé here", "Edit résumé here"] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let pos = text_rect(&frame(vec![]), target).expect("text").center();
            for _ in 0..2 {
                click(&mut frame, pos, PointerButton::Primary);
            }
            // Wait past the triple-click interval before opening the menu.
            frame(vec![]);
            click(&mut frame, pos, PointerButton::Secondary);
            let opened = frame(vec![]);
            let color = ctx.global_style().visuals.selection.bg_fill;
            assert!(
                opened.shapes.iter().any(|s| matches!(&s.shape,
                    Shape::Text(t) if t.galley.text() == target &&
                    t.galley.rows[0].visuals.mesh.vertices.iter().any(|v| v.color == color)
                )),
                "lost highlight for {target}"
            );
            copy(&mut frame, &opened, "résumé");
        }
    }

    #[test]
    fn drag_across_labels_copies_both_from_the_last_label() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let initial = frame(vec![]);
        let start = text_rect(&initial, "First")
            .expect("fixture label")
            .left_center()
            + egui::vec2(1., 0.);
        let line = text_rect(&initial, "Second").expect("fixture label");
        let end = line.right_center() - egui::vec2(1., 0.);
        frame(vec![
            Event::PointerMoved(start),
            button(start, PointerButton::Primary, true),
        ]);
        frame(vec![Event::PointerMoved(end)]);
        frame(vec![button(end, PointerButton::Primary, false)]);
        frame(vec![]);
        click(&mut frame, line.center(), PointerButton::Secondary);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "First\nSecond");
    }

    #[test]
    fn specialized_menu_takes_priority() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "Custom")
            .expect("fixture label")
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        let opened = frame(vec![]);
        assert!(text_rect(&opened, "Existing menu").is_some());
        assert!(text_rect(&opened, "Copy").is_none());
    }

    #[test]
    fn masked_field_and_unrelated_label_do_not_offer_copy() {
        let mask = egui::epaint::text::PASSWORD_REPLACEMENT_CHAR
            .to_string()
            .repeat(7);
        for target in ["Second", mask.as_str()] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let out = frame(vec![]);
            let pos = text_rect(&out, target).expect("fixture text").center();
            let select = if target == "Second" {
                text_rect(&out, "First").expect("first label").center()
            } else {
                pos
            };
            for _ in 0..2 {
                click(&mut frame, select, PointerButton::Primary);
            }
            frame(vec![]);
            click(&mut frame, pos, PointerButton::Secondary);
            assert!(text_rect(&frame(vec![]), "Copy").is_none());
        }
    }
}
