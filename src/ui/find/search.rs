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

/// Matches and the deduplicated cell texts that produced them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchMatches {
    /// Every match in cell order, left to right within each cell.
    pub hits: Vec<TextHit>,
    /// Distinct matching cell texts, indexed by [`Self::line_for_hit`].
    pub line_texts: Vec<String>,
    /// Index into [`Self::line_texts`] for each entry in [`Self::hits`].
    pub line_for_hit: Vec<usize>,
}

impl SearchMatches {
    /// Borrow the matching cell text for hit `index`.
    #[must_use]
    pub fn label(&self, index: usize) -> &str {
        self.line_for_hit
            .get(index)
            .and_then(|&line| self.line_texts.get(line))
            .map_or("", String::as_str)
    }
}

/// Every match of `query` in `cells`, in cell order and left to right inside a cell.
pub fn search<'a>(
    cells: impl IntoIterator<Item = (usize, u8, &'a str)>,
    query: &str,
    case: CaseMatching,
) -> Vec<TextHit> {
    let mut hits = Vec::new();
    let Some(mut prepared) = PreparedQuery::new(query, case) else {
        return hits;
    };
    for (row, side, text) in cells {
        prepared.find_into(text, row, side, &mut hits);
    }
    hits
}

/// Every match of `query` in `cells`, capturing each matching cell's text in
/// the same pass so callers do not need to re-scan the source per hit.
pub fn search_with_lines<'a>(
    cells: impl IntoIterator<Item = (usize, u8, &'a str)>,
    query: &str,
    case: CaseMatching,
) -> SearchMatches {
    let mut out = SearchMatches::default();
    let Some(mut prepared) = PreparedQuery::new(query, case) else {
        return out;
    };
    for (row, side, text) in cells {
        let before = out.hits.len();
        prepared.find_into(text, row, side, &mut out.hits);
        let added = out.hits.len() - before;
        if added > 0 {
            let line_index = out.line_texts.len();
            out.line_texts.push(text.to_owned());
            out.line_for_hit
                .resize(out.line_for_hit.len() + added, line_index);
        }
    }
    out
}

/// Literal matches of `query` in `text`. Indexes are Unicode scalar values.
/// An empty query matches nothing. Matches do not overlap. Under
/// [`CaseMatching::Insensitive`], only ASCII letters fold.
pub fn find_in_line(text: &str, query: &str, case: CaseMatching) -> Vec<(usize, usize)> {
    let Some(mut prepared) = PreparedQuery::new(query, case) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    prepared.find_spans(text, |start, end| hits.push((start, end)));
    hits
}

/// Query state hoisted outside the per-line search loop.
struct PreparedQuery<'a> {
    raw: &'a str,
    case: CaseMatching,
    needle_chars: usize,
    needle: Vec<char>,
    hay_buf: Vec<char>,
}

impl<'a> PreparedQuery<'a> {
    fn new(raw: &'a str, case: CaseMatching) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let needs_chars = matches!(case, CaseMatching::Insensitive) && !raw.is_ascii();
        let (needle, needle_chars) = if needs_chars {
            let chars: Vec<char> = raw.chars().collect();
            let len = chars.len();
            (chars, len)
        } else {
            (Vec::new(), raw.chars().count())
        };
        Some(Self {
            raw,
            case,
            needle_chars,
            needle,
            hay_buf: Vec::new(),
        })
    }

    fn find_into(&mut self, text: &str, row: usize, side: u8, out: &mut Vec<TextHit>) {
        self.find_spans(text, |start, end| {
            out.push(TextHit {
                row,
                side,
                start,
                end,
            });
        });
    }

