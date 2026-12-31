use super::{Align, HoverActions, Layout, ScrollArea, Ui, action_label, kit};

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
                            let response = ui.add(
                                egui::TextEdit::multiline(value)
                                    .id_salt(("queued-edit", id))
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY),
                            );
                            ui.horizontal(|ui| {
                                let valid = !value.trim().is_empty()
                                    && value.len() <= super::super::live::MAX;
                                if ui.add_enabled(valid, kit::button("Save")).clicked() {
                                    action = Some(QueueAction::Save(id));
                                }
                                if ui.add(kit::button("Discard edit")).clicked()
                                    || response.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    action = Some(QueueAction::Discard(id));
                                }
                            });
                        } else {
                            ui.horizontal(|ui| {
                                let actions = HoverActions::for_card(ui);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if actions
                                        .show(ui, |ui| {
                                            kit::compact_icon_button(
                                                ui,
                                                "x",
                                                "×",
                                                "Cancel question",
                                            )
                                        })
                                        .clicked()
                                    {
                                        action = Some(QueueAction::Cancel(id));
                                    }
                                    if actions
                                        .show(ui, |ui| {
                                            kit::compact_icon_button(
                                                ui,
                                                "pencil-simple",
                                                "✎",
                                                "Edit question",
                                            )
                                        })
                                        .clicked()
                                    {
                                        action = Some(QueueAction::Edit(id));
                                    }
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                question.lines().next().unwrap_or_default(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(question);
                                    });
                                });
                            });
                        }
                    });
                }
            });
    });
    action
}
