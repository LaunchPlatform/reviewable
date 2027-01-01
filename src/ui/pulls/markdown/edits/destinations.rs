//! Attach the same change to both labels so the word matcher can retain
//! their shared text. URLs never participate in paragraph matching.
use super::{Cell, align};
use crate::shell::markdown::{Link, UrlChange};
use std::sync::Arc;

pub(super) fn comparison(a: &Cell, b: &Cell) -> Option<(Cell, Cell)> {
    fn urls(cell: &Cell) -> Vec<&str> {
        cell.destinations.iter().map(|d| d.url.as_ref()).collect()
    }
    fn labels(cell: &Cell) -> impl Iterator<Item = String> {
        cell.destinations.iter().map(|d| {
            cell.spans[d.label.clone()]
                .iter()
                .map(|s| s.text.as_str())
                .collect()
        })
    }
    let (left, right) = (urls(a), urls(b));
    if left == right {
        return None;
    }
    let same_text = super::visible_text(a) == super::visible_text(b);
    let mut annotated = None;
    // A destination can move from one label to another. Prefer the label
    // sequence when it is stable, even if two targets have traded places.
    let pairs = if labels(a).eq(labels(b)) {
        (0..left.len()).map(|i| (Some(i), Some(i))).collect()
    } else {
        align(left, right)
    };
    for (i, j) in pairs {
        if let (Some(i), Some(j)) = (i, j)
            && a.destinations[i].url == b.destinations[j].url
        {
            continue;
        }
        // Inserted or deleted prose already shows the changed label.
        if !same_text && (i.is_none() || j.is_none()) {
            continue;
        }
        let (old, new) = annotated.get_or_insert_with(|| (a.clone(), b.clone()));
        let before = i
            .map(|k| Arc::clone(&a.destinations[k].url))
            .unwrap_or_default();
        let after = j
            .map(|k| Arc::clone(&b.destinations[k].url))
            .unwrap_or_default();
        let link = Link::Changed(Arc::new(change(before, after)));
        for (cell, index) in [(old, i), (new, j)] {
            if let Some(index) = index {
                for span in &mut cell.spans[cell.destinations[index].label.clone()] {
                    span.link = Some(link.clone());
                }
            }
        }
    }
    annotated
}

fn change(before: Arc<str>, after: Arc<str>) -> UrlChange {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for ((_, old), (_, new)) in crate::diff::word_pairs(&before, &after) {
        if !old.is_empty() {
            removed.push(old);
        }
        if !new.is_empty() {
            added.push(new);
        }
    }
    // The bounded word matcher can decline very large edits.
    if removed.is_empty() && added.is_empty() {
        removed.push(0..before.len());
        added.push(0..after.len());
    }
    UrlChange {
        before,
        after,
        removed,
        added,
    }
}
