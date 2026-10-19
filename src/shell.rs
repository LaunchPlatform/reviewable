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

/// Label for one history row: the symbol when the snapshot has one, then the file and line.
pub fn history_label(view: &ViewSnapshot) -> String {
    if view.kind == ViewKind::None || view.path.is_empty() {
        return "New tab".to_owned();
    }
    let location = if view.line > 0 {
        let path = &view.path;
        let line = view.line;
        format!("{path}:{line}")
    } else {
        view.path.clone()
    };
    let marked = if view.kind == ViewKind::Diff {
        format!("{location} diff")
    } else {
        location
    };
    if view.name.is_empty() {
        marked
    } else {
        let name = &view.name;
        format!("{name} · {marked}")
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

    /// Earlier views in this tab, newest first. That is the order Back visits.
    pub fn earlier(&self) -> Vec<ViewSnapshot> {
        self.active().history.back.iter().rev().cloned().collect()
    }

    /// Later views in this tab, nearest first. That is the order Forward visits.
    pub fn later(&self) -> Vec<ViewSnapshot> {
        self.active()
            .history
            .forward
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    /// Restore an earlier view. `index` is into [`Self::earlier`].
    ///
    /// Views between the chosen entry and the current one stay on the forward list,
    /// so Back and Forward still walk the same stack.
    pub fn select_earlier(&mut self, index: usize) -> Option<ViewSnapshot> {
        let tab = &mut self.tabs[self.active];
        let len = tab.history.back.len();
        if index >= len {
            return None;
        }
        let back_index = len - 1 - index;
        let mut back = std::mem::take(&mut tab.history.back);
        let chosen = back.remove(back_index);
        let skipped = back.split_off(back_index);
        tab.history.back = back;
        let here = std::mem::replace(&mut tab.view, chosen.clone());
        tab.history.forward.push(here);
        tab.history.forward.extend(skipped.into_iter().rev());
        Some(chosen)
    }

    /// Restore a later view. `index` is into [`Self::later`].
    ///
    /// Views between the current one and the chosen entry stay on the back list,
    /// so Back and Forward still walk the same stack.
    pub fn select_later(&mut self, index: usize) -> Option<ViewSnapshot> {
        let tab = &mut self.tabs[self.active];
        let len = tab.history.forward.len();
        if index >= len {
            return None;
        }
        let forward_index = len - 1 - index;
        let mut forward = std::mem::take(&mut tab.history.forward);
        let chosen = forward.remove(forward_index);
        let skipped = forward.split_off(forward_index);
        tab.history.forward = forward;
        let here = std::mem::replace(&mut tab.view, chosen.clone());
        tab.history.back.push(here);
        tab.history.back.extend(skipped.into_iter().rev());
        Some(chosen)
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
    use super::NoteDraft;
    use super::TabStrip;
    use super::ViewKind;
    use super::ViewSnapshot;
    use super::highlight_ranges_for_node;
    use super::history_label;
    use super::store_range_note;

    fn named(path: &str, line: u32, name: &str) -> ViewSnapshot {
        let mut view = place(path, line);
        view.name = name.to_owned();
        view
    }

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
    fn choosing_an_older_history_entry_restores_that_snapshot() {
        let mut strip = TabStrip::new(named("src/a.rs", 1, "alpha"));
        strip.record_jump(named("src/b.rs", 4, "beta"));
        strip.record_jump(named("src/app.rs", 10, "open_input"));
        strip.record_jump(named("src/app.rs", 40, "top_bar"));
        strip.record_jump(place("src/diff.rs", 15));

        let listed = strip.earlier();
        let labels: Vec<String> = listed.iter().map(history_label).collect();
        assert!(
            labels[0].contains("top_bar")
                && labels[0].contains("src/app.rs")
                && labels[0].contains("40")
        );
        assert!(
            labels[1].contains("open_input")
                && labels[1].contains("src/app.rs")
                && labels[1].contains("10")
        );
        assert_ne!(labels[0], labels[1]);
        assert!(labels[2].contains("beta") && labels[2].contains("src/b.rs"));
        assert!(labels[3].contains("alpha") && labels[3].contains("src/a.rs"));
        assert!(labels.iter().all(|label| !label.contains("src/diff.rs")));

        let mut stepped = strip.clone();
        let mut by_back = Vec::new();
        while let Some(previous) = stepped.go_back() {
            by_back.push(previous);
        }
        assert_eq!(listed, by_back);

        let mut one_step = strip.clone();
        assert_eq!(
            one_step.select_earlier(0).expect("newest earlier view"),
            strip.clone().go_back().expect("one back step")
        );

        let left = strip.go_back().expect("step back still moves one view");
        assert_eq!(left.path, "src/app.rs");
        assert_eq!(left.name, "top_bar");

        let restored = strip.select_earlier(1).expect("beta");
        assert_eq!(restored.path, "src/b.rs");
        assert_eq!(restored.line, 4);
        assert_eq!(restored.name, "beta");
        assert_eq!(strip.active().view, restored);

        let older = strip.go_back().expect("back from the restored view");
        assert_eq!(older.path, "src/a.rs");
        assert_eq!(older.name, "alpha");
        assert!(strip.go_back().is_none());

        assert_eq!(strip.go_forward().expect("chosen view").path, "src/b.rs");
        assert_eq!(strip.go_forward().expect("skipped view").name, "open_input");
        assert_eq!(
            strip.go_forward().expect("stepped-back view").name,
            "top_bar"
        );
        assert_eq!(
            strip.go_forward().expect("view that was current").path,
            "src/diff.rs"
        );
        assert!(strip.go_forward().is_none());
    }

    #[test]
    fn back_lists_the_past_and_forward_lists_the_future() {
        let mut strip = TabStrip::new(named("src/a.rs", 1, "alpha"));
        strip.record_jump(named("src/b.rs", 2, "beta"));
        strip.record_jump(named("src/c.rs", 3, "gamma"));
        strip.record_jump(named("src/d.rs", 4, "delta"));
        strip.record_jump(named("src/e.rs", 5, "epsilon"));
        assert_eq!(strip.go_back().expect("one step").name, "delta");
        assert_eq!(strip.go_back().expect("second step").name, "gamma");
        assert_eq!(strip.active().view.name, "gamma");

        let past: Vec<String> = strip
            .earlier()
            .iter()
            .map(|view| view.name.clone())
            .collect();
        let future: Vec<String> = strip.later().iter().map(|view| view.name.clone()).collect();
        assert_eq!(past, ["beta", "alpha"]);
        assert_eq!(future, ["delta", "epsilon"]);

        let mut steps = strip.clone();
        assert_eq!(steps.go_back().expect("single back").name, "beta");
        assert_eq!(steps.go_forward().expect("undo that back").name, "gamma");
        assert_eq!(steps.go_forward().expect("single forward").name, "delta");
        assert_eq!(strip.active().view.name, "gamma");

        let restored = strip.select_earlier(1).expect("older past entry");
        assert_eq!(restored.name, "alpha");
        assert_eq!(strip.active().view, restored);
        let future: Vec<String> = strip.later().iter().map(|view| view.name.clone()).collect();
        assert_eq!(future, ["beta", "gamma", "delta", "epsilon"]);

        let restored = strip.select_later(2).expect("future entry");
        assert_eq!(restored.name, "delta");
        assert_eq!(restored.path, "src/d.rs");
        assert_eq!(strip.active().view, restored);
        assert_eq!(
            strip.go_back().expect("one back from the choice").name,
            "gamma"
        );
        assert_eq!(
            strip.go_forward().expect("return to the choice").name,
            "delta"
        );
        assert_eq!(
            strip
                .go_forward()
                .expect("one forward from the choice")
                .name,
            "epsilon"
        );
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
        let mut draft = NoteDraft::from_lines("src/ui.rs", 14, 10, 1, false);
        draft.body = "why this range".to_owned();
        draft.question = true;
        store_range_note(&mut notes, &draft);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].path, "src/ui.rs");
        assert_eq!(notes[0].start_line, 10);
        assert_eq!(notes[0].end_line, 14);
        assert!(notes[0].question);
        assert!(!notes[0].file_level);
        assert!(!notes[0].submitted);
        assert_eq!(notes[0].side, 1);
        assert!(!notes[0].base_lines);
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
