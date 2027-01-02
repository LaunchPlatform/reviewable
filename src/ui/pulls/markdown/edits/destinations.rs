//! Attach the same change to both labels so the word matcher can retain
//! their shared text. URLs never participate in paragraph matching.
use super::{Cell, align};
use crate::shell::markdown::{Link, UrlChange};
use std::sync::Arc;

// Equal rendered text gives us an exact correspondence, even when a link
// disappears and the parser folds its label into a neighboring plain span.
// Walk both sets of UTF-8 boundaries and retain the After side's formatting.
pub(super) fn unchanged_text(a: &Cell, b: &Cell) -> Option<Cell> {
    fn target(cell: &Cell, index: usize) -> Option<&Arc<str>> {
        cell.destinations
            .iter()
            .find(|d| d.label.contains(&index))
            .map(|d| &d.url)
    }
    if a.destinations.is_empty() && b.destinations.is_empty() {
        return None;
    }
    let mut result = Cell {
        indent: b.indent,
        quote: b.quote,
        ..Cell::default()
    };
    let mut i = 0;
    let mut left = 0;
    let mut changed = false;
    for (j, new) in b.spans.iter().enumerate() {
        let mut right = 0;
        while right < new.text.len() {
            let old = a.spans.get(i)?;
            let len = (old.text.len() - left).min(new.text.len() - right);
            if old.style != new.style {
                return None;
            }
            let mut span = super::prose::fragment(new, &new.text[right..right + len], None);
            let (from, to) = (target(a, i), target(b, j));
            if from != to {
                span.link = Some(Link::Changed(Arc::new(change(
                    from.cloned().unwrap_or_default(),
                    to.cloned().unwrap_or_default(),
                ))));
                changed = true;
            } else if old.link != new.link {
                return None;
            }
            if len > 0 {
                result.spans.push(span);
            }
            right += len;
            left += len;
            if left == old.text.len() {
                i += 1;
                left = 0;
            }
        }
    }
    changed.then_some(result)
}

// If prose also changed, anchor matching labels first. Pair renamed links
// only inside the remaining gaps, never across a retained label.
pub(super) fn comparison(a: &Cell, b: &Cell) -> Option<(Cell, Cell)> {
    fn labels(cell: &Cell) -> Vec<String> {
        cell.destinations
            .iter()
            .map(|d| {
                cell.spans[d.label.clone()]
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect()
            })
            .collect()
    }
    if a.destinations.is_empty() || b.destinations.is_empty() {
        return None;
    }
    let mut annotated = None;
    for (i, j) in align(labels(a), labels(b)) {
        let (Some(i), Some(j)) = (i, j) else { continue };
        let (before, after) = (&a.destinations[i], &b.destinations[j]);
        if before.url == after.url {
            continue;
        }
        let (old, new) = annotated.get_or_insert_with(|| (a.clone(), b.clone()));
        let link = Link::Changed(Arc::new(change(
            Arc::clone(&before.url),
            Arc::clone(&after.url),
        )));
        for (cell, target) in [(old, before), (new, after)] {
            for span in &mut cell.spans[target.label.clone()] {
                span.link = Some(link.clone());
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
