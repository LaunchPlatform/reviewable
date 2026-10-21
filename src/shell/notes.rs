//! Review notes on a line range or a whole file. They stay in this process.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub body: String,
    pub question: bool,
    pub file_level: bool,
    pub submitted: bool,
    pub address: String,
    /// 0 is the unified column, the file, or the left pane. 1 is the right pane.
    pub side: u8,
    /// Line numbers belong to the base pane (split left), not the review side.
    pub base_lines: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteDraft {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub body: String,
    pub question: bool,
    pub file_level: bool,
    pub address: String,
    pub side: u8,
    pub base_lines: bool,
}

impl NoteDraft {
    pub fn from_lines(path: &str, anchor: u32, head: u32, side: u8, base_lines: bool) -> Self {
        let (start_line, end_line) = ordered_lines(anchor, head);
        Self {
            path: path.to_owned(),
            start_line,
            end_line,
            body: String::new(),
            question: false,
            file_level: false,
            address: crate::symbols::line_note_address(None, path, start_line, end_line),
            side,
            base_lines,
        }
    }

    pub fn on_file(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            start_line: 0,
            end_line: 0,
            body: String::new(),
            question: false,
            file_level: true,
            address: crate::symbols::line_note_address(None, path, 0, 0),
            side: 0,
            base_lines: false,
        }
    }
}

pub fn ordered_lines(anchor: u32, head: u32) -> (u32, u32) {
    if anchor <= head {
        (anchor, head)
    } else {
        (head, anchor)
    }
}

/// Store a gutter drag or a whole-file note. The note stays in this process.
pub fn store_range_note(notes: &mut Vec<Note>, draft: &NoteDraft) {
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
        question: draft.question,
        file_level: draft.file_level,
        submitted: false,
        address,
        side: draft.side,
        base_lines: draft.base_lines,
    });
}

pub fn mark_submitted_on_this_machine(note: &mut Note) {
    note.submitted = true;
}

#[cfg(test)]
mod tests {
    use super::NoteDraft;
    use super::store_range_note;

    #[test]
    fn a_stored_note_orders_its_lines_and_fills_a_missing_address() {
        let mut notes = Vec::new();
        let mut upward = NoteDraft::from_lines("src/lib.rs", 9, 4, 1, true);
        assert_eq!((upward.start_line, upward.end_line), (4, 9));
        upward.start_line = 9;
        upward.end_line = 4;
        upward.address.clear();
        store_range_note(&mut notes, &upward);
        let stored = &notes[0];
        assert_eq!((stored.start_line, stored.end_line), (4, 9));
        assert_eq!(
            stored.address,
            crate::symbols::line_note_address(None, "src/lib.rs", 4, 9)
        );
        assert_eq!(
            (stored.side, stored.base_lines, stored.submitted),
            (1, true, false)
        );

        let mut whole = NoteDraft::on_file("src/lib.rs");
        whole.start_line = 3;
        whole.end_line = 7;
        store_range_note(&mut notes, &whole);
        assert_eq!((notes[1].start_line, notes[1].end_line), (0, 0));
        assert_ne!(notes[1].address, notes[0].address);
    }
}
