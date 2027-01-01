//! Source selection for code intelligence. Only one active comparison is retained.
use crate::symbols::SymbolIndex;
use crate::ui::RepositorySession;
use crate::ui::SourceDocument;
use crate::ui::inspection::InspectionSource;

#[derive(PartialEq, Eq, Hash)]
pub(super) struct IndexRevisions {
    pub(super) current: Option<String>,
    pub(super) before: Option<String>,
}

impl RepositorySession {
    pub(in crate::ui) fn index_oid(&self) -> Option<&str> {
        match self.center {
            SourceDocument::Diff { .. } => Some(&self.head_oid),
            SourceDocument::None => self.suspended_revision.as_deref(),
            SourceDocument::File { .. } => None,
        }
    }

    pub(in crate::ui) fn before_oid(&self) -> Option<&str> {
        if self.three_dot {
            self.branch_merge_base_oid.as_deref()
        } else {
            Some(&self.base_oid)
        }
    }

    pub(super) fn sources(&self) -> IndexRevisions {
        IndexRevisions {
            current: self.index_oid().map(String::from),
            before: self
                .index_oid()
                .and_then(|_| self.before_oid())
                .map(String::from),
        }
    }

    /// A matching line does not prove that the enclosing scope, imports or
    /// declarations still agree with the file that the worker indexed.
    pub(super) fn worktree_changed(&self, index: &SymbolIndex) -> bool {
        let SourceDocument::File {
            path,
            blob: Some(blob),
            ..
        } = &self.center
        else {
            return false;
        };
        match index.source_blob_id(path) {
            Some(id) => !blob.matches(id),
            None => !index.truncated && matches!(blob, crate::worktree::LoadedBlob::Source { .. }),
        }
    }

    pub(in crate::ui) fn index_for(&self, pane: InspectionSource) -> Option<&SymbolIndex> {
        match pane {
            InspectionSource::After | InspectionSource::File => {
                if let SourceDocument::File {
                    path,
                    blob: Some(blob),
                    ..
                } = &self.center
                    && self
                        .index
                        .source_blob_id(path)
                        .is_none_or(|id| !blob.matches(id))
                {
                    return None;
                }
                self.index_ready.then_some(&self.index)
            }
            InspectionSource::Before => self.before_index.as_deref(),
        }
    }

    pub(in crate::ui) fn source_path<'a>(
        &'a self,
        pane: InspectionSource,
        path: &'a str,
    ) -> &'a str {
        if pane == InspectionSource::Before {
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

impl crate::ui::ReviewApp {
    /// Keep the current path as the UI key for a rename. The address uses
    /// the path as it was spelled in the tree that supplied the lines.
    pub(in crate::ui) fn pin_review_address(&self, draft: &mut crate::shell::InlineDraft) {
        let Some(session) = &self.session else {
            return;
        };
        if !matches!(session.center, SourceDocument::Diff { .. }) {
            return;
        }
        let deleted = session
            .changes
            .iter()
            .any(|change| change.path == draft.path && change.status == "D");
        let (oid, path) = if draft.source_side.is_before() || deleted {
            let Some(before) = session.before_oid() else {
                return;
            };
            (
                before,
                session.source_path(InspectionSource::Before, &draft.path),
            )
        } else {
            (session.head_oid.as_str(), draft.path.as_str())
        };
        if !oid.is_empty() && !crate::git::is_empty_tree(oid) {
            draft.address = crate::symbols::line_note_address(
                Some(oid),
                path,
                draft.start_line,
                draft.end_line,
            );
        }
    }
}
