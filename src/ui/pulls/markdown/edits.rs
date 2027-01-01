//! Compare rendered text on the preview worker and retain URL edits for hover.
mod destinations;
mod prose;
mod table;
use super::{Block, Cell, Style};
use crate::{
    diff::{LineKind, word_changes},
    shell::markdown::Edits,
    ui::{appearance::Shade, text_view::edit_color},
};
use prose::revision;
use std::ops::Range;

// Inline edit ranges belong to the comparison, never to a clean revision.
pub(in crate::ui::pulls) const DIFF_BLOCK: &str = "markdown-diff-block";

pub(in crate::ui::pulls) enum Revision {
    Prose(Vec<Cell>),
    Table(Vec<pulldown_cmark::Alignment>, Vec<Vec<Cell>>, Vec<usize>),
}

impl Revision {
    pub(in crate::ui::pulls) fn moved_break(
        before: &[Block],
        after: &[Block],
    ) -> Option<[Box<Self>; 2]> {
        prose::moved_break(before, after)
            .map(|cells| cells.map(|cell| Box::new(Self::Prose(vec![cell]))))
    }

    pub(in crate::ui::pulls) fn group(
        before: &[Block],
        after: &[Block],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<Self> {
        prose::group(before, after, cancel).map(Self::Prose)
    }

    pub(in crate::ui::pulls) fn merge(
        before: &Block,
        after: &Block,
        targets: impl Iterator<Item = (Option<usize>, Option<usize>)>,
    ) -> Option<Self> {
        match (before, after) {
            (Block::Table(left, old), Block::Table(right, new)) => {
                table::merge(left, old, right, new, targets)
            }
            (a, b) => revision(a, b).map(|cell| Self::Prose(vec![cell])),
        }
    }

    pub(in crate::ui::pulls) fn show(
        &self,
        ui: &mut egui::Ui,
        selection: &super::menu::Selection,
        layout: &mut super::Layout,
        count: usize,
        index: usize,
        focus: Option<usize>,
    ) -> Option<egui::Rect> {
        match self {
            Self::Prose(cells) => {
                layout.static_row(ui, count, index, |ui| {
                    for (i, cell) in cells.iter().enumerate() {
                        super::line(
                            ui,
                            cell,
                            cells[..i].last(),
                            None,
                            Some(selection),
                            &mut super::Clicked::default(),
                        );
                    }
                });
                None
            }
            Self::Table(columns, rows, changes) => {
                layout.prepare(ui, count);
                let cache = layout.tables.entry(index).or_default();
                let origin = ui.next_widget_position();
                super::table::show(
                    ui,
                    columns,
                    rows,
                    None,
                    Some(cache),
                    &mut super::Clicked::default(),
                );
                layout.table_target(index, origin, *changes.get(focus?)?)
            }
        }
    }
}

// Keep exact matches anchored. Pair replacements only inside each unmatched run.
fn align<T: Eq + std::hash::Hash + Default>(
    old: Vec<T>,
    new: Vec<T>,
) -> Vec<(Option<usize>, Option<usize>)> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};
    let mut input = InternedInput::default();
    input.update_before(old.into_iter());
    input.update_after(new.into_iter());
    let diff = Diff::compute(Algorithm::Myers, &input);
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    for hunk in diff.hunks() {
        while i < crate::idx(hunk.before.start) {
            pairs.push((Some(i), Some(j)));
            i += 1;
            j += 1;
        }
        let mut left = i..crate::idx(hunk.before.end);
        let mut right = j..crate::idx(hunk.after.end);
        (i, j) = (left.end, right.end);
        while !left.is_empty() || !right.is_empty() {
            pairs.push((left.next(), right.next()));
        }
    }
    pairs.extend(
        (i..input.before.len())
            .zip(j..input.after.len())
            .map(|(a, b)| (Some(a), Some(b))),
    );
    pairs
}

fn compatible_cells(a: &Cell, b: &Cell) -> bool {
    !a.code_block
        && !b.code_block
        && a.indent == b.indent
        && a.quote == b.quote
        && a.spans.len().max(b.spans.len()) <= 128
}

