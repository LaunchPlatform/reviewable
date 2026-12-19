//! Pinned revisions and side-specific paths used to render a comparison.
use crate::ui::Session;
use crate::ui::explain::ExplainPane;

impl Session {
    pub(in crate::ui) fn before_oid(&self) -> Option<&str> {
        if self.three_dot {
            self.branch_merge_base_oid.as_deref()
        } else {
            Some(&self.base_oid)
        }
    }

    pub(in crate::ui) fn source_path<'a>(&'a self, pane: ExplainPane, path: &'a str) -> &'a str {
        if pane == ExplainPane::Before {
            self.changes
                .iter()
                .find(|change| change.path == path)
                .and_then(|change| change.old_path.as_deref())
                .unwrap_or(path)
        } else {
            path
        }
    }
}
