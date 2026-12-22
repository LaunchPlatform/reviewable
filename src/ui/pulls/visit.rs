//! A tab visit names a remote path and comparison. File indices and global
//! hunk offsets are transient and can change as full documents arrive.
use super::{CommitSelection, Event, State, Tab};
use crate::git::CompareKind;
use crate::shell::{InternalPage, PullVisit, ViewKind, ViewSnapshot};
use crate::ui::context::panel::ContextPane;
use reviewable_model::address::encode_path;

#[derive(Default)]
pub(super) struct Visit {
    pub(super) tab: Option<u64>,
    restoring: bool,
    pub(super) changed: bool,
    pub(super) pending: Option<ViewSnapshot>,
    // Keep the requested local position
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
        // Search and history can select a diff before the viewer consumes the jump.
        let viewer = self.viewer.borrow();
        if let (Some(i), Some(pane), Some((line, span))) =
            (self.file, viewer.initial_pane, viewer.initial_line)
        {
            return self.diff_at(i, pane, line, span);
        }
        self.snapshot_at(self.file, self.browser.target.clone())
    }

    pub(super) fn snapshot_at(
        &self,
        file: Option<usize>,
        browser: Option<crate::shell::PullFile>,
    ) -> Option<ViewSnapshot> {
        let p = self.current()?;
        let n = p.number;
        let mut view = InternalPage::PullRequest(n).snapshot();
        let mut visit = PullVisit {
            file: browser,
            title: p.title.clone(),
            branch: p.branch.clone(),
            comment_id: None,
            diff_span: None,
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
        if file.is_some() || self.commit.is_some() {
            view.kind = ViewKind::PullDiff(n);
            if let Some(i) = file
                && let Some(changes) = self.changes()
            {
                view.path.clone_from(&changes.files.get(i)?.path);
                view.hunk_index = self
                    .hunk
                    .and_then(|h| changes.hunks.get(h))
                    .filter(|&&(index, _)| index == i)
                    .map(|&(_, local)| local);
                view.address = format!("{scope}/files/{}", encode_path(&view.path));
            } else {
                view.address = scope;
            }
        } else if self.tab == Tab::Review {
            view.kind = ViewKind::PullReview(n);
            view.address = format!("{root}/review");
        } else if self.tab == Tab::Commits {
            view.kind = ViewKind::PullCommits(n);
            view.address = format!("{root}/commits");
        }
        view.pull = Some(visit);
        self.set_browser_location(n, &mut view);
        Some(view)
    }

    fn set_browser_location(&self, n: u64, view: &mut ViewSnapshot) {
        if let Some(file) = view.pull.as_ref().and_then(|v| v.file.as_ref()) {
            view.kind = ViewKind::PullDiff(n);
            view.hunk_index = None;
            view.path.clone_from(&file.path);
            view.line = file.line;
            view.address = format!(
                "reviewable://github.com/{}/pull/{n}/tree/{}/{}#L{}",
                encode_path(&self.repo),
                view.review,
                encode_path(&file.path),
                file.line
            );
        }
    }

    pub(in crate::ui) fn take_definition_tab(&mut self) -> Option<ViewSnapshot> {
        if let Some(view) = self.viewer.get_mut().dependency_tab.take() {
            return Some(*view);
        }
        let (pane, file) = self.viewer.get_mut().definition_tab.take()?;
        self.jump_view(pane, file)
    }

    pub(in crate::ui) fn take_destination(&mut self) -> Option<ViewSnapshot> {
        let file = self.viewer.get_mut().destination.take()?;
        self.jump_view(ContextPane::Current, file)
    }

    fn diff_at(
        &self,
        index: usize,
        pane: ContextPane,
        line: u32,
        span: Option<(usize, usize)>,
    ) -> Option<ViewSnapshot> {
        let mut view = self.snapshot_at(Some(index), None)?;
        view.split |= pane == ContextPane::Before;
        view.highlight_side = Some(u8::from(pane == ContextPane::Current));
        view.line = line;
        view.pull.as_mut()?.diff_span = span;
        Some(view)
    }

    fn jump_view(&self, pane: ContextPane, file: crate::shell::PullFile) -> Option<ViewSnapshot> {
        let before = pane == ContextPane::Before;
        // Before symbols come from this file's old blob. Use its comparison
        // path even if the PR renamed it. Head symbols may be in another file.
        let changed = if before {
            self.file
        } else {
            self.change_index(&file.path)
        };
        if let Some(i) = changed {
            return self.diff_at(i, pane, file.line, file.span);
        }
        self.snapshot_at(None, Some(file))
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
        let local = !self.writes.is_empty()
            && self.number() == Some(n)
            && self.same_comparison(view)
            && view.compare != CompareKind::Commits;
        if (self.writing && !local) || (same_review && !self.visit.restoring) {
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
            // Merged and closed PRs are absent from the open list. Fetch metadata
            // so restoring it still goes through the usual author approval.
            if !self.repo.is_empty() && self.lookup != Some(n) {
                self.handle(Event::Close, ctx, root);
                self.start(ctx, super::Request::Lookup(self.repo.clone(), n));
            }
            return;
        };
        let continuing = (same_review || local) && self.pending_review.is_none();
        // Switching files resets the patch viewer. Only the current side has
        // project-wide references that can follow a jump into another file.
        let references = if continuing && same_review && self.same_comparison(view) {
            self.take_jump_references(view)
        } else {
            None
        };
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
            if matches!(view.kind, ViewKind::PullReview(_)) {
                self.tab = Tab::Review;
            } else if matches!(view.kind, ViewKind::PullCommits(_)) {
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
        if let Some(list) = references {
            self.viewer.get_mut().inspection_mut().current_refs = Some(list);
        }
    }

    fn take_jump_references(
        &mut self,
        view: &ViewSnapshot,
    ) -> Option<crate::symbols::ReferenceList> {
        let visit = view.pull.as_ref()?;
        let span = match &visit.file {
            Some(file) => file.span?,
            None if view.highlight_side == Some(1) => visit.diff_span?,
            None => return None,
        };
        self.viewer
            .get_mut()
            .inspection_mut()
            .current_refs
            .take_if(|list| {
                list.sites.iter().any(|site| {
                    site.path == view.path
                        && site.line == view.line
                        && (site.start, site.end) == span
                })
            })
    }

    fn same_comparison(&self, view: &ViewSnapshot) -> bool {
        // PR and range snapshots identify the requested endpoints. The fetched
        // old file can come from a merge base distinct from the base tip.
        match self.commit.as_ref().map(|c| &c.0) {
            Some(CommitSelection::One { oid }) => view.base.is_empty() && *oid == view.review,
            Some(CommitSelection::Pair {
                base_oid,
                review_oid,
                ..
            }) => *base_oid == view.base && *review_oid == view.review,
            _ => self
                .current()
                .is_some_and(|p| p.base_oid == view.base && p.head == view.review),
        }
    }

    pub(super) fn restore_file(&mut self) {
        if self.changes().is_none() || (self.commit.is_some() && self.worker.is_some()) {
            return;
        }
        let (i, view) = if let Some(view) = self.visit.pending.take() {
            let Some(i) = self.change_index(&view.path) else {
                self.file = None;
                self.hunk = None;
                self.visit.changed = true;
                return;
            };
            (i, view)
        } else {
            // Files, search and restored tree visits may arrive before the comparison.
            let Some(file) = &self.browser.target else {
                return;
            };
            let Some(i) = self.change_index(&file.path) else {
                return;
            };
            let Some(view) = self.diff_at(i, ContextPane::Current, file.line, file.span) else {
                return;
            };
            (i, view)
        };
        self.select_file(i);
        let same = self.same_comparison(&view);
        if same {
            self.viewer.get_mut().initial_comment =
                view.pull.as_ref().and_then(|p| p.comment_id.clone());
        }
        if let Some(side) = view.highlight_side
            && view.line > 0
            && same
        {
            let viewer = self.viewer.get_mut();
            viewer.initial_line = Some((view.line, view.pull.as_ref().and_then(|p| p.diff_span)));
            viewer.nav.sync_diff_layout_for_side(
                if view.split {
                    crate::ui::DiffMode::Split
                } else {
                    crate::ui::DiffMode::Unified
                },
                Some(side),
            );
            viewer.initial_pane = Some(if side == 0 {
                ContextPane::Before
            } else {
                ContextPane::Current
            });
        }
        self.visit.changed = true;
        if self
            .changes()
            .is_some_and(|c| matches!(c.patches.get(i), Some(super::Center::None)))
        {
            self.visit.requested_hunk = view.hunk_index;
        }
        let initial = self
            .review_document()
            .and_then(|center| self.viewer.borrow().initial_hunk(center));
        if let Some(h) = initial.or(view.hunk_index)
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
            && let Some(mut next) = self.snapshot()
        {
            if view.path == next.path
                && view.base == next.base
                && view.review == next.review
                && (view.hunk_index == next.hunk_index
                    || self
                        .viewer
                        .borrow()
                        .initial_line
                        .is_some_and(|(line, _)| line == view.line))
                && (view.highlight_side.is_some()
                    || view.pull.as_ref().is_some_and(|p| p.comment_id.is_some()))
                && next.pull.as_ref().is_some_and(|p| p.file.is_none())
            {
                next.highlight_side = view.highlight_side;
                next.line = view.line;
                if let Some(p) = next.pull.as_mut() {
                    p.comment_id = view.pull.as_ref().and_then(|v| v.comment_id.clone());
                    p.diff_span = view.pull.as_ref().and_then(|v| v.diff_span);
                }
            }
            *view = next;
            self.visit.changed = false;
        }
        let viewer = self.viewer.borrow();
        view.split = viewer.split;
        view.split_ratio = viewer.ratio.unwrap_or(0.5);
    }
}

#[test]
fn before_definition_restores_its_line_in_the_reviewed_diff() {
    let mut state = State::sample();
    state.select_file(0);
    state.list[0].base_oid = "branch-tip".into();
    std::sync::Arc::make_mut(&mut state.details.as_mut().unwrap().changes)
        .revisions
        .base = "merge-base".into();
    let mut target = state.snapshot().unwrap();
    target.highlight_side = Some(0);
    target.line = 2;
    target.split = true;
    state.visit.pending = Some(target);
    state.restore_file();
    assert_eq!(state.viewer.get_mut().initial_line, Some((2, None)));
    assert_eq!(
        state.viewer.get_mut().initial_pane,
        Some(ContextPane::Before)
    );
}

#[test]
fn definition_tabs_keep_the_comparison_and_leave_the_original_untouched() {
    let mut state = State::sample();
    state.list[0].head = "reviewed-head".into();
    state.select_file(0);
    let original = state.snapshot().unwrap();
    for (pane, path) in [
        (ContextPane::Before, "renamed.rs"),
        (ContextPane::Current, "src/nav.rs"),
        (ContextPane::Current, "src/diff.rs"),
        (ContextPane::Current, "helper.rs"),
    ] {
        state.viewer.get_mut().definition_tab = Some((
            pane,
            crate::shell::PullFile {
                path: path.into(),
                line: 2,
                span: None,
            },
        ));
        let view = state.take_definition_tab().unwrap();
        assert_eq!(view.review, "reviewed-head");
        assert_eq!(view.line, 2);
        if path == "helper.rs" {
            assert_eq!(view.pull.unwrap().file.unwrap().path, path);
            assert!(view.address.ends_with("/tree/reviewed-head/helper.rs#L2"));
        } else {
            let target = if pane == ContextPane::Before {
                "src/nav.rs"
            } else {
                path
            };
            assert_eq!(view.path, target);
            assert!(
                view.address
                    .ends_with(&format!("/files/{}", encode_path(target)))
            );
            assert_eq!(
                view.highlight_side,
                Some(u8::from(pane == ContextPane::Current))
            );
            assert!(view.pull.unwrap().file.is_none());
        }
        assert_eq!(state.snapshot().unwrap(), original);
    }
}

#[test]
fn pr_context_cross_file_jump_stays_in_diff() {
    use crate::ui::{Cmd, ReviewApp};
    let mut app = ReviewApp::new(None);
    app.pulls = State::sample();
    app.session = Some(crate::ui::fixtures::file_session(
        ".".into(),
        crate::symbols::SymbolIndex::default(),
        "local.rs",
        "local",
    ));
    app.pulls.generation = 1;
    app.pulls.select_file(0);
    app.navigate(
        &app.pulls.snapshot().unwrap(),
        crate::ui::tabs::TabTarget::Current,
    );
    app.pulls.remember(app.tabs.active().id);
    app.pulls.viewer.get_mut().destination = Some(crate::shell::PullFile {
        path: "src/diff.rs".into(),
        line: 3,
        span: Some((0, 4)),
    });
    app.poll_background(&egui::Context::default());
    let target = &app.tabs.active().view;
    assert!(
        target.address.ends_with("/files/src/diff.rs"),
        "{}",
        target.address
    );
    assert_eq!(target.line, 3);
    assert_eq!(target.highlight_side, Some(1));
    assert_eq!(target.pull.as_ref().unwrap().diff_span, Some((0, 4)));
    app.poll_background(&egui::Context::default());
    assert_eq!(app.tabs.active().view.line, 3);
    assert_eq!(app.tabs.active().view.hunk_index, Some(1));
    app.apply(Cmd::Back);
    assert_eq!(app.tabs.active().view.path, "src/nav.rs");
}

#[test]
fn prefer_diff_after_unchanged_file_and_for_search() {
    use crate::shell::PullFile;
    let mut s = State::sample();
    s.select_file(0);
    let plain = PullFile {
        path: "helper.rs".into(),
        line: 1,
        span: None,
    };
    s.browse(plain.clone());
    assert_eq!(s.snapshot().unwrap().pull.unwrap().file, Some(plain));
    let hit = PullFile {
        path: "src/diff.rs".into(),
        line: 3,
        span: Some((0, 4)),
    };
    s.viewer.get_mut().destination = Some(hit.clone());
    let dest = s.take_destination().unwrap();
    assert!(
        dest.address.ends_with("/files/src/diff.rs"),
        "{}",
        dest.address
    );
    s.viewer.get_mut().definition_tab = Some((ContextPane::Current, hit.clone()));
    assert_eq!(s.take_definition_tab().unwrap(), dest);
    s.handle(
        Event::Browse(hit, true),
        &egui::Context::default(),
        std::path::Path::new("."),
    );
    assert_eq!(s.file, Some(1));
    let view = s.snapshot().unwrap();
    assert_eq!(view.line, 3);
    assert_eq!(view.pull.unwrap().diff_span, Some((0, 4)));
    assert_eq!(s.viewer.get_mut().initial_line, Some((3, Some((0, 4)))));
}

#[test]
fn prefer_diff_for_files_and_late_comparison() {
    let mut s = State::sample();
    let file = crate::shell::PullFile {
        path: "src/nav.rs".into(),
        line: 0,
        span: None,
    };
    s.browse(file.clone());
    assert_eq!(s.file, Some(0));
    assert!(s.browser.target.is_none());
    let details = s.details.take();
    s.browse(file);
    assert!(s.browser.target.is_some());
    s.details = details;
    s.restore_file();
    assert_eq!(s.file, Some(0));
    assert!(s.browser.target.is_none());
    assert!(s.snapshot().unwrap().address.ends_with("/files/src/nav.rs"));
}
