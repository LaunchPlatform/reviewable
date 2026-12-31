//! Merge a pair of parsed tables on the preview worker.
use super::{Cell, LineKind, Revision, Style, revise_cell};
use crate::shell::markdown::Span;
use gix::diff::blob::{Algorithm, Diff, InternedInput};
use pulldown_cmark::Alignment;
use std::collections::HashMap;
use std::mem::take;

type Pair = (Option<usize>, Option<usize>);

// Keep exact matches anchored. Pair replacements only inside each unmatched run.
fn align<T: Eq + std::hash::Hash + Default>(old: Vec<T>, new: Vec<T>) -> Vec<Pair> {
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

fn text(cell: &Cell) -> String {
    cell.spans.iter().map(|s| s.text.as_str()).collect()
}

// Retain duplicate keys as ambiguous so they cannot be mistaken for new names.
fn positions(values: impl Iterator<Item = String>) -> HashMap<String, Option<usize>> {
    let mut result = HashMap::new();
    for (i, value) in values.enumerate() {
        if !value.is_empty() {
            result
                .entry(value)
                .and_modify(|index| *index = None)
                .or_insert(Some(i));
        }
    }
    result
}

// A new column next to a rename makes positional pairing ambiguous. Match
// unmatched headers only when a strict majority of shared rows agree. Count
// a value once per row and only when it identifies a unique column on both sides.
fn align_columns(old: &[Vec<Cell>], new: &[Vec<Cell>]) -> Vec<Pair> {
    let before: Vec<_> = old[0].iter().map(text).collect();
    let mut after: Vec<_> = new[0].iter().map(text).collect();
    if before == after {
        return (0..before.len()).map(|i| (Some(i), Some(i))).collect();
    }
    let left = positions(before.iter().cloned());
    let right = positions(after.iter().cloned());
    let Some((x, y)) = before
        .iter()
        .find_map(|name| (*left.get(name)?).zip(*right.get(name)?))
    else {
        return align(before, after);
    };
    let labels =
        |rows: &[Vec<Cell>], col: usize| positions(rows[1..].iter().map(|r| text(&r[col])));
    let new_labels = labels(new, y);
    let mut votes = HashMap::new();
    let mut shared = 0;
    for (label, i) in labels(old, x) {
        let (Some(i), Some(&Some(j))) = (i, new_labels.get(&label)) else {
            continue;
        };
        shared += 1;
        let candidates = positions(new[j + 1].iter().map(text));
        for (value, col) in positions(old[i + 1].iter().map(text)) {
            if let (Some(a), Some(&Some(b))) = (col, candidates.get(&value)) {
                *votes.entry((a, b)).or_insert(0) += 1;
            }
        }
    }
    // Never let an inferred rename jump across a shared header. Otherwise
    // the sequence diff can prefer several guesses to an exact match.
    let anchors: Vec<_> = left
        .iter()
        .filter_map(|(name, &i)| i.zip(*right.get(name)?))
        .collect();
    for ((i, j), count) in votes {
        if count * 2 > shared
            && left.get(&before[i]) == Some(&Some(i))
            && right.get(&after[j]) == Some(&Some(j))
            && !left.contains_key(&after[j])
            && !right.contains_key(&before[i])
            && anchors.iter().all(|&(x, y)| (x < i) == (y < j))
        {
            after[j].clone_from(&before[i]);
        }
    }
    align(before, after)
}

fn align_rows(old: &[Vec<Cell>], new: &[Vec<Cell>], columns: &[Pair]) -> Vec<Pair> {
    // Compare only shared columns so inserting a column doesn't shift row matches.
    let keys = |rows: &[Vec<Cell>], indices: Vec<usize>| {
        rows[1..]
            .iter()
            .map(|row| indices.iter().map(|&i| text(&row[i])).collect())
            .collect::<Vec<Vec<String>>>()
    };
    let shared = columns.iter().filter_map(|&(a, b)| a.zip(b));
    let (a, b) = shared.unzip();
    let mut before = keys(old, a);
    let mut after = keys(new, b);
    // An insertion next to an edit has no exact row match. Prefer stable
    // labels when they're unambiguous, otherwise compare complete rows.
    let unique_labels = |rows: &[Vec<String>]| {
        let mut seen = std::collections::HashSet::new();
        rows.iter().all(|row| {
            row.first()
                .is_some_and(|key| !key.is_empty() && seen.insert(key))
        })
    };
    if unique_labels(&before) && unique_labels(&after) {
        for row in before.iter_mut().chain(&mut after) {
            row.truncate(1);
        }
    }
    let body = align(before, after);
    let mut rows = vec![(Some(0), Some(0))];
    rows.extend(
        body.into_iter()
            .map(|(a, b)| (a.map(|i| i + 1), b.map(|j| j + 1))),
    );
    rows
}

pub(super) fn merge(
    left: &[Alignment],
    old: &mut [Vec<Cell>],
    right: &[Alignment],
    new: &mut [Vec<Cell>],
    targets: impl Iterator<Item = Pair>,
) -> Option<Revision> {
    // Images refer to separate per-document source lists. Keep both originals
    // for those and for changes to alignment that inline marks cannot express.
    if old
        .iter()
        .chain(new.iter())
        .flatten()
        .flat_map(|c| &c.spans)
        .any(|s| matches!(s.style, Style::Image { .. }))
    {
        return None;
    }
    if old.is_empty() || new.is_empty() {
        return None;
    }
    let columns = align_columns(old, new);
    if columns
        .iter()
        .any(|&(a, b)| matches!((a,b), (Some(i),Some(j)) if left[i] != right[j]))
    {
        return None;
    }
    let rows = align_rows(old, new, &columns);
    // Bound the cross product of a tall table and a wide one.
    if rows.len() * columns.len() > 2048 {
        return None;
    }
    let alignments = columns
        .iter()
        .map(|&(a, b)| match b {
            Some(j) => right[j],
            None => left[a.expect("removed column")],
        })
        .collect();
    let mut result = Vec::new();
    let mut old_positions = vec![0; old.len()];
    let mut new_positions = vec![0; new.len()];
    for (index, (i, j)) in rows.into_iter().enumerate() {
        if let Some(r) = i {
            old_positions[r] = index;
        }
        if let Some(r) = j {
            new_positions[r] = index;
        }
        let mut row = Vec::new();
        for &(x, y) in &columns {
            let before = i.zip(x).map(|(r, c)| take(&mut old[r][c]));
            let after = j.zip(y).map(|(r, c)| take(&mut new[r][c]));
            row.push(merge_cell(before, after));
        }
        result.push(row);
    }
    let positions = targets
        .map(|(i, j)| {
            i.and_then(|r| old_positions.get(r))
                .into_iter()
                .chain(j.and_then(|r| new_positions.get(r)))
                .copied()
                .min()
                .unwrap_or(0)
        })
        .collect();
    Some(Revision::Table(alignments, result, positions))
}

fn merge_cell(before: Option<Cell>, after: Option<Cell>) -> Cell {
    if let (Some(a), Some(b)) = (&before, &after) {
        if a == b {
            return after.expect("matched cell");
        }
        if let Some(cell) = revise_cell(a, b) {
            return cell;
        }
    }
    // Different markup, links or span counts need both formatted values.
    let mut cell = Cell::default();
    for (value, kind) in [(before, LineKind::Removed), (after, LineKind::Added)] {
        let Some(mut value) = value else { continue };
        if !cell.spans.is_empty() {
            cell.spans.push(Span {
                text: " ".into(),
                style: Style::Marker,
                link: None,
                revision: None,
                edits: None,
            });
        }
        if value.spans.is_empty() {
            value.spans.push(Span {
                text: "∅".into(),
                style: Style::Marker,
                link: None,
                revision: None,
                edits: None,
            });
        }
        for span in &mut value.spans {
            span.revision = Some(kind);
        }
        cell.spans.append(&mut value.spans);
    }
    cell
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::markdown::Markdown;

    fn merged(old: &str, new: &str) -> Vec<Vec<Cell>> {
        let mut a = Markdown::parse(old);
        let mut b = Markdown::parse(new);
        let Some(Revision::Table(_, rows, _)) =
            Revision::merge(&mut a.0[0], &mut b.0[0], std::iter::empty())
        else {
            panic!("expected one merged table")
        };
        rows
    }

    #[test]
    fn inferred_renames_cannot_displace_an_exact_header() {
        let rows = merged(
            "| ID | Keep | Owner | Wait |\n| --- | --- | --- | --- |\n| A | US | Sam | 5 |",
            "| ID | Lead | Delay | Keep |\n| --- | --- | --- | --- |\n| A | Sam | 5 | US |",
        );
        for (row, value) in rows.iter().zip(["Keep", "US"]) {
            let cells: Vec<_> = row.iter().filter(|cell| text(cell) == value).collect();
            assert_eq!(cells.len(), 1, "{value}");
            assert_eq!(cells[0].spans[0].revision, None);
        }
    }

    #[test]
    fn mixed_changes_pair_the_renamed_column_with_its_original_values() {
        use LineKind::{Added, Removed};
        let old = "| Channel | Owner | Wait | Region | Ticket |
| --- | --- | --- | --- | --- |
| Canary | Sam | 5 min | US | R1 |
| Beta | Alex | 20 min | EU | R2 |
| Pilot | Kim | 1 hour | EU | R3 |
| Stable | Riley | 1 day | Global | R4 |
";
        let new = "| Channel | Build | Lead | Wait | Region |
| --- | --- | --- | --- | --- |
| Canary | rc.3 | Sam | 10 min | US |
| Preview | rc.2 | Jo | 15 min | UK |
| Beta | rc.2 | Alex | 20 min | APAC |
| Stable | rc.1 | Morgan | 1 day | Global |
";
        let rows = merged(old, new);
        let headers: Vec<_> = rows[0].iter().map(text).collect();
        assert_eq!(
            headers,
            ["Channel", "Build", "Owner Lead", "Wait", "Region", "Ticket"]
        );
        let labels: Vec<_> = rows.iter().skip(1).map(|r| text(&r[0])).collect();
        assert_eq!(labels, ["Canary", "Preview", "Beta", "Pilot", "Stable"]);
        let marks = |r: usize, c: usize| {
            rows[r][c]
                .spans
                .iter()
                .filter_map(|s| s.revision)
                .collect::<Vec<_>>()
        };
        assert_eq!(marks(0, 2), [Removed, Added]);
        assert!(marks(1, 2).is_empty() && marks(3, 2).is_empty());
        assert_eq!(marks(1, 1), [Added]);
        assert_eq!(marks(3, 5), [Removed]);
        assert_eq!(marks(2, 0), [Added]);
        assert_eq!(marks(4, 0), [Removed]);
        assert!(rows[2][5].spans.is_empty() && rows[4][1].spans.is_empty());
        for (r, c) in [(1, 3), (3, 4), (5, 2)] {
            assert_eq!(marks(r, c), [Removed, Added]);
        }
        let reverse = merged(new, old);
        assert_eq!(text(&reverse[0][2]), "Lead Owner");
        assert_eq!(text(&reverse[1][2]), "Sam");
    }

    #[test]
    fn unchanged_machines_separate_the_added_and_removed_rows() {
        let old = "| Platform | Theme |\n| --- | --- |\n| Linux | Dark |\n| macOS | Light |\n| Windows | Dark |\n| Linux VM | Light |";
        let new = old
            .replace("| macOS", "| Steam Deck | Dark |\n| macOS")
            .replace("| Linux VM | Light |", "");
        let rows = merged(old, &new);
        let names: Vec<_> = rows.iter().map(|row| text(&row[0])).collect();
        assert_eq!(
            names,
            [
                "Platform",
                "Linux",
                "Steam Deck",
                "macOS",
                "Windows",
                "Linux VM"
            ]
        );
        for (i, row) in rows.iter().enumerate() {
            let expected = match i {
                2 => Some(LineKind::Added),
                5 => Some(LineKind::Removed),
                _ => None,
            };
            assert!(row.iter().all(|cell| cell.spans[0].revision == expected));
        }
    }

    #[test]
    fn leading_column_changes_keep_row_labels_and_unchanged_fields() {
        let small = "| Name | Count |\n| --- | --- |\n| A | 1 |\n| B | 2 |";
        let large =
            "| Status | Name | Count |\n| --- | --- | --- |\n| OK | A | 1 |\n| Fail | B | 2 |";
        for (old, new, kind) in [
            (small, large, LineKind::Added),
            (large, small, LineKind::Removed),
        ] {
            let rows = merged(old, new);
            assert_eq!(rows.len(), 3);
            for (row, (status, label)) in
                rows.iter()
                    .zip([("Status", "Name"), ("OK", "A"), ("Fail", "B")])
            {
                assert_eq!(row.len(), 3);
                assert_eq!(row[2].spans[0].revision, None);
                assert_eq!(text(&row[0]), status);
                assert_eq!(row[0].spans[0].revision, Some(kind));
                assert_eq!(text(&row[1]), label);
                assert_eq!(row[1].spans[0].revision, None);
            }
        }
    }

    #[test]
    fn inserted_row_does_not_displace_adjacent_inline_edit() {
        let old = "| Name | Count |\n| --- | --- |\n| B | 2 |\n| A | 1 |";
        let new = "| Name | Count |\n| --- | --- |\n| X | 0 |\n| B | 3 |\n| A | 1 |";
        for (before, after, kind) in [(old, new, LineKind::Added), (new, old, LineKind::Removed)] {
            let rows = merged(before, after);
            assert_eq!(rows.len(), 4);
            assert_eq!(text(&rows[3][0]), "A");
            assert_eq!(text(&rows[1][0]), "X");
            assert!(rows[1].iter().all(|c| c.spans[0].revision == Some(kind)));
            assert_eq!(text(&rows[2][0]), "B");
            assert_eq!(rows[2][0].spans[0].revision, None);
            let changes: Vec<_> = rows[2][1]
                .spans
                .iter()
                .filter_map(|s| s.revision.map(|k| (s.text.as_str(), k)))
                .collect();
            assert!(changes.contains(&("3", kind)));
            assert_eq!(changes.len(), 2);
        }
    }
}
