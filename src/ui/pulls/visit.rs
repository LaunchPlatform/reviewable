//! A tab visit names a remote path and comparison. File indices and global
//! hunk offsets are transient and can change as full documents arrive.
use super::{CommitSelection, Event, State, Tab};
use crate::git::CompareKind;
use crate::shell::{InternalPage, PullVisit, ViewKind, ViewSnapshot};
use reviewable_model::address::encode_path;

#[derive(Default)]
pub(super) struct Visit {
    pub(super) tab: Option<u64>,
    restoring: bool,
    pub(super) changed: bool,
    pub(super) pending: Option<ViewSnapshot>,
    // The API can omit the entire patch. Keep the requested local position
    // until the actual edit regions are known. MAX requests the last edit.
    pub(super) requested_hunk: Option<usize>,
}

impl State {
    pub(in crate::ui) fn detach(&mut self) {
        self.visit.restoring = true;
    }

    pub(in crate::ui) fn remember(&mut self, id: u64) {
        self.visit.tab = Some(id);
        self.visit.restoring = false;
        self.visit.changed = false;
    }

    pub(in crate::ui) fn snapshot(&self) -> Option<ViewSnapshot> {
        if let Some(dest) = &self.visit.pending {
            return Some(dest.clone());
        }
        let p = self.current()?;
        let n = p.number;
        let mut view = InternalPage::PullRequest(n).snapshot();
        let mut visit = PullVisit {
            file: self.browser.target.clone(),
            repository: self.repo.clone(),
            cursor: self.cursor,
            anchor_oid: None,
        };
        let root = format!(
            "reviewable://github.com/{}/pull/{n}",
            encode_path(&self.repo)
        );
        let viewer = self.viewer.borrow();
        view.split = viewer.split;
        view.split_ratio = viewer.ratio.unwrap_or(0.5);
        view.address.clone_from(&root);
        let mut scope = root.clone();
        if let Some((pick, _)) = &self.commit {
            view.compare = CompareKind::Commits;
            match pick {
                CommitSelection::One { oid } => {
                    view.review.clone_from(oid);
                    scope = format!("{root}/commit/{oid}");
                }
                CommitSelection::Pair {
                    anchor_oid,
                    base_oid,
                    review_oid,
                } => {
                    visit.anchor_oid = Some(anchor_oid.clone());
                    view.base.clone_from(base_oid);
                    view.review.clone_from(review_oid);
                    scope = format!("{root}/compare/{base_oid}...{review_oid}");
                }
                CommitSelection::None => return None,
            }
        } else {
            view.base.clone_from(&p.base_oid);
            view.review.clone_from(&p.head);
        }
        if self.file.is_some() || self.commit.is_some() {
            view.kind = ViewKind::PullDiff(n);
            if let Some(i) = self.file
                && let Some(changes) = self.changes()
            {
                view.path.clone_from(&changes.files.get(i)?.path);
                view.hunk_index = self
                    .hunk
                    .and_then(|h| changes.hunks.get(h))
                    .map(|&(_, local)| local);
                view.address = format!("{scope}/files/{}", encode_path(&view.path));
            } else {
                view.address = scope;
            }
        } else if self.tab == Tab::Commits {
            view.kind = ViewKind::PullCommits(n);
            view.address = format!("{root}/commits");
        }
        if let Some(file) = &visit.file {
            view.kind = ViewKind::PullDiff(n);
            view.path.clone_from(&file.path);
            view.line = file.line;
            view.address = format!(
                "{root}/tree/{}/{}#L{}",
                view.review,
                encode_path(&file.path),
                file.line
            );
        }
        view.pull = Some(visit);
        Some(view)
    }

    pub(in crate::ui) fn restore(
        &mut self,
        id: u64,
        n: u64,
        view: &ViewSnapshot,
        ctx: &egui::Context,
        root: &std::path::Path,
    ) {
        let same_review = self.number() == Some(n) && self.visit.tab == Some(id);
        if self.writing || (same_review && !self.visit.restoring) {
            return;
        }
        if view
            .pull
            .as_ref()
            .is_some_and(|v| v.repository != self.repo)
        {
            return;
        }
        let Some(i) = self.list.iter().position(|p| p.number == n) else {
            // Merged PRs are absent from the open list. Fetch only list metadata
            // so restoring it still goes through the usual author approval.
            if !self.repo.is_empty() && self.lookup != Some(n) {
                self.handle(Event::Close, ctx, root);
                self.start(ctx, super::Request::Lookup(self.repo.clone(), n));
            }
            return;
        };
        let continuing = same_review && self.pending_review.is_none();
        if !continuing {
            self.end_visit();
        }
        if view.compare == CompareKind::Commits {
            let selection = if view.base.is_empty() {
                CommitSelection::One {
                    oid: view.review.clone(),
                }
            } else {
                CommitSelection::Pair {
                    base_oid: view.base.clone(),
                    review_oid: view.review.clone(),
                    anchor_oid: view
                        .pull
                        .as_ref()
                        .and_then(|v| v.anchor_oid.clone())
                        .unwrap_or_else(|| view.base.clone()),
                }
            };
            if !continuing
                || !self.commit.as_ref().is_some_and(|(active, changes)| {
                    *active == selection && !changes.files.is_empty()
                })
            {
                self.load_commit(i, selection, ctx);
            }
        } else {
            if continuing {
                self.switch_view(Tab::Overview, ctx);
            } else {
                self.handle(Event::Open(i), ctx, root);
            }
            if matches!(view.kind, ViewKind::PullCommits(_)) {
                self.tab = Tab::Commits;
                self.expanded.insert(n);
            }
        }
        self.cursor = view.pull.as_ref().map_or(0, |v| {
            v.cursor.min(self.list[i].commits.len().saturating_sub(1))
        });
        self.remember(id);
        let viewer = self.viewer.get_mut();
        viewer.split = view.split;
        viewer.ratio = Some(view.split_ratio);
        if let Some(file) = view.pull.as_ref().and_then(|v| v.file.clone()) {
            self.browse(file);
        } else if !view.path.is_empty() {
            self.visit.pending = Some(view.clone());
            self.restore_file();
        }
    }

    pub(super) fn restore_file(&mut self) {
        if self.changes().is_none() || (self.commit.is_some() && self.worker.is_some()) {
            return;
        }
        let Some(view) = self.visit.pending.take() else {
            return;
        };
        let Some(i) = self
            .changes()
            .and_then(|c| c.files.iter().position(|f| f.path == view.path))
        else {
            self.file = None;
            self.hunk = None;
            self.visit.changed = true;
            return;
        };
        self.select_file(i);
        self.visit.changed = true;
        if self
            .changes()
            .is_some_and(|c| matches!(c.patches.get(i), Some(super::Center::None)))
        {
            self.visit.requested_hunk = view.hunk_index;
        }
        if let Some(h) = view.hunk_index
            && let Some(index) = self
                .changes()
                .and_then(|c| c.hunks.iter().position(|&pair| pair == (i, h)))
        {
            self.hunk = Some(index);
        }
    }

    pub(in crate::ui) fn update_visit(&mut self, id: u64, view: &mut ViewSnapshot) {
        if self.visit.restoring || self.visit.tab != Some(id) {
            return;
        }
        if self.visit.changed
            && let Some(next) = self.snapshot()
        {
            *view = next;
            self.visit.changed = false;
        }
        let viewer = self.viewer.borrow();
        view.split = viewer.split;
        view.split_ratio = viewer.ratio.unwrap_or(0.5);
    }
}
