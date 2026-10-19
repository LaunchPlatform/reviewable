//! Review notes kept on this machine.
//!
//! A range note is a block between code lines. The list below is the same
//! notes, gathered in one place. Nothing here is uploaded.

use super::viewer::DRAFT_KEY;
use super::viewer::LineAttachment;
use super::viewer::note_text_rows;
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
            body_lines: note_text_rows(&note.body),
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
            body_lines: note_text_rows(&draft.body),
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
) -> f32 {
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return 0.0;
    }
    let mut used = 0.0;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let mut frame = egui::Frame::NONE;
        frame.fill = egui::Color32::from_rgb(22, 32, 48);
        frame.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(72, 120, 184));
        frame.inner_margin = egui::Margin::same(8);
        frame.corner_radius = egui::CornerRadius::same(4);
        let response = frame.show(ui, |ui| {
            ui.set_width((rect.width() - 16.0).max(1.0));
            ui.spacing_mut().item_spacing.y = 4.0;
            if key == DRAFT_KEY {
                paint_draft(ui, state);
            } else {
                paint_saved(ui, key, state);
            }
        });
        used = response.response.rect.height();
    });
    used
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
        let rows = note_text_rows(&draft.body).max(1);
        let edit = ui.add(
            egui::TextEdit::multiline(&mut draft.body)
                .desired_width(ui.available_width())
                .desired_rows(rows)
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

#[cfg(test)]
mod tests {
    use super::NoteUi;
    use super::inline_attachments;
    use super::paint_inline_block;
    use crate::shell::Note;
    use crate::shell::NoteDraft;
    use crate::ui::viewer::DRAFT_KEY;
    use crate::ui::viewer::review_block_height;

    fn saved(body: &str) -> Note {
        Note {
            path: "src/ui/notes.rs".into(),
            start_line: 29,
            end_line: 31,
            body: body.into(),
            question: false,
            file_level: false,
            submitted: false,
            address: "reviewable://worktree/src/ui/notes.rs#L29-31".into(),
            side: 0,
            base_lines: false,
        }
    }

    fn measure_once(slot: f32, draw: impl FnOnce(&mut egui::Ui, egui::Rect) -> f32) -> f32 {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        let mut height = 0.0;
        let mut draw = Some(draw);
        let output = ctx.run_ui(input, |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(720.0, slot));
            if let Some(draw) = draw.take() {
                height = draw(ui, rect);
            }
        });
        output.drop_without_applying_deltas();
        height
    }

    #[test]
    fn a_one_line_note_reserves_about_what_it_paints() {
        let note = saved("");
        let attachment = inline_attachments("src/ui/notes.rs", std::slice::from_ref(&note), None);
        let reserved = review_block_height(&attachment[0]);
        let mut notes = vec![note];
        let mut draft = None;
        let mut edit_id = None;
        let mut draft_scroll = false;
        let mut draft_focus = false;
        let mut open_list = false;
        // The slot is much taller than a note. Filling it would be the old hole.
        let painted = measure_once(400.0, |ui, rect| {
            let mut state = NoteUi {
                notes: &mut notes,
                draft: &mut draft,
                edit_id: &mut edit_id,
                draft_scroll: &mut draft_scroll,
                draft_focus: &mut draft_focus,
                open_list: &mut open_list,
            };
            paint_inline_block(ui, rect, 0, &mut state)
        });
        let slot = reserved - 4.0;
        assert!(
            slot + 1.0 >= painted,
            "the slot {slot} clips widgets that need {painted}"
        );
        assert!(
            slot - painted < 8.0,
            "the slot {slot} is taller than the widgets {painted}"
        );
        assert!(
            reserved < 120.0,
            "a note with a header and a button reserved {reserved}"
        );
    }

    #[test]
    fn an_empty_draft_does_not_reserve_a_window() {
        let draft = NoteDraft::from_lines("src/ui/notes.rs", 38, 38, 0, false);
        let attachment = inline_attachments("src/ui/notes.rs", &[], Some(&draft));
        let reserved = review_block_height(&attachment[0]);
        let mut notes = Vec::new();
        let mut draft_slot = Some(draft);
        let mut edit_id = None;
        let mut draft_scroll = false;
        let mut draft_focus = false;
        let mut open_list = false;
        let painted = measure_once(400.0, |ui, rect| {
            let mut state = NoteUi {
                notes: &mut notes,
                draft: &mut draft_slot,
                edit_id: &mut edit_id,
                draft_scroll: &mut draft_scroll,
                draft_focus: &mut draft_focus,
                open_list: &mut open_list,
            };
            paint_inline_block(ui, rect, DRAFT_KEY, &mut state)
        });
        let slot = reserved - 4.0;
        assert!(
            slot + 1.0 >= painted,
            "the slot {slot} clips the draft that needs {painted}"
        );
        assert!(
            slot - painted < 8.0,
            "the slot {slot} is taller than the draft widgets {painted}"
        );
        assert!(
            reserved < 200.0,
            "an empty draft reserved {reserved}, which is a hole under the buttons"
        );
    }

    #[test]
    fn a_longer_body_grows_the_block_by_about_those_lines() {
        let short = saved("rewrite this");
        let long = saved("one\ntwo\nthree\nfour\nfive\nsix");
        let short_h =
            review_block_height(&inline_attachments("src/ui/notes.rs", &[short], None)[0]);
        let long_h = review_block_height(&inline_attachments("src/ui/notes.rs", &[long], None)[0]);
        let extra = long_h - short_h;
        assert!(
            (70.0..140.0).contains(&extra),
            "five extra lines changed the block by {extra}, short {short_h} long {long_h}"
        );
    }
}
