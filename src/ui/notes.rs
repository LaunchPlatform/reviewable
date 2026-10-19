//! Review notes kept on this machine.

impl super::ReviewApp {
    pub(super) fn notes_window(&mut self, ctx: &egui::Context) {
        let mut save = false;
        let mut cancel = false;
        let mut edit_id = None;
        if let Some(draft) = &mut self.draft {
            let place = if draft.file_level {
                "whole file".to_owned()
            } else if draft.start_line == draft.end_line {
                format!("line {}", draft.start_line)
            } else {
                format!("lines {}-{}", draft.start_line, draft.end_line)
            };
            egui::Window::new("Comment on this machine")
                .collapsible(false)
                .resizable(true)
                .default_width(380.0)
                .show(ctx, |ui| {
                    ui.label(format!("{} · {place}", draft.path));
                    if !draft.address.is_empty() {
                        ui.monospace(&draft.address);
                    }
                    ui.checkbox(&mut draft.question, "Question")
                        .on_hover_text("Stored on this machine. Not sent to a language model.");
                    let edit = ui.add(
                        egui::TextEdit::multiline(&mut draft.body)
                            .desired_width(340.0)
                            .desired_rows(4)
                            .hint_text("Stays on this machine"),
                    );
                    edit_id = Some(edit.id);
                    ui.label("This note is not uploaded.");
                    if ui.button("Save on this machine").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
        }
        self.note_edit_id = edit_id;
        if save {
            if let Some(draft) = self.draft.take() {
                crate::shell::store_range_note(
                    &mut self.notes,
                    &draft.path,
                    draft.start_line,
                    draft.end_line,
                    &draft.body,
                    draft.question,
                    draft.file_level,
                );
                if let Some(note) = self.notes.last_mut()
                    && !draft.address.is_empty()
                {
                    note.address = draft.address;
                }
                self.notes_open = true;
            }
        } else if cancel {
            self.draft = None;
        }
        if !self.notes_open {
            return;
        }
        let mut open = true;
        let mut submitted = Vec::new();
        egui::Window::new("Notes on this machine")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label("Nothing in this list is uploaded.");
                if self.notes.is_empty() {
                    ui.label("No notes yet.");
                    return;
                }
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (index, note) in self.notes.iter().enumerate() {
                            ui.separator();
                            let place = if note.file_level {
                                format!("{} · whole file", note.path)
                            } else if note.start_line == note.end_line {
                                format!("{} · line {}", note.path, note.start_line)
                            } else {
                                format!(
                                    "{} · lines {}-{}",
                                    note.path, note.start_line, note.end_line
                                )
                            };
                            ui.label(place);
                            if !note.address.is_empty() {
                                ui.monospace(&note.address);
                            }
                            if note.question {
                                ui.label("Question");
                            }
                            if !note.body.is_empty() {
                                ui.label(&note.body);
                            }
                            ui.push_id(index, |ui| {
                                if note.submitted {
                                    ui.label("Submitted on this machine");
                                } else if ui.button("Mark submitted on this machine").clicked() {
                                    submitted.push(index);
                                }
                            });
                        }
                    });
            });
        for index in submitted {
            if let Some(note) = self.notes.get_mut(index) {
                crate::shell::mark_submitted_on_this_machine(note);
            }
        }
        if !open {
            self.notes_open = false;
        }
    }
}