    fn find_spans(&mut self, text: &str, mut push: impl FnMut(usize, usize)) {
        // ASCII case folding preserves UTF-8 byte lengths, so any match requires
        // the haystack to have at least as many bytes as the query.
        if text.len() < self.raw.len() {
            return;
        }
        match self.case {
            CaseMatching::Sensitive => {
                if text.is_ascii() {
                    let len = self.raw.len();
                    for (start, _) in text.match_indices(self.raw) {
                        push(start, start + len);
                    }
                    return;
                }
                let mut prev_byte = 0;
                let mut prev_char = 0;
                for (byte_start, _) in text.match_indices(self.raw) {
                    prev_char += text[prev_byte..byte_start].chars().count();
                    let start = prev_char;
                    let end = start + self.needle_chars;
                    push(start, end);
                    prev_byte = byte_start + self.raw.len();
                    prev_char = end;
                }
            }
            CaseMatching::Insensitive if self.raw.is_ascii() => {
                let hay = text.as_bytes();
                let needle = self.raw.as_bytes();
                let limit = hay.len() - needle.len();
                let ascii_text = text.is_ascii();
                let mut prev_byte = 0;
                let mut prev_char = 0;
                let mut index = 0;
                while index <= limit {
                    if hay[index..index + needle.len()].eq_ignore_ascii_case(needle) {
                        let start = if ascii_text {
                            index
                        } else {
                            // Every ASCII byte is a standalone UTF-8 scalar value,
                            // so `index` is guaranteed to lie on a char boundary.
                            prev_char += text[prev_byte..index].chars().count();
                            prev_byte = index + needle.len();
                            let hit_start = prev_char;
                            prev_char += needle.len();
                            hit_start
                        };
                        push(start, start + needle.len());
                        index += needle.len();
                    } else {
                        index += 1;
                    }
                }
            }
            CaseMatching::Insensitive => {
                self.hay_buf.clear();
                self.hay_buf.extend(text.chars());
                let nlen = self.needle.len();
                if nlen > self.hay_buf.len() {
                    return;
                }
                let mut index = 0;
                while index + nlen <= self.hay_buf.len() {
                    let matched = self.hay_buf[index..index + nlen]
                        .iter()
                        .zip(&self.needle)
                        .all(|(left, right)| left.eq_ignore_ascii_case(right));
                    if matched {
                        push(index, index + nlen);
                        index += nlen;
                    } else {
                        index += 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CaseMatching;
    use super::TextHit;
    use super::find_in_line;
    use super::search;
    use super::search_with_lines;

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

    #[test]
    fn search_with_lines_captures_labels_and_handles_unicode_case_folding() {
        let cells = [
            (0, 0, "let café = ALPHA + alpha;"),
            (1, 0, "no match here"),
            (2, 1, "ÉCOLE école éCoLe"),
        ];
        let ascii = search_with_lines(cells, "alpha", CaseMatching::Insensitive);
        assert_eq!(ascii.hits.len(), 2);
        assert_eq!(ascii.line_texts.len(), 1);
        assert_eq!(ascii.label(0), "let café = ALPHA + alpha;");
        assert_eq!(ascii.label(1), "let café = ALPHA + alpha;");
        assert_eq!(ascii.hits[0].start, 11);
        assert_eq!(ascii.hits[0].end, 16);
        assert_eq!(ascii.hits[1].start, 19);
        assert_eq!(ascii.hits[1].end, 24);

        let accented = search_with_lines(cells, "école", CaseMatching::Insensitive);
        assert_eq!(accented.hits.len(), 2);
        assert_eq!(accented.line_texts.len(), 1);
        assert_eq!(accented.label(0), "ÉCOLE école éCoLe");
        assert_eq!(accented.hits[0].start, 6);
        assert_eq!(accented.hits[0].end, 11);
        assert_eq!(accented.hits[1].start, 12);
        assert_eq!(accented.hits[1].end, 17);

        let sensitive = search_with_lines(cells, "alpha", CaseMatching::Sensitive);
        assert_eq!(sensitive.hits.len(), 1);
        assert_eq!(sensitive.hits[0].start, 19);
        assert_eq!(sensitive.label(0), "let café = ALPHA + alpha;");

        let empty = search_with_lines(cells, "", CaseMatching::Insensitive);
        assert_eq!(empty.hits, Vec::new());
        assert_eq!(empty.line_texts, Vec::<String>::new());
    }
}
