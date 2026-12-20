//! Review shell state that does not draw: tab history, local notes, how a
//! click activates a symbol, and the graph-to-editor highlight.
//!
//! Nothing here talks to a language model, a review host, or a browser.

mod history;
mod notes;

pub(crate) use history::DiffEndpoints;
pub(crate) use history::InternalPage;
pub(crate) use history::ReferenceSource;
pub(crate) use history::ReferenceTarget;
pub(crate) use history::TabStrip;
pub(crate) use history::ViewKind;
pub(crate) use history::ViewSnapshot;
pub(crate) use history::history_label;
pub(crate) use history::tab_label;
pub(crate) use history::{PullFile, PullVisit};
pub(crate) use notes::ComposerMode;
pub(crate) use notes::DraftSource;
pub(crate) use notes::LineOrigin;
pub(crate) use notes::Note;
pub(crate) use notes::NoteDraft;
pub(crate) use notes::mark_submitted_on_this_machine;
pub(crate) use notes::ordered_lines;
pub(crate) use notes::store_range_note;

/// No symbol-to-docs index is built. Callers must not open a browser.
pub(crate) fn external_doc_url() -> Option<&'static str> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymbolActivation {
    None,
    LocalJump,
    NewTab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickModifiers {
    None,
    CtrlOrCmd,
    Alt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickCount {
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalDefinition {
    Missing,
    Present,
}

/// Alt opens a new tab. Ctrl or Cmd stays on a local definition.
/// A missing definition does not invent a doc page.
pub(crate) fn symbol_activation(
    modifiers: ClickModifiers,
    click: ClickCount,
    definition: LocalDefinition,
) -> SymbolActivation {
    if click == ClickCount::Double || definition == LocalDefinition::Missing {
        return SymbolActivation::None;
    }
    match modifiers {
        ClickModifiers::Alt => SymbolActivation::NewTab,
        ClickModifiers::CtrlOrCmd if external_doc_url().is_none() => SymbolActivation::LocalJump,
        ClickModifiers::CtrlOrCmd | ClickModifiers::None => SymbolActivation::None,
    }
}

pub(crate) fn file_click_opens_new_tab(modifiers: ClickModifiers) -> bool {
    modifiers == ClickModifiers::CtrlOrCmd
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditorRange {
    pub(crate) row: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) fn symbol_name_from_node(node_id: &str) -> &str {
    crate::symbols::node_symbol_name(node_id).unwrap_or(node_id)
}

/// Occurrences of the graph node's symbol. The name is the last `:` segment.
pub(crate) fn highlight_ranges_for_node(node_id: &str, lines: &[&str]) -> Vec<EditorRange> {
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

pub(crate) fn ident_occurrences(line: &str, name: &str) -> Vec<(usize, usize)> {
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
    use super::LineOrigin;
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
            pull: None,
            endpoints: None,
            reference: None,
            path: path.to_owned(),
            kind: ViewKind::Diff,
            line,
            name: String::new(),
            review: "feature".to_owned(),
            base: "main".to_owned(),
            compare: crate::git::CompareKind::Branches,
            split: false,
            split_ratio: 0.5,
            highlight_side: None,
            hunk_at: 0,
            hunk_index: None,
            address: String::new(),
        }
    }

    #[test]
    fn history_distinguishes_opposite_sides_and_repeated_references_on_one_line() {
        let mut left = named("lib.rs", 10, "call");
        left.highlight_side = Some(0);
        left.reference = Some(super::ReferenceTarget {
            source: super::ReferenceSource::Commit("rev".to_owned()),
            source_path: "lib.rs".to_owned(),
            span: (0, 4),
            token: "call".to_owned(),
        });
        let mut right = left.clone();
        right.highlight_side = Some(1);
        let mut second = right.clone();
        second.reference.as_mut().unwrap().span = (8, 12);
        let mut strip = TabStrip::new(left.clone());
        strip.record_jump(right.clone());
        strip.record_jump(second.clone());
        assert_eq!(strip.go_back(), Some(right.clone()));
        assert_eq!(strip.go_back(), Some(left));
        assert_eq!(strip.go_forward(), Some(right));
        assert_eq!(strip.go_forward(), Some(second));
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
        let mut draft = NoteDraft::from_lines("src/ui.rs", 14, 10, 1, LineOrigin::Review);
        draft.body = "why this range".to_owned();
        draft.set_mode(crate::shell::ComposerMode::AskQuestion);
        store_range_note(&mut notes, &draft);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].path, "src/ui.rs");
        assert_eq!(notes[0].start_line, 10);
        assert_eq!(notes[0].end_line, 14);
        assert_eq!(notes[0].mode, crate::shell::ComposerMode::AskQuestion);
        assert!(notes[0].question);
        assert!(!notes[0].file_level);
        assert!(!notes[0].submitted);
        assert_eq!(notes[0].side, 1);
        assert_eq!(notes[0].lines, LineOrigin::Review);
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
