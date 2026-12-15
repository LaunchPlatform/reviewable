//! Review notes on a line range or a whole file. They stay in this process.

/// What the composer under a line range will store.
///
/// Ask question is the default. Tab moves to the next mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ComposerMode {
    #[default]
    AskQuestion,
    Prompt,
    Comment,
    WaitWhat,
    CustomSkill,
}

impl ComposerMode {
    pub(crate) const ALL: [Self; 5] = [
        Self::AskQuestion,
        Self::Prompt,
        Self::Comment,
        Self::WaitWhat,
        Self::CustomSkill,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::AskQuestion => "Ask question",
            Self::Prompt => "Prompt",
            Self::Comment => "Comment",
            Self::WaitWhat => "Wait what",
            Self::CustomSkill => "Custom skill",
        }
    }

    pub(crate) const fn hint(self) -> &'static str {
        match self {
            Self::AskQuestion => "Ask about these lines",
            Self::Prompt => "Instruction for these lines",
            Self::Comment => "Comment on these lines",
            Self::WaitWhat => "What should be explained again",
            Self::CustomSkill => "Note for a skill",
        }
    }

    pub(crate) const fn file_hint(self) -> &'static str {
        match self {
            Self::AskQuestion => "Ask about this file",
            Self::Prompt => "Instruction for this file",
            Self::Comment => "Comment on this file",
            Self::WaitWhat => "What should be explained again",
            Self::CustomSkill => "Note for a skill",
        }
    }

    /// A saved note shows this mode above the body. A plain comment does not.
    pub(crate) const fn shows_caption(self) -> bool {
        !matches!(self, Self::Comment)
    }

    pub(crate) const fn is_question(self) -> bool {
        matches!(self, Self::AskQuestion)
    }

    pub(crate) const fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub(crate) const fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    const fn index(self) -> usize {
        match self {
            Self::AskQuestion => 0,
            Self::Prompt => 1,
            Self::Comment => 2,
            Self::WaitWhat => 3,
            Self::CustomSkill => 4,
        }
    }
}

/// Who opened the composer. Zen refreshes its own draft as the selection moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DraftSource {
    #[default]
    Pointer,
    Zen,
    File,
}

/// Which side's line numbering a note range refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineOrigin {
    /// Review-side line numbers (unified column, file view, or split right pane).
    Review,
    /// Base-side line numbers (split left pane).
    Base,
}

impl LineOrigin {
    pub(crate) const fn is_base(self) -> bool {
        matches!(self, Self::Base)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) body: String,
    pub(crate) mode: ComposerMode,
    pub(crate) question: bool,
    pub(crate) file_level: bool,
    pub(crate) submitted: bool,
    pub(crate) address: String,
    /// 0 is the unified column, the file, or the left pane. 1 is the right pane.
    pub(crate) side: u8,
    /// Line numbers belong to the base pane (split left) or the review side.
    pub(crate) lines: LineOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoteDraft {
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) body: String,
    pub(crate) mode: ComposerMode,
    pub(crate) question: bool,
    pub(crate) file_level: bool,
    pub(crate) source: DraftSource,
    pub(crate) address: String,
    pub(crate) side: u8,
    pub(crate) lines: LineOrigin,
}

impl NoteDraft {
    pub(crate) fn from_lines(
        path: &str,
        anchor: u32,
        head: u32,
        side: u8,
        lines: LineOrigin,
    ) -> Self {
        let (start_line, end_line) = ordered_lines(anchor, head);
        Self {
            path: path.to_owned(),
            start_line,
            end_line,
            body: String::new(),
            mode: ComposerMode::AskQuestion,
            question: true,
            file_level: false,
            source: DraftSource::Pointer,
            address: crate::symbols::line_note_address(None, path, start_line, end_line),
            side,
            lines,
        }
    }

    pub(crate) fn on_file(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            start_line: 0,
            end_line: 0,
            body: String::new(),
            mode: ComposerMode::AskQuestion,
            question: true,
            file_level: true,
            source: DraftSource::File,
            address: crate::symbols::line_note_address(None, path, 0, 0),
            side: 0,
            lines: LineOrigin::Review,
        }
    }

    pub(crate) fn set_mode(&mut self, mode: ComposerMode) {
        self.mode = mode;
        self.question = mode.is_question();
    }
}

pub(crate) fn ordered_lines(anchor: u32, head: u32) -> (u32, u32) {
    if anchor <= head {
        (anchor, head)
    } else {
        (head, anchor)
    }
}

/// Store a gutter drag or a whole-file note. The note stays in this process.
pub(crate) fn store_range_note(notes: &mut Vec<Note>, draft: &NoteDraft) {
    let (start_line, end_line) = if draft.file_level {
        (0, 0)
    } else {
        ordered_lines(draft.start_line, draft.end_line)
    };
    let address = if draft.address.is_empty() {
        crate::symbols::line_note_address(None, &draft.path, start_line, end_line)
    } else {
        draft.address.clone()
    };
    notes.push(Note {
        path: draft.path.clone(),
        start_line,
        end_line,
        body: draft.body.clone(),
        mode: draft.mode,
        question: draft.mode.is_question(),
        file_level: draft.file_level,
        submitted: false,
        address,
        side: draft.side,
        lines: draft.lines,
    });
}

pub(crate) fn mark_submitted_on_this_machine(note: &mut Note) {
    note.submitted = true;
}

#[cfg(test)]
mod tests {
    use super::ComposerMode;
    use super::LineOrigin;
    use super::NoteDraft;
    use super::store_range_note;

    #[test]
    fn composer_modes_wrap_in_tab_order() {
        let mut mode = ComposerMode::AskQuestion;
        let mut seen = Vec::new();
        for _ in ComposerMode::ALL {
            seen.push(mode);
            mode = mode.next();
        }
        assert_eq!(seen, ComposerMode::ALL.to_vec());
        assert_eq!(mode, ComposerMode::AskQuestion);
        assert_eq!(ComposerMode::AskQuestion.prev(), ComposerMode::CustomSkill);
        assert_eq!(ComposerMode::Prompt.prev(), ComposerMode::AskQuestion);
    }

    #[test]
    fn a_stored_note_orders_its_lines_and_fills_a_missing_address() {
        let mut notes = Vec::new();
        let mut upward = NoteDraft::from_lines("src/lib.rs", 9, 4, 1, LineOrigin::Base);
        assert_eq!((upward.start_line, upward.end_line), (4, 9));
        assert_eq!(upward.mode, ComposerMode::AskQuestion);
        upward.start_line = 9;
        upward.end_line = 4;
        upward.address.clear();
        upward.set_mode(ComposerMode::Prompt);
        upward.question = true;
        store_range_note(&mut notes, &upward);
        let stored = &notes[0];
        assert_eq!((stored.start_line, stored.end_line), (4, 9));
        assert_eq!(
            stored.address,
            crate::symbols::line_note_address(None, "src/lib.rs", 4, 9)
        );
        assert_eq!(
            (stored.side, stored.lines, stored.submitted),
            (1, LineOrigin::Base, false)
        );
        assert_eq!(stored.mode, ComposerMode::Prompt);
        assert!(!stored.question);

        let mut whole = NoteDraft::on_file("src/lib.rs");
        whole.start_line = 3;
        whole.end_line = 7;
        store_range_note(&mut notes, &whole);
        assert_eq!((notes[1].start_line, notes[1].end_line), (0, 0));
        assert_ne!(notes[1].address, notes[0].address);
    }
}
