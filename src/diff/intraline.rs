//! Word edits on paired split rows, in egui character coordinates.

use super::{LineKind, SplitRow};
use gix::diff::blob::{Algorithm, Diff, InternedInput};
use std::collections::HashMap;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Intraline {
    removed: HashMap<u32, Vec<Range<usize>>>,
    added: HashMap<u32, Vec<Range<usize>>>,
}

impl Intraline {
    pub(super) fn new(rows: &[SplitRow], cancel: &super::AtomicBool) -> Self {
        let mut result = Self::default();
        for row in rows {
            if row.left_kind != Some(LineKind::Removed) || row.right_kind != Some(LineKind::Added) {
                continue;
            }
            let (Some(old), Some(new), Some(left), Some(right)) = (
                row.left_no,
                row.right_no,
                row.left_text.as_deref(),
                row.right_text.as_deref(),
            ) else {
                continue;
            };
            if cancel.load(super::Ordering::Relaxed) {
                return Self::default();
            }
            let (removed, added) = changes(left, right);
            if !removed.is_empty() {
                result.removed.insert(old, removed);
            }
            if !added.is_empty() {
                result.added.insert(new, added);
            }
        }
        result
    }

    pub(crate) fn ranges(&self, kind: LineKind, line: u32) -> &[Range<usize>] {
        match kind {
            LineKind::Removed => self.removed.get(&line),
            LineKind::Added => self.added.get(&line),
            _ => None,
        }
        .map_or(&[], Vec::as_slice)
    }
}

// Skip the token diff on huge generated lines. Even there, a single small
// change can be isolated by stripping common ends in linear space/time.
const MAX_DIFF_BYTES: usize = 16 * 1024;
const MAX_EDITS: usize = 128;

pub(crate) fn changes(left: &str, right: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut record = |old: Range<usize>, new: Range<usize>| {
        if !old.is_empty() {
            removed.push(old);
        }
        if !new.is_empty() {
            added.push(new);
        }
    };
    if left.len() + right.len() > MAX_DIFF_BYTES {
        let (old, new) = trim(left, right);
        record(old, new);
    } else {
        for ((a, old), (b, new)) in word_pairs(left, right) {
            let (del, add) = trim(&left[old.clone()], &right[new.clone()]);
            record(a + del.start..a + del.end, b + add.start..b + add.end);
        }
    }
    (removed, added)
}

type WordRange = (usize, Range<usize>);

/// Starting character column and whole words in UTF-8 bytes, retaining empty sides for insertions and deletions.
pub(crate) fn word_pairs(left: &str, right: &str) -> Vec<(WordRange, WordRange)> {
    if left.len() + right.len() > MAX_DIFF_BYTES {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    let mut input = InternedInput::default();
    let mut before = vec![(0, 0)];
    let mut after = vec![(0, 0)];
    input.update_before(words(left, &mut before));
    input.update_after(words(right, &mut after));
    let diff = Diff::compute(Algorithm::Myers, &input);
    let mut hunks = diff.hunks().peekable();

    while let Some(mut hunk) = hunks.next() {
        // Don't break a phrase into individual highlights at every space.
        while let Some(next) = hunks.next_if(|next| {
            let gap = hunk.before.end..next.before.start;
            slice(left, &before, gap).1.trim().is_empty()
        }) {
            hunk.before.end = next.before.end;
            hunk.after.end = next.after.end;
        }
        if pairs.len() == MAX_EDITS {
            return Vec::new();
        }

        let bytes = |offsets: &[(usize, usize)], range: Range<u32>| {
            (
                offsets[crate::idx(range.start)].1,
                offsets[crate::idx(range.start)].0..offsets[crate::idx(range.end)].0,
            )
        };
        pairs.push((bytes(&before, hunk.before), bytes(&after, hunk.after)));
    }
    pairs
}

fn words<'a>(text: &'a str, offsets: &mut Vec<(usize, usize)>) -> impl Iterator<Item = &'a str> {
    let mut byte = 0;
    let mut column = 0;
    text.split_word_bounds().inspect(move |word| {
        byte += word.len();
        column += word.chars().count();
        offsets.push((byte, column));
    })
}

fn slice<'a>(text: &'a str, offsets: &[(usize, usize)], range: Range<u32>) -> (usize, &'a str) {
    let (start, column) = offsets[crate::idx(range.start)];
    let (end, _) = offsets[crate::idx(range.end)];
    (column, &text[start..end])
}

// Refine a replacement within a word without splitting combining characters.
fn trim(left: &str, right: &str) -> (Range<usize>, Range<usize>) {
    let common = left
        .graphemes(true)
        .zip(right.graphemes(true))
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum::<usize>();
    let start = left[..common].chars().count();
    let suffix = left[common..]
        .graphemes(true)
        .rev()
        .zip(right[common..].graphemes(true).rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.chars().count())
        .sum::<usize>();
    (
        start..left.chars().count() - suffix,
        start..right.chars().count() - suffix,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_unified;

    #[test]
    fn separated_edits_keep_shared_text_and_use_character_columns() {
        let parsed = parse_unified("@@ -42 +57 @@\n-🦀 old and cold!\n+🦀 fresh and warm!\n");
        assert_eq!(
            parsed.intraline.ranges(LineKind::Removed, 42),
            &[2..5, 10..14]
        );
        assert_eq!(
            parsed.intraline.ranges(LineKind::Added, 57),
            &[2..7, 12..16]
        );
    }

    #[test]
    fn insertions_and_deletions_only_mark_the_changed_side() {
        let (old, new) = changes("call(x)", "call(x, y)");
        assert_eq!(old, Vec::<Range<usize>>::new());
        assert_eq!(new, vec![6..9]);
        assert_eq!(changes("call(x, y)", "call(x)"), (new, old));
    }

    #[test]
    fn groups_replaced_phrases_around_unchanged_words() {
        let (old, new) = changes("one two and cat", "red fox and dog");
        assert_eq!(old, vec![0..7, 12..15]);
        assert_eq!(new, old);
    }

    #[test]
    fn unpaired_lines_do_not_borrow_from_another_hunk() {
        let parsed = parse_unified("@@ -1 +1,0 @@\n-a cat\n@@ -5,0 +5 @@\n+a dog");
        assert_eq!(*parsed.intraline, Intraline::default());
    }

    #[test]
    fn isolates_a_single_change_in_a_long_identifier_and_keeps_graphemes_whole() {
        let prefix = "x".repeat(20_000);
        let (old, new) = changes(
            &format!("{prefix}e\u{301}tail"),
            &format!("{prefix}e\u{300}tail"),
        );
        assert_eq!(old, vec![20_000..20_002]);
        assert_eq!(new, old);
    }
}