fn revise_cell(a: &Cell, b: &Cell) -> Option<Cell> {
    if !compatible_cells(a, b) || a.spans.len() != b.spans.len() || a.destinations != b.destinations
    {
        return None;
    }
    let mut cell = Cell {
        indent: b.indent,
        quote: b.quote,
        ..Cell::default()
    };
    let mut changed = false;
    for (old, new) in a.spans.iter().zip(&b.spans) {
        if old.style != new.style
            || old.link != new.link
            || matches!(new.style, Style::Image { .. })
        {
            return None;
        }
        let mut push = |text: &str, revision| {
            cell.spans.push(super::Span {
                text: text.into(),
                style: new.style.clone(),
                link: new.link.clone(),
                revision,
                edits: None,
            });
        };
        if old.text == new.text {
            push(&new.text, None);
            continue;
        }
        if new.link.is_some()
            || !matches!(new.style, Style::Text { strike: false, .. } | Style::Code)
        {
            return None;
        }
        let pairs = crate::diff::word_pairs(&old.text, &new.text);
        if pairs.is_empty() {
            return None;
        }
        changed = true;
        let mut cursor = 0;
        for ((_, removed), (_, added)) in pairs {
            if cursor < added.start {
                push(&new.text[cursor..added.start], None);
            }
            let left = &old.text[removed];
            cursor = added.end;
            let right = &new.text[added];
            if !left.is_empty() {
                push(left, Some(LineKind::Removed));
            }
            if !left.is_empty()
                && !right.is_empty()
                && !left.ends_with(char::is_whitespace)
                && !right.starts_with(char::is_whitespace)
            {
                push(" ", None);
            }
            if !right.is_empty() {
                push(right, Some(LineKind::Added));
            }
        }
        if cursor < new.text.len() {
            push(&new.text[cursor..], None);
        }
    }
    changed.then_some(cell)
}

/// A source row and its corresponding rendered block can have different
/// character offsets. Only compare compatible blocks and cells.
pub(in crate::ui::pulls) fn compare(before: &mut Block, after: &mut Block) {
    match (before, after) {
        (Block::Line(a), Block::Line(b)) if a.code_block == b.code_block => compare_cells(a, b),
        // Positional pairing would mark every row following an insertion.
        (Block::Table(_, a), Block::Table(_, b))
            if a.len() == b.len() && a.iter().zip(b.iter()).all(|(l, r)| l.len() == r.len()) =>
        {
            for (old, new) in a.iter_mut().zip(b) {
                for (left, right) in old.iter_mut().zip(new) {
                    compare_cells(left, right);
                }
            }
        }
        _ => {}
    }
}

fn visible_text(cell: &Cell) -> String {
    cell.spans.iter().map(|s| s.text.as_str()).collect()
}

fn compare_cells(a: &mut Cell, b: &mut Cell) {
    let (old, new) = (visible_text(a), visible_text(b));
    if old == new {
        return;
    }
    let (removed, added) = word_changes(&old, &new);
    // Keep unrelated rewrites readable. Highlighting almost every word
    // emphasizes incidental matches like "the" and "a".
    if !a.code_block
        && removed.iter().map(Range::len).sum::<usize>() * 3 > old.chars().count() * 2
        && added.iter().map(Range::len).sum::<usize>() * 3 > new.chars().count() * 2
    {
        return;
    }
    for (cell, kind, ranges) in [(a, LineKind::Removed, removed), (b, LineKind::Added, added)] {
        let mut first = 0;
        for span in &mut cell.spans {
            let end = first + span.text.chars().count();
            let overlap = &ranges[ranges.partition_point(|r| r.end <= first)
                ..ranges.partition_point(|r| r.start < end)];
            if !overlap.is_empty() && !matches!(span.style, Style::Image { .. } | Style::Task(_)) {
                let local: Vec<_> = overlap
                    .iter()
                    .map(|r| r.start.saturating_sub(first)..r.end.min(end) - first)
                    .collect();
                span.edits = Some(Box::new(Edits {
                    kind,
                    bytes: byte_ranges(&span.text, &local, 0),
                }));
            }
            first = end;
        }
    }
}

