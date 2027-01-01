//! Match rendered words independently of Markdown boundaries. Keep each
//! revision's styling on its own text and verify all retained formatting.
use super::{Block, Cell, LineKind, Style, visible_text};
use crate::shell::markdown::Span;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

fn prose(block: &Block) -> Option<&Cell> {
    let Block::Line(cell) = block else {
        return None;
    };
    (!cell.code_block
        && cell.spans.len() <= 128
        && cell.spans.iter().all(|s| {
            matches!(
                s.style,
                Style::Text { .. } | Style::Code | Style::Marker | Style::Task(_)
            )
        }))
    .then_some(cell)
}

fn fragment(span: &Span, text: &str, revision: Option<LineKind>) -> Span {
    Span {
        text: text.into(),
        style: span.style.clone(),
        link: span.link.clone(),
        revision,
        edits: None,
    }
}

fn empty(cell: &Cell) -> Cell {
    Cell {
        indent: cell.indent,
        quote: cell.quote,
        ..Cell::default()
    }
}

struct Run<'a> {
    spans: &'a [Span],
    start: usize,
}

impl<'a> Run<'a> {
    fn new(cell: &'a Cell) -> Self {
        Self {
            spans: &cell.spans,
            start: 0,
        }
    }

    // The word diff gives ordered UTF-8 boundaries in the concatenated text.
    fn take(&mut self, range: Range<usize>, kind: Option<LineKind>, out: &mut Cell) {
        while let Some((span, rest)) = self.spans.split_first() {
            if self.start >= range.end {
                break;
            }
            let end = self.start + span.text.len();
            let from = range.start.saturating_sub(self.start);
            let to = range.end.min(end) - self.start;
            if from < to {
                out.spans.push(fragment(span, &span.text[from..to], kind));
            }
            if end > range.end {
                break;
            }
            self.start = end;
            self.spans = rest;
        }
    }
}

type Edit = (Range<usize>, Range<usize>);

// Respect line boundaries when a new sentence starts like the following
// sentence. A word diff alone may choose the other copy of a repeated prefix.
fn whole_lines(short: &Cell, long: &Cell) -> Option<Edit> {
    let extra = long.spans.len().checked_sub(short.spans.len())?;
    if extra == 0 {
        return None;
    }
    let common = short
        .spans
        .iter()
        .zip(&long.spans)
        .take_while(|(a, b)| a == b)
        .count();
    let first = short.spans[..common]
        .iter()
        .rposition(|s| s.text == " ")
        .map_or(0, |i| i + 1);
    let end = first + extra;
    if short.spans[first..] != long.spans[end..] {
        return None;
    }
    let start: usize = short.spans[..first].iter().map(|s| s.text.len()).sum();
    let len: usize = long.spans[first..end].iter().map(|s| s.text.len()).sum();
    Some((start..start, start..start + len))
}

// Recover a formatting change within a longer edit (e.g. "Copy" becomes
// "**Copy Mermaid source**"). Give equal styles the same token class so
// unchanged words with different formatting appear on both sides.
fn styled_edits(a: &Cell, b: &Cell) -> Vec<Edit> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};
    use unicode_segmentation::UnicodeSegmentation;

    fn tokens<'a>(
        cell: &'a Cell,
        styles: &mut Vec<&'a Style>,
    ) -> (Vec<(usize, &'a str)>, Vec<usize>) {
        let mut words = Vec::new();
        let mut offsets = vec![0];
        let mut offset = 0;
        for span in &cell.spans {
            let id = styles
                .iter()
                .position(|s| **s == span.style)
                .unwrap_or_else(|| {
                    styles.push(&span.style);
                    styles.len() - 1
                });
            for word in span.text.split_word_bounds() {
                words.push((id, word));
                offset += word.len();
                offsets.push(offset);
            }
        }
        (words, offsets)
    }

    let mut styles = Vec::new();
    let (old, left) = tokens(a, &mut styles);
    let (new, right) = tokens(b, &mut styles);
    let mut input = InternedInput::default();
    input.update_before(old.into_iter());
    input.update_after(new.into_iter());
    let diff = Diff::compute(Algorithm::Myers, &input);
    diff.hunks()
        .map(|h| {
            (
                left[crate::idx(h.before.start)]..left[crate::idx(h.before.end)],
                right[crate::idx(h.after.start)]..right[crate::idx(h.after.end)],
            )
        })
        .collect()
}

fn changes(a: &Cell, b: &Cell, old: &str, new: &str) -> Vec<Edit> {
    if let Some(pair) = whole_lines(a, b) {
        return vec![pair];
    }
    if let Some((insert, remove)) = whole_lines(b, a) {
        return vec![(remove, insert)];
    }
    let pairs = crate::diff::word_pairs(old, new)
        .into_iter()
        .map(|((_, a), (_, b))| (a, b));
    coalesce(old, new, pairs)
}

