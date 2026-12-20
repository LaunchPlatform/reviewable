//! Keep unfinished line reviews attached to their comparison and file.
use super::{revision, session};

#[derive(Default)]
pub(in crate::ui) struct LocalReviews {
    current: Option<revision::Sources>,
    comparisons: std::collections::HashMap<revision::Sources, LocalReview>,
    parked: std::collections::HashMap<String, crate::shell::ReviewDraft>,
}

#[derive(Default)]
struct LocalReview {
    comments: Vec<crate::shell::ReviewComment>,
    drafts: std::collections::HashMap<String, crate::shell::ReviewDraft>,
}

impl crate::ui::ReviewApp {
    pub(super) fn sync_local_reviews(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let Some(path) = session::selected_path(session) else {
            return;
        };
        let reviews = &mut self.local_reviews;
        let sources = session.sources();
        let changed = reviews.current.as_ref() != Some(&sources);
        if !changed
            && self
                .draft
                .as_ref()
                .map_or_else(|| !reviews.parked.contains_key(path), |d| d.path == path)
        {
            return;
        }
        if let Some(mut draft) = self.draft.take()
            && draft.has_text()
        {
            draft.source = crate::shell::DraftSource::Pointer;
            reviews.parked.insert(draft.path.clone(), draft);
        }
        if changed {
            if let Some(previous) = reviews.current.replace(sources) {
                let active = LocalReview {
                    comments: std::mem::take(&mut self.comments),
                    drafts: std::mem::take(&mut reviews.parked),
                };
                if !active.comments.is_empty() || !active.drafts.is_empty() {
                    reviews.comparisons.insert(previous, active);
                }
            }
            if let Some(restored) = reviews
                .current
                .as_ref()
                .and_then(|key| reviews.comparisons.remove(key))
            {
                self.comments = restored.comments;
                reviews.parked = restored.drafts;
            }
        }
        self.draft = reviews.parked.remove(path);
        self.review_flags = crate::ui::ReviewFlags::default();
    }
}
