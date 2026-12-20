//! Local review notes belong to the PR and exact comparison that supplied the lines.
use super::{DiffMode, PatchState};
use crate::shell::{LineOrigin, Note, NoteDraft};
use crate::ui::{
    Cmd, GutterDrag, NoteFlags,
    notes::{NoteUi, NotesEvent},
};

#[derive(Default)]
pub(super) struct Book {
    notes: Vec<Note>,
    owner: Option<crate::settings::PrAuthor>,
    parked: std::collections::HashMap<String, NoteDraft>,
    pub(super) draft: Option<NoteDraft>,
    edit_id: Option<egui::Id>,
    flags: NoteFlags,
}

pub(super) struct Source<'a> {
    pub path: &'a str,
    pub before: &'a str,
    pub base: &'a str,
    pub deleted: bool,
    pub head: &'a str,
}

impl Book {
    pub(super) fn ui(&mut self) -> NoteUi<'_> {
        NoteUi {
            notes: &mut self.notes,
            draft: &mut self.draft,
            edit_id: &mut self.edit_id,
            draft_scroll: &mut self.flags.draft_scroll,
            draft_focus: &mut self.flags.draft_focus,
            open_list: &mut self.flags.open,
        }
    }
    pub(super) fn count(&self) -> usize {
        self.notes.len()
    }
    pub(super) fn span(
        &self,
        path: &str,
        gutter: Option<&GutterDrag>,
        mode: DiffMode,
    ) -> Option<(u8, u32, u32)> {
        if let Some(drag) = gutter {
            let (a, b) = crate::shell::ordered_lines(drag.anchor, drag.head);
            return Some((drag.side, a, b));
        }
        let draft = self
            .draft
            .as_ref()
            .filter(|d| !d.file_level && d.path == path)?;
        if mode == DiffMode::Unified && draft.lines.is_base() {
            return None;
        }
        let side = if mode == DiffMode::Unified {
            0
        } else {
            draft.side
        };
        Some((side, draft.start_line, draft.end_line))
    }
    pub(super) fn select_navigation(
        &mut self,
        nav: &mut crate::ui::nav::NavState,
        compose: &mut Option<crate::shell::ComposerMode>,
        drag: Option<GutterDrag>,
        source: &Source<'_>,
        mode: DiffMode,
    ) -> Option<(u8, u32, u32)> {
        self.select(drag, source, mode);
        let visual = nav
            .visual_line_range()
            .map(|(a, b)| (nav.file_view().active_side(), a, b));
        if let Some(action) = compose.take()
            && let Some((side, anchor, head)) = visual
        {
            self.select(Some(GutterDrag { anchor, head, side }), source, mode);
            if let Some(draft) = &mut self.draft {
                draft.set_mode(action);
            }
            nav.clear_visual_lines();
        }
        visual
    }

    pub(super) fn select(&mut self, drag: Option<GutterDrag>, source: &Source<'_>, mode: DiffMode) {
        if self.draft.as_ref().is_some_and(|d| d.path != source.path)
            && let Some(draft) = self.draft.take()
        {
            self.parked.insert(draft.path.clone(), draft);
            self.flags.draft_focus = false;
            self.flags.draft_scroll = false;
        }
        if self.draft.is_none() {
            self.draft = self.parked.remove(source.path);
        }
        if let Some(drag) = drag {
            let origin = if mode == DiffMode::Split && drag.side == 0 {
                LineOrigin::Base
            } else {
                LineOrigin::Review
            };
            self.open(
                NoteDraft::from_lines(
                    source.path,
                    drag.anchor,
                    drag.head,
                    u8::from(!origin.is_base()),
                    origin,
                ),
                source,
            );
        }
    }

    fn open(&mut self, mut draft: NoteDraft, source: &Source<'_>) {
        if draft.file_level && source.deleted {
            draft.lines = LineOrigin::Base;
        }
        let (oid, path) = if draft.lines.is_base() {
            (source.base, source.before)
        } else {
            (source.head, source.path)
        };
        draft.address =
            crate::symbols::line_note_address(Some(oid), path, draft.start_line, draft.end_line);
        self.draft = Some(draft);
        self.flags.draft_scroll = true;
        self.flags.draft_focus = true;
    }
    pub(super) fn finish(&mut self, ui: &egui::Ui, source: &Source<'_>, cmds: &[Cmd]) {
        for cmd in cmds {
            match cmd {
                Cmd::FileNote => self.open(NoteDraft::on_file(source.path), source),
                Cmd::ToggleNotes => self.flags.open = !self.flags.open,
                _ => continue,
            }
            ui.ctx().request_repaint();
        }
        if self.flags.open {
            for event in crate::ui::notes::notes_window(ui, &self.notes) {
                match event {
                    NotesEvent::Close => self.flags.open = false,
                    NotesEvent::MarkSubmitted(i) => {
                        crate::shell::mark_submitted_on_this_machine(&mut self.notes[i]);
                    }
                }
            }
        }
    }
}

