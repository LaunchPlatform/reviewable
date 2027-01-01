//! Expose changed inline targets to the same word comparison as their labels.
//! Never turn a relative path or a composite diff into a clickable URL.
use super::{Cell, Style, align};
use crate::shell::markdown::Span;

pub(super) fn comparison(a: &Cell, b: &Cell) -> Option<(Cell, Cell)> {
    let urls = |cell: &Cell| {
        cell.destinations
            .iter()
            .map(|d| d.url.clone())
            .collect::<Vec<_>>()
    };
    let (left, right) = (urls(a), urls(b));
    if left == right {
        return None;
    }
    let same_text = super::visible_text(a) == super::visible_text(b);
    let mut old = Vec::new();
    let mut new = Vec::new();
    for (i, j) in align(left, right) {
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