fn coalesce(old: &str, new: &str, pairs: impl Iterator<Item = Edit>) -> Vec<Edit> {
    let mut edits: Vec<Edit> = Vec::new();
    for (left, right) in pairs {
        // Avoid alternating colors on incidental words inside a rewrite.
        // Keep independent small substitutions (such as dates) distinct.
        if let Some((prev_old, prev_new)) = edits.last_mut()
            && prev_old.start < prev_old.end
            && prev_new.start < prev_new.end
            && !left.is_empty()
            && !right.is_empty()
            && old[prev_old.end..left.start].split_whitespace().count() <= 1
            && (old[prev_old.clone()].contains(' ')
                || new[prev_new.clone()].contains(' ')
                || old[left.clone()].contains(' ')
                || new[right.clone()].contains(' '))
        {
            prev_old.end = left.end;
            prev_new.end = right.end;
        } else {
            edits.push((left, right));
        }
    }
    edits
}

fn letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

fn context(
    cell: &Cell,
) -> impl Iterator<Item = (char, &Style, &Option<crate::shell::markdown::Link>)> {
    cell.spans
        .iter()
        .filter(move |s| s.revision != Some(LineKind::Added))
        .flat_map(|s| s.text.chars().map(|c| (c, &s.style, &s.link)))
}

pub(super) fn merge(a: &Cell, b: &Cell) -> Option<(usize, Cell)> {
    if !super::compatible_cells(a, b) {
        return None;
    }
    if let Some((left, right)) = super::destinations::comparison(a, b) {
        // Only rendered words establish a match. A shared URL prefix can
        // otherwise pair unrelated blocks, or a long path drown out a short label.
        let (old, new) = (visible_text(a), visible_text(b));
        let score = if old == new {
            letters(&old).max(1)
        } else {
            let edits = changes(a, b, &old, &new);
            if edits.is_empty() {
                return None;
            }
            let (kept, longest, merged) = compose(a, b, &new, edits)?;
            // An altered web link alone is not evidence of shared prose.
            if !merged
                .spans
                .iter()
                .any(|s| s.revision.is_none() && s.link.is_none() && letters(&s.text) > 0)
            {
                return None;
            }
            similarity(kept, longest, &old, &new)?
        };
        return merge_text(&left, &right, Some(score));
    }
    merge_text(a, b, None)
}

const LONG_MATCH: usize = 32;

fn similarity(kept: usize, longest: usize, old: &str, new: &str) -> Option<usize> {
    (kept > 0 && (longest >= LONG_MATCH || kept * 3 >= letters(old).min(letters(new))))
        .then_some(kept)
}

fn merge_text(a: &Cell, b: &Cell, score: Option<usize>) -> Option<(usize, Cell)> {
    let (old, new) = (visible_text(a), visible_text(b));
    if old == new {
        return None;
    }
    let edits = changes(a, b, &old, &new);
    if edits.is_empty() {
        return None;
    }
    // A few scattered words of boilerplate do not make two paragraphs
    // related. A long contiguous passage is strong evidence on its own.
    let (kept, longest, merged) = compose(a, b, &new, edits)?;
    let kept = score.or_else(|| similarity(kept, longest, &old, &new))?;
    if context(a).eq(context(&merged)) {
        return Some((kept, separate_replacements(merged)));
    }
    // Repeated words can align to a different style. Try matching like
    // spans first, then require a strong anchor for mixed style changes.
    if let Some(cell) = super::revise_cell(a, b) {
        return Some((kept, cell));
    }
    let pairs = styled_edits(a, b);
    if pairs.is_empty() || pairs.len() > 128 {
        return None;
    }
    let edits = coalesce(&old, &new, pairs.into_iter());
    let (kept, longest, merged) = compose(a, b, &new, edits)?;
    if longest < LONG_MATCH || !context(a).eq(context(&merged)) {
        return None;
    }
    Some((kept, separate_replacements(merged)))
}

fn compose(a: &Cell, b: &Cell, new: &str, edits: Vec<Edit>) -> Option<(usize, usize, Cell)> {
    let mut merged = empty(b);
    let mut left = Run::new(a);
    let mut right = Run::new(b);
    let mut cursor = 0;
    let mut kept = 0;
    let mut longest = 0;
    for (remove, add) in edits {
        let shared = letters(&new[cursor..add.start]);
        kept += shared;
        longest = longest.max(shared);
        right.take(cursor..add.start, None, &mut merged);
        cursor = add.end;
        left.take(remove, Some(LineKind::Removed), &mut merged);
        right.take(add, Some(LineKind::Added), &mut merged);
    }
    right.take(cursor..new.len(), None, &mut merged);
    let tail = letters(&new[cursor..]);
    kept += tail;
    longest = longest.max(tail);
    if merged.spans.iter().any(|s| {
        s.revision.is_some()
            && matches!(
                s.style,
                Style::Marker | Style::Task(_) | Style::Text { strike: true, .. }
            )
    }) {
        return None;
    }
    Some((kept, longest, merged))
}

