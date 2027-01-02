use super::{Align, HoverActions, Layout, ScrollArea, Ui, action_label, kit};
use crate::ui::inline_annotations::thread;

#[derive(Clone, Copy)]
pub(in crate::ui) enum QueueAction {
    Edit(u64),
    Save(u64),
    Discard(u64),
    Cancel(u64),
}

pub(in crate::ui) struct Row<'a> {
    pub id: u64,
    pub question: &'a str,
    pub edit: &'a mut Option<String>,
}

pub(in crate::ui) fn queued<'a>(
    ui: &mut Ui,
    rows: impl ExactSizeIterator<Item = Row<'a>>,
) -> Option<QueueAction> {
    let count = rows.len();
    let mut action = None;
    if count == 0 {
        // Reserve the vertical scope so the composer keeps its ID.
        ui.skip_ahead_auto_ids(1);
        return None;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        ui.label(action_label(
            ui,
            "clock",
            &format!("Queued ({count})"),
            ui.visuals().weak_text_color(),
        ));
        ScrollArea::vertical()
            .id_salt("queued")
            .max_height(130.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for Row { id, question, edit } in rows {
                    ui.push_id(id, |ui| {
                        if let Some(value) = edit {
                            action = editor(ui, id, value).or(action);
                        } else {
                            super::question_block(ui, question, |ui| {
                                let actions = HoverActions::for_card(ui);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), kit::COMPACT_SIZE),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        action = controls(ui, actions, id).or(action);
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                let first =
                                                    question.lines().next().unwrap_or_default();
                                                ui.add(super::question_label(ui, first).truncate())
                                                    .on_hover_text(question);
                                            },
                                        );
                                    },
                                );
                            });
                        }
                    });
                }
            });
    });
    action
}

fn editor(ui: &mut Ui, id: u64, value: &mut String) -> Option<QueueAction> {
    let mut action = None;
    let response = ui.add(
        egui::TextEdit::multiline(value)
            .id_salt(("queued-edit", id))
            .return_key(thread::AI_NEWLINE)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    let shortcut = thread::ask_shortcut(ui, &response);
    ui.horizontal(|ui| {
        let valid = !value.trim().is_empty() && value.len() <= super::super::live::MAX;
        if ui.add_enabled(valid, kit::button("Save")).clicked() || (valid && shortcut) {
            action = Some(QueueAction::Save(id));
        }
        if ui.add(kit::button("Discard edit")).clicked()
            || response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            action = Some(QueueAction::Discard(id));
        }
    });
    action
}

fn controls(ui: &mut Ui, actions: HoverActions, id: u64) -> Option<QueueAction> {
    // Chat right-aligns the group. Keep visual and keyboard order the same in both hosts.
    let width = 2. * kit::COMPACT_SIZE + ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(
        egui::vec2(width, kit::COMPACT_SIZE),
        Layout::left_to_right(Align::Center),
        |ui| {
            let edit = actions.show(ui, |ui| {
                kit::compact_icon_button(ui, "pencil-simple", "✎", "Edit question")
            });
            let delete = actions.show(ui, |ui| {
                kit::compact_icon_button(ui, "trash", "×", "Delete queued question")
            });
            if edit.clicked() {
                Some(QueueAction::Edit(id))
            } else if delete.clicked() {
                Some(QueueAction::Cancel(id))
            } else {
                None
            }
        },
    )
    .inner
}

impl Row<'_> {
    pub(in crate::ui::ai) fn inline(self, ui: &mut Ui) -> Option<QueueAction> {
        if let Some(value) = self.edit {
            return editor(ui, self.id, value);
        }
        let actions = HoverActions::for_card(ui);
        super::user_question(ui, self.question);
        ui.horizontal(|ui| {
            ui.weak("Queued");
            controls(ui, actions, self.id)
        })
        .inner
    }
}