impl PatchState {
    pub(super) fn pointer(&mut self, ui: &egui::Ui) -> Option<GutterDrag> {
        let input = super::super::pointer_frame(ui.ctx());
        self.code.frame.pressed_inside = false;
        self.code.frame.suppress_press =
            super::super::hover::pointer_over_toolbar(self.interactions.hover.as_ref(), input.pos)
                || input.pos.is_some_and(|pos| {
                    self.search.find.covers_pointer(pos)
                        || self
                            .code
                            .sticky_rects
                            .iter()
                            .flatten()
                            .any(|r| r.contains(pos))
                });
        let mut ratio = self.ratio.unwrap_or(0.5);
        self.code.handle_divider(input, &mut ratio);
        self.ratio = ((ratio - 0.5).abs() > f32::EPSILON).then_some(ratio);
        let open = super::super::input::SelectionInput {
            code: &mut self.code,
            gutter: &mut self.gutter,
            deletion_popup: self.popup,
            open_deletion: &mut self.deletion,
        }
        .begin(ui.ctx(), input);
        if open { self.gutter.take() } else { None }
    }

    pub(in crate::ui) fn for_refresh(
        &mut self,
        owner: impl Fn(u64) -> Option<crate::settings::PrAuthor>,
    ) -> Self {
        let mut books = std::mem::take(&mut self.books);
        books.retain(|(n, _, _), book| {
            if book.owner.is_none() {
                book.owner = owner(*n);
            }
            book.owner.is_some()
        });
        Self {
            books,
            ..Self::default()
        }
    }

    pub(in crate::ui) fn validate_books(
        &mut self,
        allowed: impl Fn(u64, &crate::settings::PrAuthor) -> bool,
    ) {
        self.books
            .retain(|(n, _, _), book| book.owner.take().is_some_and(|owner| allowed(*n, &owner)));
    }

    pub(in crate::ui) fn forget_notes(&mut self, pull: u64) {
        if self.pull == pull {
            self.clear_document();
        }
        self.recent.retain(|entry| entry.pull != pull);
        self.books.retain(|(n, _, _), _| *n != pull);
    }
}

#[test]
fn review_drafts_follow_the_file_and_revision() {
    let mut book = Book::default();
    let a = Source {
        path: "a.rs",
        before: "old.rs",
        base: "abc",
        head: "def",
        deleted: false,
    };
    let b = Source {
        path: "b.rs",
        before: "b.rs",
        base: "abc",
        head: "def",
        deleted: false,
    };
    let drag = || {
        Some(GutterDrag {
            anchor: 1,
            head: 2,
            side: 0,
        })
    };
    book.select(drag(), &a, DiffMode::Unified);
    let draft = book.draft.as_mut().unwrap();
    assert_eq!(draft.side, 1);
    draft.body = "unfinished".into();
    book.select(drag(), &b, DiffMode::Split);
    book.select(None, &a, DiffMode::Split);
    assert_eq!(book.draft.as_ref().unwrap().body, "unfinished");
}
