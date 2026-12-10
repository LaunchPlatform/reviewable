//! Literal search over text cells. Knows nothing about diffs, files, or the app.
//!
//! A cell is `(row, side, text)`. The caller decides which cells exist and in
//! what order, and [`search`] returns hits in that order.

/// Whether literal search requires exact case or folds ASCII letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CaseMatching {
    /// Require exact character equality.
    Sensitive,
    /// Fold ASCII uppercase and lowercase letters.
    Insensitive,
}

/// One match: the cell it is in and its span in Unicode scalar values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextHit {
    /// Zero-based row index of the matching cell.
    pub row: usize,
    /// Pane side of the cell (`0` for single/left, `1` for right).
    pub side: u8,
    /// Inclusive start offset in Unicode scalar values.
    pub start: usize,
    /// Exclusive end offset in Unicode scalar values.
    pub end: usize,
}

/// Every match of `query` in `cells`, in cell order and left to right inside a cell.
pub fn search<'a>(
    cells: impl IntoIterator<Item = (usize, u8, &'a str)>,
    query: &str,
    case: CaseMatching,
) -> Vec<TextHit> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    for (row, side, text) in cells {
        for (start, end) in find_in_line(text, query, case) {
            hits.push(TextHit {
                row,
                side,
                start,
                end,
            });
        }
    }
    hits
}

/// Literal matches of `query` in `text`. Indexes are Unicode scalar values.
/// An empty query matches nothing. Matches do not overlap. Under
/// [`CaseMatching::Insensitive`], only ASCII letters fold.
pub fn find_in_line(text: &str, query: &str, case: CaseMatching) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    if needle.len() > hay.len() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut index = 0;
    while index + needle.len() <= hay.len() {
        let matched = hay[index..index + needle.len()]
            .iter()
            .zip(&needle)
            .all(|(left, right)| same_char(*left, *right, case));
        if matched {
            hits.push((index, index + needle.len()));
            index += needle.len();
        } else {
            index += 1;
        }
    }
    hits
}

fn same_char(left: char, right: char, case: CaseMatching) -> bool {
    match case {
        CaseMatching::Sensitive => left == right,
        CaseMatching::Insensitive => left.eq_ignore_ascii_case(&right),
    }
}

#[cfg(test)]
mod tests {
    use super::CaseMatching;
    use super::TextHit;
    use super::find_in_line;
    use super::search;

    #[test]
    fn find_start_reports_two_hits() {
        let text = "let start = left.start";
        let hits = find_in_line(text, "start", CaseMatching::Sensitive);
        assert_eq!(hits, vec![(4, 9), (17, 22)]);
        assert_eq!(&text[hits[0].0..hits[0].1], "start");
        assert_eq!(&text[hits[1].0..hits[1].1], "start");
    }

    #[test]
    fn search_keeps_cell_order_and_tags_each_hit_with_its_cell() {
        let cells = [
            (3, 1, "beta alpha"),
            (0, 0, "alpha alpha"),
            (0, 1, "no match"),
            (7, 0, "αβ alpha"),
        ];
        let hits = search(cells, "alpha", CaseMatching::Sensitive);
        let at = |row, side, start, end| TextHit {
            row,
            side,
            start,
            end,
        };
        assert_eq!(
            hits,
            vec![
                at(3, 1, 5, 10),
                at(0, 0, 0, 5),
                at(0, 0, 6, 11),
                at(7, 0, 3, 8),
            ]
        );
    }

    #[test]
    fn search_folds_ascii_case_only_when_asked() {
        let cells = [(0, 0, "Alpha ALPHA alpha"), (1, 0, "ÉCOLE école")];
        assert_eq!(search(cells, "alpha", CaseMatching::Sensitive).len(), 1);
        assert_eq!(search(cells, "alpha", CaseMatching::Insensitive).len(), 3);
        let accented = search(cells, "école", CaseMatching::Insensitive);
        assert_eq!(accented.len(), 1);
        assert_eq!((accented[0].row, accented[0].start), (1, 6));
    }

    #[test]
    fn search_skips_an_empty_query_and_does_not_overlap() {
        let cells = [(0, 0, "aaaa")];
        assert_eq!(search(cells, "", CaseMatching::Insensitive), Vec::new());
        let hits = search(cells, "aa", CaseMatching::Sensitive);
        assert_eq!(
            hits.iter().map(|hit| hit.start).collect::<Vec<_>>(),
            vec![0, 2]
        );
    }
}
