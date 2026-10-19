//! Tab history, local notes, and the graph-to-editor highlight.
//!
//! Nothing here talks to a language model, a review host, or a browser.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    None,
    Diff,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSnapshot {
    pub path: String,
    pub kind: ViewKind,
    pub line: u32,
    pub name: String,
    pub review: String,
    pub base: String,
    pub split: bool,
    pub split_ratio: f32,
    pub hunk_at: u32,
    /// `reviewable://` address of this view. Empty when the view has no place yet.
    pub address: String,
}

impl ViewSnapshot {
    pub fn blank() -> Self {
        Self {
            path: String::new(),
            kind: ViewKind::None,
            line: 0,
            name: String::new(),
            review: String::new(),
            base: String::new(),
            split: false,
            split_ratio: 0.5,
            hunk_at: 0,
            address: String::new(),
        }
    }

    /// Same file, view, line, address, and branches. Split layout is not a jump.
    pub fn same_place(&self, other: &Self) -> bool {
        self.path == other.path
            && self.kind == other.kind
            && self.line == other.line
            && self.name == other.name
            && self.address == other.address
            && self.review == other.review
            && self.base == other.base
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabHistory {
    back: Vec<ViewSnapshot>,
    forward: Vec<ViewSnapshot>,
}

impl TabHistory {
    pub fn record_departure(&mut self, here: ViewSnapshot) {
        self.back.push(here);
        self.forward.clear();
    }

    pub fn go_back(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let previous = self.back.pop()?;
        self.forward.push(here);
        Some(previous)
    }

    pub fn go_forward(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let next = self.forward.pop()?;
        self.back.push(here);
        Some(next)
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabState {
    pub id: u64,
    pub history: TabHistory,
    pub view: ViewSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabStrip {
    tabs: Vec<TabState>,
    active: usize,
    next_id: u64,
}

impl TabStrip {
    pub fn new(view: ViewSnapshot) -> Self {
        Self {
            tabs: vec![TabState {
                id: 1,
                history: TabHistory::default(),
                view,
            }],
            active: 0,
            next_id: 2,
        }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active(&self) -> &TabState {
        &self.tabs[self.active]
    }

    pub fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active]
    }

    pub fn tabs(&self) -> &[TabState] {
        &self.tabs
    }

    pub fn can_back(&self) -> bool {
        self.active().history.can_back()
    }

    pub fn can_forward(&self) -> bool {
        self.active().history.can_forward()
    }

    /// Remember the current view, then show `destination` in this tab.
    pub fn record_jump(&mut self, destination: ViewSnapshot) {
        let here = self.tabs[self.active].view.clone();
        if here.same_place(&destination) {
            self.tabs[self.active].view = destination;
            return;
        }
        self.tabs[self.active].history.record_departure(here);
        self.tabs[self.active].view = destination;
    }

    pub fn go_back(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let previous = self.tabs[self.active].history.go_back(here)?;
        self.tabs[self.active].view = previous.clone();
        Some(previous)
    }

    pub fn go_forward(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let next = self.tabs[self.active].history.go_forward(here)?;
        self.tabs[self.active].view = next.clone();
        Some(next)
    }

    /// A new tab starts with an empty jump list. It does not copy the old one.
    pub fn open_new(&mut self, view: ViewSnapshot) {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.tabs.push(TabState {
            id,
            history: TabHistory::default(),
            view,
        });
        self.active = self.tabs.len() - 1;
    }

    pub fn select(&mut self, index: usize) -> Option<ViewSnapshot> {
        if index >= self.tabs.len() {
            return None;
        }
        self.active = index;
        Some(self.tabs[index].view.clone())
    }

    pub fn close(&mut self, index: usize) -> Option<ViewSnapshot> {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return None;
        }
        self.tabs.remove(index);
        if self.active > index {
            self.active -= 1;
        } else if self.active == index {
            self.active = index.min(self.tabs.len() - 1);
        }
        Some(self.tabs[self.active].view.clone())
    }
}

pub fn tab_label(view: &ViewSnapshot) -> String {
    let name = view
        .path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("New tab");
    match view.kind {
        ViewKind::Diff => format!("{name} diff"),
        ViewKind::File => name.to_owned(),
        ViewKind::None => "New tab".to_owned(),
    }
}

/// No symbol-to-docs index is built. Callers must not open a browser.
pub fn external_doc_url() -> Option<&'static str> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolActivation {
    None,
    LocalJump,
    NewTab,
}

/// Alt opens a new tab. Ctrl or Cmd stays on a local definition.
/// A missing definition does not invent a doc page.
pub fn symbol_activation(
    alt: bool,
    ctrl_or_cmd: bool,
    double_click: bool,
    has_local_definition: bool,
) -> SymbolActivation {
    if double_click || !has_local_definition {
        return SymbolActivation::None;
    }
    if alt {
        return SymbolActivation::NewTab;
    }
    if ctrl_or_cmd && external_doc_url().is_none() {
        return SymbolActivation::LocalJump;
    }
    SymbolActivation::None
}

pub fn file_click_opens_new_tab(ctrl_or_cmd: bool) -> bool {
    ctrl_or_cmd
}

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
}

impl NoteDraft {
    pub fn from_lines(path: &str, anchor: u32, head: u32) -> Self {
        let (start_line, end_line) = ordered_lines(anchor, head);
        Self {
            path: path.to_owned(),
            start_line,
            end_line,
            body: String::new(),
            question: false,
            file_level: false,
            address: crate::symbols::line_note_address(None, path, start_line, end_line),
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

/// Store a gutter drag. The note stays in this process. Nothing is uploaded.
pub fn store_range_note(
    notes: &mut Vec<Note>,
    path: &str,
    anchor: u32,
    head: u32,
    body: &str,
    question: bool,
    file_level: bool,
) {
    let (start_line, end_line) = if file_level {
        (0, 0)
    } else {
        ordered_lines(anchor, head)
    };
    let address = crate::symbols::line_note_address(None, path, start_line, end_line);
    notes.push(Note {
        path: path.to_owned(),
        start_line,
        end_line,
        body: body.to_owned(),
        question,
        file_level,
        submitted: false,
        address,
    });
}

pub fn mark_submitted_on_this_machine(note: &mut Note) {
    note.submitted = true;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorRange {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

pub fn symbol_name_from_node(node_id: &str) -> &str {
    crate::symbols::node_symbol_name(node_id).unwrap_or(node_id)
}

/// Occurrences of the graph node's symbol. The name is the last `:` segment.
pub fn highlight_ranges_for_node(node_id: &str, lines: &[&str]) -> Vec<EditorRange> {
    let name = symbol_name_from_node(node_id);
    if name.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        for (start, end) in ident_occurrences(line, name) {
            ranges.push(EditorRange { row, start, end });
        }
    }
    ranges
}

pub fn ident_occurrences(line: &str, name: &str) -> Vec<(usize, usize)> {
    if name.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = line.chars().collect();
    let name_chars: Vec<char> = name.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index..].starts_with(&name_chars) {
            let before_ok = index == 0 || !is_ident_char(chars[index - 1]);
            let after = index + name_chars.len();
            let after_ok = after >= chars.len() || !is_ident_char(chars[after]);
            if before_ok && after_ok {
                found.push((index, after));
            }
        }
        index += 1;
    }
    found
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::EditorRange;
    use super::TabStrip;
    use super::ViewKind;
    use super::ViewSnapshot;
    use super::highlight_ranges_for_node;
    use super::store_range_note;

    fn place(path: &str, line: u32) -> ViewSnapshot {
        ViewSnapshot {
            path: path.to_owned(),
            kind: ViewKind::Diff,
            line,
            name: String::new(),
            review: "feature".to_owned(),
            base: "main".to_owned(),
            split: false,
            split_ratio: 0.5,
            hunk_at: 0,
            address: String::new(),
        }
    }

    #[test]
    fn a_new_tab_does_not_share_history_with_the_old_one() {
        let mut strip = TabStrip::new(place("src/a.rs", 1));
        strip.record_jump(place("src/b.rs", 8));
        let old = strip.active_index();
        strip.open_new(place("src/c.rs", 3));
        assert_ne!(strip.active_index(), old);
        assert!(strip.go_back().is_none());
        strip.select(old).expect("old tab");
        let previous = strip.go_back().expect("old tab keeps its jump");
        assert_eq!(previous.path, "src/a.rs");
        assert_eq!(previous.line, 1);
    }

    #[test]
    fn back_returns_to_the_previous_jump() {
        let mut strip = TabStrip::new(place("src/a.rs", 4));
        strip.record_jump(place("src/b.rs", 9));
        let previous = strip.go_back().expect("previous jump");
        assert_eq!(previous.path, "src/a.rs");
        assert_eq!(previous.line, 4);
        let again = strip.go_forward().expect("forward jump");
        assert_eq!(again.path, "src/b.rs");
        assert_eq!(again.line, 9);
    }

    #[test]
    fn a_line_number_drag_stores_a_range_note() {
        let mut notes = Vec::new();
        store_range_note(
            &mut notes,
            "src/ui.rs",
            14,
            10,
            "why this range",
            true,
            false,
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].path, "src/ui.rs");
        assert_eq!(notes[0].start_line, 10);
        assert_eq!(notes[0].end_line, 14);
        assert!(notes[0].question);
        assert!(!notes[0].file_level);
        assert!(!notes[0].submitted);
        assert_eq!(notes[0].body, "why this range");
        assert_eq!(
            notes[0].address,
            "reviewable://worktree/src/ui.rs#L10C1-L15C1"
        );
    }

    #[test]
    fn hovering_a_graph_node_id_is_the_set_of_editor_ranges_to_highlight() {
        let lines = [
            "fn show_cursor() {",
            "    self.show_cursor(1);",
            "    let show_cursor_extra = 1;",
        ];
        let ranges = highlight_ranges_for_node("src/ui.rs:40:show_cursor", &lines);
        assert_eq!(
            ranges,
            vec![
                EditorRange {
                    row: 0,
                    start: 3,
                    end: 14,
                },
                EditorRange {
                    row: 1,
                    start: 9,
                    end: 20,
                },
            ]
        );
    }
}
