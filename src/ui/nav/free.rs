//! Preferred columns count grapheme clusters. egui and the copy machinery use
//! Unicode scalar offsets, so convert only at the rendering and text boundaries.
use super::{NavKey, ZenDiffView};
use crate::ui::SourceDocument;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum LineMode {
    #[default]
    Lines,
    Free {
        preferred: usize,
        anchor: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct Cursor {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) mode: LineMode,
    pub(in crate::ui) anchor: Option<u32>,
}

impl Cursor {
    /// Inclusive Vim endpoints become a half-open scalar range on each source line.
    pub(in crate::ui) fn columns(self, line: u32, text: &str) -> Option<std::ops::Range<usize>> {
        let LineMode::Free { preferred, anchor } = self.mode else {
            return None;
        };
        let head = (self.line, preferred);
        let fixed = self.anchor.map_or(head, |n| (n, anchor));
        let (first, last) = (fixed.min(head), fixed.max(head));
        if !(first.0..=last.0).contains(&line) {
            return None;
        }
        let start = if line == first.0 {
            cell(text, first.1).start
        } else {
            0
        };
        let end = if line == last.0 {
            cell(text, last.1).end
        } else {
            text.chars().count()
        };
        Some(start..end)
    }

    pub(in crate::ui) fn block(self, text: &str) -> Option<std::ops::Range<usize>> {
        let LineMode::Free { preferred, .. } = self.mode else {
            return None;
        };
        Some(cell(text, preferred))
    }
}

fn cell(text: &str, col: usize) -> std::ops::Range<usize> {
    let mut range = 0..0;
    for g in text.graphemes(true).take(col.saturating_add(1)) {
        range = range.end..range.end + g.chars().count();
    }
    range
}

fn kind(g: &str) -> u8 {
    match g.chars().next() {
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

pub(super) fn horizontal(text: &str, col: usize, key: NavKey) -> usize {
    let last = text.graphemes(true).count().saturating_sub(1);
    let current = col.min(last);
    let mut previous = 0;
    let mut prior_kind = 0;
    match key {
        NavKey::H => current.saturating_sub(1),
        NavKey::L => (current + 1).min(last),
        NavKey::LineStart => 0,
        NavKey::LineEnd => last,
        NavKey::Word | NavKey::BackWord => {
            for (i, g) in text.graphemes(true).enumerate() {
                let k = kind(g);
                if k != 0 && k != prior_kind {
                    if i > current && key == NavKey::Word {
                        return i;
                    }
                    if i < current {
                        previous = i;
                    }
                }
                prior_kind = k;
            }
            if key == NavKey::Word { last } else { previous }
        }
        _ => current,
    }
}

pub(in crate::ui) fn source_line(
    center: &SourceDocument,
    view: ZenDiffView,
    line: u32,
) -> Option<&str> {
    match center {
        SourceDocument::None => None,
        SourceDocument::File { lines, .. } => lines
            .get(usize::try_from(line.checked_sub(1)?).ok()?)
            .map(String::as_str),
        SourceDocument::Diff { parsed, .. } => {
            let side = crate::ui::app::nav::source_side_for_view(view);
            let row = parsed.rows.iter().find(|r| r.line_no(side) == Some(line))?;
            if view == ZenDiffView::SplitBefore {
                row.left_text.as_deref()
            } else {
                row.right_text.as_deref()
            }
        }
    }
}

impl Cursor {
    pub(super) fn excerpt(
        self,
        center: &SourceDocument,
        view: ZenDiffView,
    ) -> Option<crate::shell::Excerpt> {
        if self.mode == LineMode::Lines {
            return None;
        }
        let anchor = self.anchor.unwrap_or(self.line);
        let (first, last) = (anchor.min(self.line), anchor.max(self.line));
        Some(crate::shell::Excerpt {
            start: self
                .columns(first, source_line(center, view, first)?)?
                .start,
            end: self.columns(last, source_line(center, view, last)?)?.end,
        })
    }
}
