//! Review notes kept on this machine.
//!
//! A range note is a block between code lines. The list below is the same
//! notes, gathered in one place. Nothing here is uploaded.

use super::viewer::DRAFT_KEY;
use super::viewer::LineAttachment;
use crate::shell::Note;
use crate::shell::NoteDraft;

impl super::ReviewApp {
    pub(super) fn notes_window(&mut self, ctx: &egui::Context) {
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
                            ui.label(place_label(note));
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

pub(super) struct NoteUi<'a> {
    pub(super) notes: &'a mut Vec<Note>,
    pub(super) draft: &'a mut Option<NoteDraft>,
    pub(super) edit_id: &'a mut Option<egui::Id>,
    pub(super) draft_scroll: &'a mut bool,
    pub(super) draft_focus: &'a mut bool,
    pub(super) open_list: &'a mut bool,
}

pub(super) fn inline_attachments(
    path: &str,
    notes: &[Note],
    draft: Option<&NoteDraft>,
) -> Vec<LineAttachment> {
    let mut attachments = Vec::new();
    for (index, note) in notes.iter().enumerate() {
        if note.path != path {
            continue;
        }
        attachments.push(LineAttachment {
            side: note.side,
            end_line: note.end_line,
            file_level: note.file_level,
            base_lines: note.base_lines,
            order: u32::try_from(index).unwrap_or(u32::MAX - 1),
            key: u64::try_from(index).unwrap_or(0),
            editing: false,
            body_lines: note.body.lines().count(),
            has_address: !note.address.is_empty(),
            question: note.question,
        });
    }
    if let Some(draft) = draft.filter(|draft| draft.path == path) {
        attachments.push(LineAttachment {
            side: draft.side,
            end_line: draft.end_line,
            file_level: draft.file_level,
            base_lines: draft.base_lines,
            order: u32::MAX,
            key: DRAFT_KEY,
            editing: true,
            body_lines: draft.body.lines().count(),
            has_address: !draft.address.is_empty(),
            question: draft.question,
        });
    }
    attachments
}

pub(super) fn paint_inline_block(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    key: u64,
    state: &mut NoteUi<'_>,
) {
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let mut frame = egui::Frame::NONE;
        frame.fill = egui::Color32::from_rgb(22, 32, 48);
        frame.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(72, 120, 184));
        frame.inner_margin = egui::Margin::same(8);
        frame.corner_radius = egui::CornerRadius::same(4);
        frame.show(ui, |ui| {
            ui.set_width((rect.width() - 16.0).max(1.0));
            let inner_h = (rect.height() - 16.0).max(1.0);
            egui::ScrollArea::vertical()
                .id_salt(("inline-note", key))
                .max_height(inner_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if key == DRAFT_KEY {
                        paint_draft(ui, state);
                    } else {
                        paint_saved(ui, key, state);
                    }
                });
        });
    });
}

fn paint_draft(ui: &mut egui::Ui, state: &mut NoteUi<'_>) {
    let mut save = false;
    let mut cancel = false;
    if let Some(draft) = state.draft.as_mut() {
        ui.label(draft_place(draft));
        if !draft.address.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&draft.address)
                        .monospace()
                        .size(11.0)
                        .color(egui::Color32::from_gray(170)),
                )
                .wrap_mode(egui::TextWrapMode::Wrap),
            );
        }
        ui.checkbox(&mut draft.question, "Question")
            .on_hover_text("Stored on this machine. Not sent to a language model.");
        let edit = ui.add(
            egui::TextEdit::multiline(&mut draft.body)
                .desired_width(ui.available_width())
                .desired_rows(4)
                .hint_text("Stays on this machine"),
        );
        *state.edit_id = Some(edit.id);
        if *state.draft_focus {
            edit.request_focus();
            *state.draft_focus = false;
        }
        ui.label("This note is not uploaded.");
        ui.horizontal(|ui| {
            if ui.button("Save on this machine").clicked() {
                save = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
    }
    if save {
        if let Some(draft) = state.draft.take() {
            crate::shell::store_range_note(state.notes, &draft);
            *state.open_list = true;
        }
    } else if cancel {
        *state.draft = None;
        *state.draft_focus = false;
    }
}

fn paint_saved(ui: &mut egui::Ui, key: u64, state: &mut NoteUi<'_>) {
    let Some(index) = usize::try_from(key).ok() else {
        return;
    };
    let mut mark = false;
    if let Some(note) = state.notes.get(index) {
        ui.label(place_label(note));
        if !note.address.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&note.address)
                        .monospace()
                        .size(11.0)
                        .color(egui::Color32::from_gray(170)),
                )
                .wrap_mode(egui::TextWrapMode::Wrap),
            );
        }
        if note.question {
            ui.label("Question");
        }
        if !note.body.is_empty() {
            ui.label(&note.body);
        }
        if note.submitted {
            ui.label("Submitted on this machine");
        } else if ui.button("Mark submitted on this machine").clicked() {
            mark = true;
        }
    }
    if mark && let Some(note) = state.notes.get_mut(index) {
        crate::shell::mark_submitted_on_this_machine(note);
    }
}

fn place_label(note: &Note) -> String {
    if note.file_level {
        format!("{} · whole file", note.path)
    } else if note.start_line == note.end_line {
        format!("{} · line {}", note.path, note.start_line)
    } else {
        format!(
            "{} · lines {}-{}",
            note.path, note.start_line, note.end_line
        )
    }
}

fn draft_place(draft: &NoteDraft) -> String {
    if draft.file_level {
        format!("{} · whole file", draft.path)
    } else if draft.start_line == draft.end_line {
        format!("{} · line {}", draft.path, draft.start_line)
    } else {
        format!(
            "{} · lines {}-{}",
            draft.path, draft.start_line, draft.end_line
        )
    }
}
