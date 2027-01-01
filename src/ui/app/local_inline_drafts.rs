//! Keep unfinished annotation drafts attached to their comparison and file.
use super::{revision, session};

#[derive(Default)]
pub(in crate::ui) struct LocalInlineDrafts {
    current: Option<revision::IndexRevisions>,
    comparisons: std::collections::HashMap<revision::IndexRevisions, Drafts>,
    parked: std::collections::HashMap<String, crate::shell::InlineDraft>,
}

type Drafts = std::collections::HashMap<String, crate::shell::InlineDraft>;

impl crate::ui::ReviewApp {
    pub(super) fn sync_local_inline_drafts(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let Some(path) = session::selected_path(session) else {
            return;
        };
        let drafts = &mut self.local_inline_drafts;
        let sources = session.sources();
        let changed = drafts.current.as_ref() != Some(&sources);
        if !changed
            && self
                .draft
                .as_ref()
                .map_or_else(|| !drafts.parked.contains_key(path), |d| d.path == path)
        {
            return;
        }
        if let Some(mut draft) = self.draft.take()
            && draft.has_text()
        {
            draft.source = crate::shell::DraftSource::Pointer;
            drafts.parked.insert(draft.path.clone(), draft);
        }
        if changed {
            if let Some(previous) = drafts.current.replace(sources) {
                let active = std::mem::take(&mut drafts.parked);
                if !active.is_empty() {
                    drafts.comparisons.insert(previous, active);
                }
            }
            if let Some(restored) = drafts
                .current
                .as_ref()
                .and_then(|key| drafts.comparisons.remove(key))
            {
                drafts.parked = restored;
            }
        }
        self.draft = drafts.parked.remove(path);
        self.inline_draft_flags = crate::ui::InlineDraftFlags::default();
    }
}