// The code viewer uses character offsets. LayoutJob sections use UTF-8 bytes.
pub(in crate::ui::pulls) fn byte_ranges(
    text: &str,
    ranges: &[Range<usize>],
    offset: usize,
) -> Vec<Range<usize>> {
    if ranges.is_empty() {
        return Vec::new();
    }
    let mut chars = text.char_indices().enumerate().peekable();
    let mut byte = |pos| {
        while chars.peek().is_some_and(|(i, _)| *i < pos) {
            chars.next();
        }
        offset + chars.peek().map_or(text.len(), |(_, (i, _))| *i)
    };
    ranges.iter().map(|r| byte(r.start)..byte(r.end)).collect()
}

/// Split only the affected sections, retaining fonts, syntax and links.
pub(in crate::ui::pulls) fn highlight(
    style: &egui::Style,
    job: &mut egui::text::LayoutJob,
    start: usize,
    offset: usize,
    kind: LineKind,
    ranges: &[Range<usize>],
) {
    if ranges.is_empty() {
        return;
    }
    let fill = edit_color(
        kind,
        if style.visuals.dark_mode {
            Shade::Dark
        } else {
            Shade::Light
        },
    );
    for section in job.sections.split_off(start) {
        let mut pos = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        let mut emit = |range: Range<usize>, color: Option<egui::Color32>| {
            if range.is_empty() {
                return;
            }
            let mut part = section.clone();
            if range.start != section.byte_range.start.0 {
                part.leading_space = 0.;
            }
            part.byte_range = range.start.into()..range.end.into();
            if let Some(color) = color {
                part.format.background = color;
            }
            job.sections.push(part);
        };
        for edit in &ranges[ranges.partition_point(|r| offset + r.end <= pos)..] {
            if offset + edit.start >= end {
                break;
            }
            let from = pos.max(offset + edit.start);
            emit(pos..from, None);
            pos = end.min(offset + edit.end);
            emit(from..pos, Some(fill));
        }
        emit(pos..end, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::markdown::Markdown;

    fn targets(cell: &Cell) -> Vec<(&str, &str)> {
        cell.spans
            .iter()
            .filter_map(|s| {
                let Some(crate::shell::markdown::Link::Changed(change)) = &s.link else {
                    return None;
                };
                Some((change.before.as_ref(), change.after.as_ref()))
            })
            .collect()
    }

    #[test]
    fn short_label_anchors_unrelated_paths() {
        let old = Markdown::parse("[x](oldname)");
        let new = Markdown::parse("[x](newpath)");
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        assert_eq!(visible_text(&cell), "x");
        assert_eq!(targets(&cell), [("oldname", "newpath")]);
    }

    #[test]
    fn web_target_and_nearby_word_change_together() {
        let old = Markdown::parse("Read [docs](https://example.org/old) today.");
        let new = Markdown::parse("Read [docs](https://example.org/new) tomorrow.");
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        assert_eq!(visible_text(&cell), "Read docs today tomorrow.");
    }

    #[test]
    fn removing_one_link_does_not_redirect_it_to_its_neighbor() {
        let old = Markdown::parse("Read [one](a) and [two](b).");
        let new = Markdown::parse("Read one and [two](https://example.org/c).");
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        let changes: Vec<_> = cell
            .spans
            .iter()
            .filter_map(|s| {
                let Some(crate::shell::markdown::Link::Changed(change)) = &s.link else {
                    return None;
                };
                Some((s.text.as_str(), change.before.as_ref(), change.web_target()))
            })
            .collect();
        assert_eq!(
            changes,
            [
                ("one", "a", None),
                ("two", "b", Some("https://example.org/c"))
            ]
        );
    }

    #[test]
    fn changed_url_does_not_hide_a_strikethrough_removal() {
        let old = Markdown::parse("~~Deprecated~~ [guide](old)");
        let new = Markdown::parse("Deprecated [guide](new)");
        assert!(revision(&old.0[0], &new.0[0]).is_none());
    }

    #[test]
    fn moved_link_marks_removal_and_addition_separately() {
        let old = Markdown::parse("Read [one](a) and two.");
        let new = Markdown::parse("Read one and [two](b).");
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        assert_eq!(targets(&cell), [("a", ""), ("", "b")]);
    }

    #[test]
    fn swapped_targets_follow_their_labels() {
        let old = Markdown::parse("See [one](a) and [two](b).");
        let new = Markdown::parse("See [one](b) and [two](a).");
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        assert_eq!(visible_text(&cell), "See one and two.");
        assert_eq!(targets(&cell), [("a", "b"), ("b", "a")]);
    }

    #[test]
    fn label_and_target_edits_show_both_renames() {
        let old = Markdown::parse(
            "See the billing restrictions in [subscription support](docs/subscription-agents.md).",
        );
        let new = Markdown::parse(
            "See the billing restrictions in [CLI provider support](docs/cli-providers.md).",
        );
        let cell = revision(&old.0[0], &new.0[0]).unwrap();
        assert!(targets(&cell).contains(&("docs/subscription-agents.md", "docs/cli-providers.md")));
        for (kind, label) in [
            (LineKind::Removed, "subscription"),
            (LineKind::Added, "CLI provider"),
        ] {
            let side: String = cell
                .spans
                .iter()
                .filter(|s| {
                    !matches!(s.style, Style::Marker) && s.revision.is_none_or(|k| k == kind)
                })
                .map(|s| s.text.as_str())
                .collect();
            assert_eq!(
                side,
                format!("See the billing restrictions in {label} support.")
            );
        }
    }

    #[test]
    fn revisions_keep_context_once_and_replace_whole_words() {
        let before = Markdown::parse("Ship **débug** on Tuesday at 10.");
        let after = Markdown::parse("Ship **release** on Thursday at 20.");
        let merged = revision(&before.0[0], &after.0[0]).unwrap();
        let words = |kind| {
            merged
                .spans
                .iter()
                .filter(|s| s.revision == Some(kind))
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(words(LineKind::Removed), ["débug", "Tuesday", "10"]);
        assert_eq!(words(LineKind::Added), ["release", "Thursday", "20"]);
        assert_eq!(merged.spans.iter().filter(|s| s.text == "Ship ").count(), 1);
    }

    #[test]
    fn inserted_line_keeps_its_opening_word_when_the_next_line_repeats_it() {
        let before = Markdown::parse("Start.\nTry again.");
        for start in ["Try", "[Try](https://example.org)"] {
            let after = Markdown::parse(&format!(
                "Start.\n{start} logging with `--log`.\nTry again."
            ));
            let merged = revision(&before.0[0], &after.0[0]).unwrap();
            let added: String = merged
                .spans
                .iter()
                .filter(|s| s.revision == Some(LineKind::Added))
                .map(|s| s.text.as_str())
                .collect();
            assert_eq!(added.trim(), "Try logging with --log.");
        }
    }

    #[test]
    fn prose_tracks_disjoint_edits_and_a_deleted_link() {
        let before = Markdown::parse(
            "Use **old** for café. See [the guide](https://example.org). Keep `A` here.",
        );
        let after = Markdown::parse("Use **new** for café. Keep `B` here.");
        let merged = revision(&before.0[0], &after.0[0]).unwrap();
        let changed = |kind| {
            merged
                .spans
                .iter()
                .filter(|s| s.revision == Some(kind))
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
        };
        assert!(changed(LineKind::Removed).contains(&"the guide"));
        assert_eq!(changed(LineKind::Added), ["new", "B"]);
        assert!(
            merged
                .spans
                .iter()
                .any(|s| s.text == "the guide" && s.link.is_some())
        );
    }

    #[test]
    fn formatting_inside_rewritten_prose_keeps_the_surrounding_sentences() {
        let before = Markdown::parse(
            "Switch to source to inspect the original text. Copy includes indentation and line breaks.",
        );
        let after = Markdown::parse(
            "Switch to source to inspect the original text. **Copy Mermaid source** includes indentation and line breaks.",
        );
        let merged = revision(&before.0[0], &after.0[0]).unwrap();
        assert!(
            merged
                .spans
                .iter()
                .any(|s| s.text == "Copy" && s.revision == Some(LineKind::Removed))
        );
        assert!(merged.spans.iter().any(|s| s.text == "Copy Mermaid source"
            && s.revision == Some(LineKind::Added)
            && matches!(s.style, Style::Text { strong: true, .. })));
        assert_eq!(
            merged
                .spans
                .iter()
                .filter(|s| s.text.contains("original text"))
                .count(),
            1
        );
    }

    #[test]
    fn unrelated_prose_stays_separate_even_with_common_filler_words() {
        let a = Markdown::parse("For a local reproduction, launch the rebuilt application.");
        let b = Markdown::parse("For a missing model, check the records.");
        assert!(revision(&a.0[0], &b.0[0]).is_none());
    }

    #[test]
    fn repeated_formatted_opening_stays_on_the_inserted_line() {
        let a = Markdown::parse("Start.\n**Try** again.");
        let b = Markdown::parse("Start.\n**Try** logging with `--log`.\n**Try** again.");
        let merged = revision(&a.0[0], &b.0[0]).unwrap();
        let added: String = merged
            .spans
            .iter()
            .filter(|s| s.revision == Some(LineKind::Added))
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(added.trim(), "Try logging with --log.");
    }

    #[test]
    fn insertion_can_split_a_text_span_without_marking_adjacent_unicode() {
        let before = Markdown::parse("Café. Résumé.");
        let after = Markdown::parse("Café. Try `--help` now. Résumé.");
        let merged = revision(&before.0[0], &after.0[0]).unwrap();
        let added: String = merged
            .spans
            .iter()
            .filter(|s| s.revision == Some(LineKind::Added))
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(added.trim(), "Try --help now.");
    }

    #[test]
    fn revisions_preserve_structural_changes_as_separate_blocks() {
        for (a, b) in [
            ("**Old**", "New"),
            ("**Keep** this.", "Keep `new` this."),
            (
                "[Keep](https://example.org/a)",
                "[Keep](https://example.org/b) and `more`",
            ),
            ("Keep.", "Keep. ![diagram](diagram.png)"),
            (
                "[Old](https://example.org/a)",
                "[New](https://example.org/b)",
            ),
            ("- [ ] One", "- [x] Two"),
            (
                "~~~
old
~~~",
                "~~~
new
~~~",
            ),
        ] {
            assert!(revision(&Markdown::parse(a).0[0], &Markdown::parse(b).0[0]).is_none());
        }
    }

    #[test]
    fn inserting_table_rows_does_not_rewrite_unchanged_cells() {
        let mut a = Markdown::parse("| Col |\n| --- |\n| A |\n| B |");
        let mut b = Markdown::parse("| Col |\n| --- |\n| X |\n| A |\n| B |");
        compare(&mut a.0[0], &mut b.0[0]);
        for doc in [a, b] {
            let Block::Table(_, rows) = &doc.0[0] else {
                panic!("expected a table")
            };
            for cell in rows
                .iter()
                .flatten()
                .filter(|c| matches!(c.spans[0].text.as_str(), "A" | "B"))
            {
                assert_eq!(edits_in(cell), Vec::<&str>::new());
            }
        }
    }

    fn edits_in(cell: &Cell) -> Vec<&str> {
        cell.spans
            .iter()
            .flat_map(|span| {
                span.edits
                    .iter()
                    .flat_map(|edits| edits.bytes.iter().map(|range| &span.text[range.clone()]))
            })
            .collect()
    }

    #[test]
    fn markup_and_multibyte_prefixes_do_not_shift_highlights() {
        let mut before = Markdown::parse("Café **old** [docs](https://example.org) in `日本`.");
        let mut after = Markdown::parse("Café **new** [docs](https://example.net) in `中文`.");
        compare(&mut before.0[0], &mut after.0[0]);
        let (Block::Line(a), Block::Line(b)) = (&before.0[0], &after.0[0]) else {
            panic!("paragraphs")
        };
        assert_eq!(edits_in(a), ["old", "日本"]);
        assert_eq!(edits_in(b), ["new", "中文"]);
    }

    #[test]
    fn changes_in_a_fence_leave_intervening_code_alone() {
        let mut before = Markdown::parse("```rust\nlet x = 1;\n// fixed\nlet y = 2;\n```");
        let mut after = Markdown::parse("```rust\nlet x = 3;\n// fixed\nlet y = 4;\n```");
        compare(&mut before.0[0], &mut after.0[0]);
        let Block::Line(b) = &after.0[0] else {
            panic!("code")
        };
        assert_eq!(edits_in(b), ["3", "4"]);
    }
}