fn separate_replacements(merged: Cell) -> Cell {
    let mut result = empty(&merged);
    for span in merged.spans {
        if span.revision == Some(LineKind::Added)
            && let Some(last) = result.spans.last()
            && last.revision == Some(LineKind::Removed)
            && !last.text.ends_with(char::is_whitespace)
            && !span.text.starts_with(char::is_whitespace)
        {
            result.spans.push(Span {
                text: " ".into(),
                style: Style::Marker,
                link: None,
                revision: None,
                edits: None,
            });
        }
        result.spans.push(span);
    }
    result
}

pub(super) fn revision(before: &Block, after: &Block) -> Option<Cell> {
    merge(prose(before)?, prose(after)?).map(|(_, cell)| cell)
}

fn whole(cell: &Cell, kind: Option<LineKind>) -> Cell {
    let mut result = empty(cell);
    result.spans = cell
        .spans
        .iter()
        .map(|s| fragment(s, &s.text, kind))
        .collect();
    result
}

// A pure paragraph split or join changes layout, not words. Compare
// styled characters with one plain space at each paragraph boundary.
fn reflow(old: &[&Cell], new: &[&Cell]) -> bool {
    fn targets<'a>(cells: &'a [&Cell]) -> impl Iterator<Item = &'a str> {
        cells
            .iter()
            .flat_map(|cell| cell.destinations.iter().map(|d| d.url.as_ref()))
    }
    if old.iter().chain(new).any(|cell| {
        cell.quote.is_some()
            || cell.indent != 0
            || cell
                .spans
                .iter()
                .any(|span| !matches!(span.style, Style::Text { heading: None, .. } | Style::Code))
    }) {
        return false;
    }
    let space = Style::Text {
        strong: false,
        emphasis: false,
        heading: None,
        strike: false,
    };
    let boundary = (' ', &space, &None);
    let left = old
        .iter()
        .flat_map(|cell| context(cell).chain(std::iter::once(boundary)));
    let right = new
        .iter()
        .flat_map(|cell| context(cell).chain(std::iter::once(boundary)));
    left.eq(right) && targets(old).eq(targets(new))
}

// Git may express a moved paragraph break as a deletion in one row
// and an insertion in the next. Keep their navigation targets separate.
pub(super) fn moved_break(before: &[Block], after: &[Block]) -> Option<[Cell; 2]> {
    let [a, b] = before else { return None };
    let [c, d] = after else { return None };
    let old = [prose(a)?, prose(b)?];
    let new = [prose(c)?, prose(d)?];
    reflow(&old, &new).then(|| new.map(|cell| whole(cell, None)))
}

// Maximize retained text without crossing matches or pairing by position.
// Bound the quadratic work and leave large or structural hunks in source order.
pub(super) fn group(before: &[Block], after: &[Block], cancel: &AtomicBool) -> Option<Vec<Cell>> {
    let (m, n) = (before.len(), after.len());
    if m == 0 || n == 0 || m * n > 64 {
        return None;
    }
    let old = before.iter().map(prose).collect::<Option<Vec<_>>>()?;
    let new = after.iter().map(prose).collect::<Option<Vec<_>>>()?;
    if reflow(&old, &new) {
        return Some(new.iter().map(|cell| whole(cell, None)).collect());
    }
    let mut scores = vec![vec![0; n + 1]; m + 1];
    let mut pairs: Vec<Vec<Option<Cell>>> = Vec::new();
    for (i, a) in old.iter().enumerate() {
        let mut row = Vec::new();
        for (j, b) in new.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut best = scores[i][j + 1].max(scores[i + 1][j]);
            let candidate = if a == b {
                Some((letters(&visible_text(a)), whole(b, None)))
            } else {
                merge(a, b)
            };
            let matched = candidate.and_then(|(weight, cell)| {
                let score = scores[i][j] + weight;
                if score <= best {
                    return None;
                }
                best = score;
                Some(cell)
            });
            scores[i + 1][j + 1] = best;
            row.push(matched);
        }
        pairs.push(row);
    }
    if scores[m][n] == 0 {
        return None;
    }
    let mut result = Vec::new();
    let (mut i, mut j) = (m, n);
    while i > 0 || j > 0 {
        if i > 0
            && j > 0
            && let Some(cell) = pairs[i - 1][j - 1].take()
        {
            result.push(cell);
            i -= 1;
            j -= 1;
        } else if j > 0 && scores[i][j] == scores[i][j - 1] {
            j -= 1;
            result.push(whole(new[j], Some(LineKind::Added)));
        } else {
            i -= 1;
            result.push(whole(old[i], Some(LineKind::Removed)));
        }
    }
    result.reverse();
    Some(result)
}
