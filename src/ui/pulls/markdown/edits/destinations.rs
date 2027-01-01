//! Expose changed inline targets to the same word comparison as their labels.
//! Never turn a relative path or a composite diff into a clickable URL.
use super::{Cell, Style, align};
use crate::shell::markdown::Span;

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
    let mut old = Vec::new();
    let mut new = Vec::new();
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
        old.extend(i);
        new.extend(j);
    }
    (!old.is_empty() || !new.is_empty()).then(|| (expand(a, old), expand(b, new)))
}

fn expand(cell: &Cell, indices: Vec<usize>) -> Cell {
    let mut result = cell.clone();
    for i in indices.into_iter().rev() {
        let target = &cell.destinations[i];
        for span in &mut result.spans[target.label.clone()] {
            span.link = None;
        }
        result.spans.insert(
            target.label.end,
            Span {
                text: format!(" ({})", target.url),
                style: Style::Code,
                link: None,
                edits: None,
                revision: None,
            },
        );
    }
    result.destinations.clear();
    result
}
