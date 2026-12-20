//! Review positions come from GitHub's PR patch. The viewer independently
//! rebuilds a full-file diff, which can include extra context and different edits.
use crate::diff::{DiffLine, LineKind};
use crate::shell::{LineOrigin, ReviewDraft};

#[derive(Clone, Default)]
pub(super) struct Ranges {
    base: Vec<Span>,
    head: Vec<Span>,
}

#[derive(Clone)]
struct Span {
    first: u32,
    last: u32,
    // Present only on unchanged base lines. GitHub addresses them on the right.
    context: Option<u32>,
}

impl Ranges {
    pub(super) fn from_patch(lines: &[DiffLine]) -> Self {
        let mut ranges = Self::default();
        let mut new_hunk = true;
        let mut previous = LineKind::Hunk;
        for line in lines {
            new_hunk |= line.hunk_break || line.kind == LineKind::Hunk;
            if let Some(old) = line.old_no {
                if !line.hunk_break
                    && line.kind == previous
                    && let Some(span) = ranges.base.last_mut()
                {
                    span.last = old;
                } else {
                    ranges.base.push(Span {
                        first: old,
                        last: old,
                        context: line.new_no,
                    });
                }
            }
            if let Some(new) = line.new_no {
                if !new_hunk && let Some(span) = ranges.head.last_mut() {
                    span.last = new;
                } else {
                    ranges.head.push(Span {
                        first: new,
                        last: new,
                        context: None,
                    });
                }
                new_hunk = false;
            }
            previous = line.kind;
        }
        ranges
    }

    fn resolve(&self, draft: &mut ReviewDraft) -> Result<(), String> {
        let (start, end) = (draft.start_line, draft.end_line);
        let spans = if draft.lines.is_base() {
            &self.base
        } else {
            &self.head
        };
        let i = spans.partition_point(|span| span.last < start);
        let Some(span) = spans
            .get(i)
            .filter(|span| span.first <= start && end <= span.last)
        else {
            if draft.lines.is_base()
                && let Some(deleted) = spans
                    .iter()
                    .skip(i)
                    .take(2)
                    .find(|s| s.first <= end && s.context.is_none())
            {
                return Err(format!(
                    "Select just the deleted lines L{}–{} to keep this draft, or select context on the right.",
                    deleted.first.max(start),
                    deleted.last.min(end)
                ));
            }
            return Err("Select lines within one GitHub diff hunk to keep this draft. Extra file context is outside the patch.".into());
        };
        if let Some(right) = span.context {
            draft.start_line = right + (start - span.first);
            draft.end_line = right + (end - span.first);
            draft.lines = LineOrigin::Review;
            draft.side = 1;
        }
        Ok(())
    }
}

impl super::Changes {
    pub(super) fn review_target(&self, i: usize, draft: &mut ReviewDraft) -> Result<(), String> {
        // GitHub can omit large patches. Let the API validate those selections.
        if let Some(ranges) = self.review_ranges.get(i).and_then(Option::as_ref) {
            ranges.resolve(draft)?;
        }
        Ok(())
    }
}
