//! Notes stories: the list window and inline note blocks in the height the code view reserves.

use super::Story;
use super::StoryState;
use crate::shell::Note;
use crate::shell::NoteDraft;
use crate::ui::fixtures;
use crate::ui::notes::NoteUi;
use crate::ui::notes::NotesEvent;

const GROUP: &str = "Notes";
const PATH: &str = "src/ui/notes.rs";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Notes window",
            make: || Box::new(Window::new(sample_notes())),
        },
        Story {
            group: GROUP,
            name: "Empty notes window",
            make: || Box::new(Window::new(Vec::new())),
        },
        Story {
            group: GROUP,
            name: "Inline saved notes",
            make: || Box::new(Inline::new(sample_notes(), None)),
        },
        Story {
            group: GROUP,
            name: "Mode tabs",
            make: || Box::new(Modes),
        },
        Story {
            group: GROUP,
            name: "Inline draft",
            make: || {
                let draft = NoteDraft {
                    body: "Should this keep the old order?".to_owned(),
                    ..NoteDraft::from_lines(PATH, 40, 44, 0, crate::shell::LineOrigin::Review)
                };
                Box::new(Inline::new(Vec::new(), Some(draft)))
            },
        },
    ]
}

fn sample_notes() -> Vec<Note> {
    let mut question = fixtures::note(PATH, 12, 12, "Why is the draft key the max u64?");
    question.mode = crate::shell::ComposerMode::AskQuestion;
    question.question = true;
    let mut submitted = fixtures::note(PATH, 80, 96, "Split this into a component.");
    submitted.submitted = true;
    vec![
        fixtures::note(PATH, 29, 31, "Rename to inline_attachments_for."),
        question,
        submitted,
    ]
}

struct Modes;

impl StoryState for Modes {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Every tab meets the field. The send icon stores the note. Enter adds a line. Ctrl+Enter or Cmd+Enter stores it too.",
        );
        for (index, (mode, body)) in [
            (crate::shell::ComposerMode::AskQuestion, ""),
            (
                crate::shell::ComposerMode::WaitWhat,
                "Rewrite this so the lock is not held across the await.",
            ),
            (
                crate::shell::ComposerMode::Comment,
                "Name this after the range it covers.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new("    let selection = lines;\n    publish(selection);")
                    .monospace()
                    .weak(),
            );
            let mut draft = crate::shell::NoteDraft {
                body: body.to_owned(),
                ..crate::shell::NoteDraft::from_lines(
                    PATH,
                    40,
                    44,
                    0,
                    crate::shell::LineOrigin::Review,
                )
            };
            draft.set_mode(mode);
            ui.push_id((index, mode.label()), |ui| {
                paint_one(ui, &mut Vec::new(), &mut Some(draft));
            });
        }
    }
}

fn paint_one(
    ui: &mut egui::Ui,
    notes: &mut Vec<Note>,
    draft: &mut Option<crate::shell::NoteDraft>,
) {
    let blocks = crate::ui::notes::inline_attachments(PATH, notes, draft.as_ref());
    for block in blocks {
        let height = crate::ui::viewer::review_block_height(&block) - 4.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(640.0, height), egui::Sense::hover());
        let mut edit_id = None;
        let mut draft_scroll = false;
        let mut draft_focus = false;
        let mut open_list = false;
        let mut state = NoteUi {
            notes,
            draft,
            edit_id: &mut edit_id,
            draft_scroll: &mut draft_scroll,
            draft_focus: &mut draft_focus,
            open_list: &mut open_list,
        };
        ui.push_id(block.key, |ui| {
            crate::ui::notes::paint_inline_block(ui, rect, block.key, &mut state);
        });
    }
}

struct Window {
    notes: Vec<Note>,
    open: bool,
}

impl Window {
    fn new(notes: Vec<Note>) -> Self {
        Self { notes, open: true }
    }
}

impl StoryState for Window {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if !self.open {
            if ui.button("Show notes").clicked() {
                self.open = true;
            }
            return;
        }
        for event in crate::ui::notes::notes_window(ui, &self.notes) {
            match event {
                NotesEvent::MarkSubmitted(index) => {
                    if let Some(note) = self.notes.get_mut(index) {
                        crate::shell::mark_submitted_on_this_machine(note);
                    }
                }
                NotesEvent::Close => self.open = false,
            }
        }
    }
}

struct Inline {
    notes: Vec<Note>,
    draft: Option<NoteDraft>,
    edit_id: Option<egui::Id>,
    draft_scroll: bool,
    draft_focus: bool,
    open_list: bool,
}

impl Inline {
    fn new(notes: Vec<Note>, draft: Option<NoteDraft>) -> Self {
        Self {
            notes,
            draft,
            edit_id: None,
            draft_scroll: false,
            draft_focus: false,
            open_list: false,
        }
    }
}

impl StoryState for Inline {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "Saved notes: {}    list would open: {}",
            self.notes.len(),
            self.open_list
        ));
        let blocks = crate::ui::notes::inline_attachments(PATH, &self.notes, self.draft.as_ref());
        for block in blocks {
            let height = crate::ui::viewer::review_block_height(&block) - 4.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(640.0, height), egui::Sense::hover());
            let mut state = NoteUi {
                notes: &mut self.notes,
                draft: &mut self.draft,
                edit_id: &mut self.edit_id,
                draft_scroll: &mut self.draft_scroll,
                draft_focus: &mut self.draft_focus,
                open_list: &mut self.open_list,
            };
            ui.push_id(block.key, |ui| {
                crate::ui::notes::paint_inline_block(ui, rect, block.key, &mut state);
            });
            ui.add_space(8.0);
        }
        if self.draft.is_none() && ui.button("New draft").clicked() {
            self.draft = Some(NoteDraft::from_lines(
                PATH,
                50,
                50,
                0,
                crate::shell::LineOrigin::Review,
            ));
        }
    }
}
