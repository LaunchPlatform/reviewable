//! Compact a pair of parsed tables on the preview worker.
use super::{Cell, LineKind, Revision, Style, revise_cell};
use crate::shell::markdown::Span;
use gix::diff::blob::{Algorithm, Diff, InternedInput};
use pulldown_cmark::Alignment;
use std::mem::take;

type Pair = (Option<usize>, Option<usize>);

// Keep exact matches anchored. Pair replacements only inside each unmatched run.
fn align(old: Vec<Vec<String>>, new: Vec<Vec<String>>) -> Vec<Pair> {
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
    let headers = |row: &[Cell]| row.iter().map(|c| vec![text(c)]).collect();
    let columns = align(headers(old.first()?), headers(new.first()?));
    if columns
        .iter()
        .any(|&(a, b)| matches!((a,b), (Some(i),Some(j)) if left[i] != right[j]))
    {
        return None;
    }
    let mut rows = align_rows(old, new, &columns);
    // Bound the cross product of a tall table and a wide one.
    if rows.len() * columns.len() > 2048 {
        return None;
    }
    let changed = |&(i, j): &Pair, &(x, y): &Pair| {
        i.zip(x).map(|(r, c)| &old[r][c]) != j.zip(y).map(|(r, c)| &new[r][c])
    };
    let mut keep = vec![false; columns.len()];
    rows.retain(|row| {
        let mut edited = false;
        for (column, visible) in columns.iter().zip(&mut keep) {
            if changed(row, column) {
                edited = true;
                *visible = true;
            }
        }
        edited || row.0 == Some(0)
    });
    if !keep.contains(&true) {
        return None;
    }
    // Keep the first shared column for row identity even after a leading insertion.
    if let Some(label) = columns.iter().position(|(a, b)| a.is_some() && b.is_some()) {
        keep[label] = true;
    }
    let visible: Vec<_> = columns
        .into_iter()
        .zip(keep)
        .filter_map(|(c, k)| k.then_some(c))
        .collect();
    let alignments = visible
        .iter()
        .map(|&(a, b)| match b {
            Some(j) => right[j],
            None => left[a.expect("removed column")],
        })
        .collect();
    let mut result = Vec::new();
    for (i, j) in rows {
        let mut row = Vec::new();
        for &(x, y) in &visible {
            let before = i.zip(x).map(|(r, c)| take(&mut old[r][c]));
            let after = j.zip(y).map(|(r, c)| take(&mut new[r][c]));
            row.push(merge_cell(before, after));
        }
        result.push(row);
    }
    Some(Revision::Table(alignments, result))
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

    fn compact(old: &str, new: &str) -> Vec<Vec<Cell>> {
        let mut a = Markdown::parse(old);
        let mut b = Markdown::parse(new);
        let Some(Revision::Table(_, rows)) = Revision::merge(&mut a.0[0], &mut b.0[0]) else {
            panic!("expected a compact table")
        };
        rows
    }

    #[test]
    fn leading_column_changes_keep_row_labels_and_omit_unchanged_fields() {
        let small = "| Name | Count |\n| --- | --- |\n| A | 1 |\n| B | 2 |";
        let large =
            "| Status | Name | Count |\n| --- | --- | --- |\n| OK | A | 1 |\n| Fail | B | 2 |";
        for (old, new, kind) in [
            (small, large, LineKind::Added),
            (large, small, LineKind::Removed),
        ] {
            let rows = compact(old, new);
            assert_eq!(rows.len(), 3);
            for (row, (status, label)) in
                rows.iter()
                    .zip([("Status", "Name"), ("OK", "A"), ("Fail", "B")])
            {
                assert_eq!(row.len(), 2);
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
            let rows = compact(before, after);
            assert_eq!(rows.len(), 3);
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
