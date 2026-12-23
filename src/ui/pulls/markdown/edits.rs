//! Compare visible text on the preview worker. Markdown delimiters, link
//! destinations and escapes don't occupy columns in a rendered paragraph.
use super::{Block, Cell, Style};
use crate::{
    diff::{LineKind, word_changes},
    shell::markdown::Edits,
    ui::{appearance::Shade, text_view::edit_color},
};
use std::ops::Range;

/// A source row and its corresponding rendered block can have different
/// character offsets. Only compare compatible blocks and cells.
pub(in crate::ui::pulls) fn compare(before: &mut Block, after: &mut Block) {
    match (before, after) {
        (Block::Line(a), Block::Line(b)) if a.code_block == b.code_block => compare_cells(a, b),
        (Block::Table(_, a), Block::Table(_, b)) => {
            for (old, new) in a.iter_mut().zip(b) {
                for (left, right) in old.iter_mut().zip(new) {
                    compare_cells(left, right);
                }
            }
        }
        _ => {}
    }
}

fn compare_cells(a: &mut Cell, b: &mut Cell) {
    let text = |cell: &Cell| {
        cell.spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
    };
    let (old, new) = (text(a), text(b));
    if old == new {
        return;
    }
    let (removed, added) = word_changes(&old, &new);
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
    ui: &egui::Ui,
    job: &mut egui::text::LayoutJob,
    start: usize,
    offset: usize,
    kind: LineKind,
    ranges: &[Range<usize>],
) {
    if ranges.is_empty() {
        return;
    }
    let fill = edit_color(kind, Shade::current(ui));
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
