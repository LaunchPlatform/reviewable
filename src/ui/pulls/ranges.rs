//! The abbreviated GitHub patch can map unchanged lines between revisions.
//! It is not an exhaustive list of locations the review API accepts.
use crate::diff::DiffLine;
use crate::shell::{LineOrigin, ReviewDraft};

#[derive(Clone, Default)]
pub(super) struct Ranges(Vec<Context>);

#[derive(Clone)]
struct Context {
    first: u32,
    last: u32,
    right: u32,
}

impl Ranges {
    pub(super) fn from_patch(lines: &[DiffLine]) -> Self {
        let mut spans = Vec::<Context>::new();
        for line in lines {
            let (Some(old), Some(new)) = (line.old_no, line.new_no) else {
                continue;
            };
            if !line.hunk_break
                && let Some(span) = spans.last_mut()
                && span.last.checked_add(1) == Some(old)
                && span.right.checked_add(old - span.first) == Some(new)
            {
                span.last = old;
            } else {
                spans.push(Context {
                    first: old,
                    last: old,
                    right: new,
                });
            }
        }
        Self(spans)
    }
}

impl super::Changes {
    // Translate only a wholly unchanged run. A left-side selection that
    // includes deletions and context must keep both original coordinates.
    pub(super) fn review_target(&self, i: usize, draft: &mut ReviewDraft) {
        if !draft.lines.is_base() {
            return;
        }
        let Some(Some(Ranges(spans))) = self.review_ranges.get(i) else {
            return;
        };
        let idx = spans.partition_point(|s| s.last < draft.start_line);
        if let Some(span) = spans.get(idx)
            && span.first <= draft.start_line
            && draft.end_line <= span.last
        {
            draft.start_line = span.right + (draft.start_line - span.first);
            draft.end_line = span.right + (draft.end_line - span.first);
            draft.lines = LineOrigin::Review;
            draft.side = 1;
        }
    }
}
