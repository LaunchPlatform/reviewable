//! The abbreviated GitHub patch can map unchanged lines between revisions.
//! It is not an exhaustive list of locations the review API accepts.
use super::{Failure, State, Worker};
use crate::diff::DiffLine;
use std::sync::Arc;

pub(super) type Map = std::collections::HashMap<String, Ranges>;
pub(super) type Job = Worker<Result<Map, Failure>>;

/// Owned by the active details. Parking or replacing them disconnects both
/// workers, so a delayed result can never land on a different comparison.
#[derive(Default)]
pub(super) struct Load {
    pub download: Option<Job>,
    pub worker: Option<Job>,
}

impl State {
    pub(super) fn start_ranges(&mut self, ctx: &egui::Context) {
        let Some(pull) = self.current() else { return };
        if pull.status == super::PullStatus::Unavailable
            || (!pull.trusted && !self.approved_once)
            || self.pending_review.is_some()
        {
            return;
        }
        let target = pull.into();
        let (Some(details), Some(api)) = (&mut self.details, &self.repositories) else {
            return;
        };
        if details.changes.review_ranges.get().is_some() || details.ranges.worker.is_some() {
            return;
        }
        let repo = self.repo.clone();
        let api = Arc::clone(api);
        let download = details.ranges.download.take();
        details.ranges.worker =
            Worker::start("validate-review-ranges", ctx.clone(), move |cancel| {
                super::github::validate_ranges(&api, &repo, &target, download, cancel)
            })
            .ok();
    }

    pub(super) fn poll_ranges(&mut self) {
        if let Some(d) = self.details.as_mut()
            && let Some(Ok(Ok(map))) = Worker::poll(&mut d.ranges.worker)
        {
            // Publish only validated ranges. An absent map with no worker
            // leaves the draft editable and offers a range-only retry.
            let _ = d.changes.review_ranges.set(map);
        }
    }
}

use crate::shell::{LineOrigin, ReviewDraft};

#[derive(Clone, Default)]
pub(super) struct Ranges {
    context: Vec<Context>,
    original: Vec<(u32, u32)>,
    current: Vec<(u32, u32)>,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
#[derive(Clone)]
struct Context {
    first: u32,
    last: u32,
    right: u32,
}

impl Ranges {
    pub(super) fn from_patch(lines: &[DiffLine]) -> Self {
        let mut ranges = Self::default();
        let mut original = true;
        let mut current = true;
        for line in lines {
            if line.hunk_break || line.kind == crate::diff::LineKind::Hunk {
                original = true;
                current = true;
            }
            for (number, first, hunks) in [
                (line.old_no, &mut original, &mut ranges.original),
                (line.new_no, &mut current, &mut ranges.current),
            ] {
                if let Some(n) = number {
                    if !*first && let Some(last) = hunks.last_mut() {
                        last.1 = n;
                    } else {
                        hunks.push((n, n));
                    }
                    *first = false;
                }
            }
            let (Some(old), Some(new)) = (line.old_no, line.new_no) else {
                continue;
            };
            if !line.hunk_break
                && let Some(span) = ranges.context.last_mut()
                && span.last.checked_add(1) == Some(old)
                && span.right.checked_add(old - span.first) == Some(new)
            {
                span.last = old;
            } else {
                ranges.context.push(Context {
                    first: old,
                    last: old,
                    right: new,
                });
            }
        }
        ranges
    }

    fn contains(&self, draft: &ReviewDraft) -> bool {
        let hunks = if draft.lines.is_base() {
            &self.original
        } else {
            &self.current
        };
        let i = hunks.partition_point(|&(_, end)| end < draft.start_line);
        hunks
            .get(i)
            .is_some_and(|&(a, b)| a <= draft.start_line && b >= draft.end_line)
    }

    /// Only suggest an unambiguous intersection. Never change the submitted
    /// range unless the reviewer explicitly picks it.
    pub(super) fn suggestion(&self, draft: &ReviewDraft) -> Option<(u32, u32)> {
        if draft.reply_to.is_some() {
            return None;
        }
        let hunks = if draft.lines.is_base() {
            &self.original
        } else {
            &self.current
        };
        let i = hunks.partition_point(|&(_, end)| end < draft.start_line);
        let &(first, last) = hunks.get(i)?;
        if first > draft.end_line
            || hunks
                .get(i + 1)
                .is_some_and(|&(start, _)| start <= draft.end_line)
        {
            return None;
        }
        let clipped = (draft.start_line.max(first), draft.end_line.min(last));
        (clipped != (draft.start_line, draft.end_line)).then_some(clipped)
    }
}

impl super::Changes {
    pub(super) fn ranges_for(&self, i: usize) -> Option<&Ranges> {
        self.review_ranges.get()?.get(&self.files.get(i)?.path)
    }

    pub(super) fn outside_patch(&self, i: usize, draft: &ReviewDraft) -> bool {
        draft.reply_to.is_none() && !self.ranges_for(i).is_some_and(|r| r.contains(draft))
    }

    // Translate only a wholly unchanged run. A left-side selection that
    // includes deletions and context must keep both original coordinates.
    pub(super) fn review_target(&self, i: usize, draft: &mut ReviewDraft) {
        if !draft.lines.is_base() {
            return;
        }
        let Some(Ranges { context: spans, .. }) = self.ranges_for(i) else {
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

#[test]
fn suggest_only_the_selected_part_of_a_single_github_hunk() {
    // PR #122, src/ui/app/nav.rs at 53a518a.
    let patch = "@@ -1939,7 +1944,10 @@ impl ReviewApp
 return;
 }
 let on_lines
-if on_lines
+if on_lines
+    && selection
+    && range
+{
 ensure_zen_draft
 return;
 }
@@ -1948,8 +1956,18 @@ impl ReviewApp
 .as_ref()
 .is_some_and
 {";
    let ranges = Ranges::from_patch(&crate::diff::parse_unified(patch).lines);
    let select = |a, b, origin: LineOrigin| {
        let draft = ReviewDraft::from_lines(
            "src/ui/app/nav.rs",
            a,
            b,
            u8::from(!origin.is_base()),
            origin,
        );
        ranges.suggestion(&draft)
    };
    assert_eq!(select(1943, 1955, LineOrigin::Review), Some((1944, 1953)));
    assert_eq!(select(1955, 1947, LineOrigin::Review), Some((1947, 1953)));
    assert_eq!(select(1944, 1953, LineOrigin::Review), None);
    assert_eq!(select(1943, 1957, LineOrigin::Review), None);
    assert_eq!(select(1954, 1955, LineOrigin::Review), None);
    assert_eq!(select(1938, 1946, LineOrigin::Base), Some((1939, 1945)));
}

#[cfg(test)]
mod parity;
