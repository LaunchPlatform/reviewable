//! A tab visit names a remote path and comparison. File indices and global
//! hunk offsets are transient and can change as full documents arrive.
use super::{CommitSelection, Event, PrTab, State};
use crate::git::CompareKind;
use crate::shell::{InternalPage, PullVisit, ViewKind, ViewSnapshot};
use crate::ui::inspection::InspectionSource;
use crate::ui::text_view::PatchNavigation;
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
        self.viewer.get_mut().cancel_navigation();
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
            (self.file, viewer.initial_source, viewer.initial_line)
        {
            return self.diff_at(i, pane, line, span);
        }
        self.snapshot_at(self.file, self.browser.target.clone())
    }

    // A stack entry may be absent from the open list. Restore will look up
    // its metadata in this repository before requesting PR author trust.
    pub(in crate::ui) fn overview_snapshot(&self, n: u64, title: String) -> ViewSnapshot {
        let mut view = InternalPage::PullRequest(n).snapshot();
        view.address = format!(
            "reviewable://github.com/{}/pull/{n}",
            encode_path(&self.repo)
        );
        view.pull = Some(PullVisit {
            title,
            branch: String::new(),
            comment_id: None,
            diff_span: None,
            file: None,
            repository: self.repo.clone(),
            cursor: 0,
            anchor_oid: None,
        });
        let viewer = self.viewer.borrow();
        view.split = viewer.split;
        view.before_pane_width_share = viewer.ratio.unwrap_or(0.5);
        view
    }

    pub(super) fn snapshot_at(
        &self,
        file: Option<usize>,
        browser: Option<crate::shell::PullFile>,
    ) -> Option<ViewSnapshot> {
        let p = self.current()?;
        let n = p.number;
        let mut view = self.overview_snapshot(n, p.title.clone());
        let visit = view.pull.as_mut()?;
        visit.file = browser;
        visit.branch.clone_from(&p.head_branch);
        visit.cursor = self.cursor;
        let root = &view.address;
        let mut scope = root.clone();
        if let Some((pick, _)) = &self.commit {
            view.compare = CompareKind::Commits;
            match pick {
                CommitSelection::One { oid } => {
                    view.requested_head.clone_from(oid);
                    scope = format!("{root}/commit/{oid}");
                }
                CommitSelection::Pair {
                    anchor_oid,
                    base_oid,
                    head_oid,
                } => {
                    visit.anchor_oid = Some(anchor_oid.clone());
                    view.requested_base.clone_from(base_oid);
                    view.requested_head.clone_from(head_oid);
                    scope = format!("{root}/compare/{base_oid}...{head_oid}");
                }
                CommitSelection::None => return None,
            }
        } else {
            view.requested_base.clone_from(&p.base_oid);
            view.requested_head.clone_from(&p.head_oid);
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
        } else if self.tab == PrTab::Review {
            view.kind = ViewKind::PullReview(n);
            view.address = format!("{root}/review");
        } else if self.tab == PrTab::Commits {
            view.kind = ViewKind::PullCommits(n);
            view.address = format!("{root}/commits");
        }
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
                view.requested_head,
                encode_path(&file.path),
                file.line
            );
        }
    }

    pub(in crate::ui) fn take_navigation(&mut self, tab: u64) -> Option<PatchNavigation> {
        let viewer = self.viewer.get_mut();
        if self.visit.restoring || self.visit.tab != Some(tab) {
            viewer.cancel_navigation();
            return None;
        }
        viewer.navigation.take()
    }

    pub(in crate::ui) fn patch_location(
        &self,
        pane: InspectionSource,
        line: u32,
        span: Option<(usize, usize)>,
    ) -> Option<ViewSnapshot> {
        if let Some(i) = self.file {
            return self.diff_at(i, pane, line, span);
        }
        let mut file = self.browser.target.clone()?;
        file.line = line;
        file.span = span;
        self.snapshot_at(None, Some(file))
    }

    pub(in crate::ui) fn local_destination(
        &mut self,
        jump: crate::ui::text_view::Jump,
    ) -> Option<ViewSnapshot> {
        let dest = self.patch_location(jump.pane, jump.line, jump.span)?;
        if let Some(file) = &mut self.browser.target {
            file.line = jump.line;
            file.span = jump.span;
        }
        Some(dest)
    }

    /// Follow portable AI citations using the same destinations as code navigation.
    /// A blob can identify either side of a diff. Never substitute a different head.
    pub(in crate::ui) fn github_citation(&self, url: &str) -> Option<(ViewSnapshot, u32)> {
        let path = url.strip_prefix("https://github.com/")?;
        let (repo, rest) = path.split_at_checked(self.repo.len())?;
        if self.repo.is_empty() || !repo.eq_ignore_ascii_case(&self.repo) {
            return None;
        }
        if let Some(pull) = rest.strip_prefix("/pull/") {
            let number = pull.strip_suffix("/files").unwrap_or(pull);
            let n = number.parse::<std::num::NonZeroU64>().ok()?.get();
            if number != pull
                && self.number() == Some(n)
                && self.commit.is_none()
                && let Some(view) = self.snapshot_at(Some(0), None)
            {
                return Some((view, 0));
            }
            let mut view = self.overview_snapshot(n, format!("PR #{n}"));
            if number != pull {
                view.kind = ViewKind::PullDiff(n);
                view.address.push_str("/files");
            }
            return Some((view, 0));
        }
        let (oid, file) = rest.strip_prefix("/blob/")?.split_once('/')?;
        if !reviewable_model::address::is_oid(oid) || file.contains('?') {
            return None;
        }
        let (path, line, end) = if let Some((path, fragment)) = file.split_once("#L") {
            let (first, last) = fragment.split_once("-L").unwrap_or((fragment, fragment));
            let start = first.parse::<std::num::NonZeroU32>().ok()?.get();
            let end = last.parse::<u32>().ok()?;
            if end < start {
                return None;
            }
            (path, start, end)
        } else {
            (file, 1, 1)
        };
        let path = percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .ok()?;
        if path.contains('\\')
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| matches!(s, "" | "." | ".."))
        {
            return None;
        }
        let file = crate::shell::PullFile {
            path: path.into_owned(),
            line,
            span: None,
        };
        if self.snapshot().is_some_and(|v| v.requested_head == oid) && self.visit.pending.is_none()
        {
            return Some((self.jump_view(InspectionSource::After, file)?, end));
        }
        if let Some(changes) = self.changes()
            && changes.revisions.before_oid == oid
            && let Some(i) = changes
                .files
                .iter()
                .position(|f| f.old_path.as_ref().unwrap_or(&f.path) == &file.path)
        {
            return Some((self.diff_at(i, InspectionSource::Before, line, None)?, end));
        }
        // The user may have switched tabs since the answer arrived.
        let pull = self.list.iter().find(|p| p.head_oid == oid)?;
        let mut view = self.overview_snapshot(pull.number, pull.title.clone());
        view.requested_base.clone_from(&pull.base_oid);
        view.requested_head.clone_from(&pull.head_oid);
        view.pull.as_mut()?.file = Some(file);
        self.set_browser_location(pull.number, &mut view);
        Some((view, end))
    }

    fn diff_at(
        &self,
        index: usize,
        pane: InspectionSource,
        line: u32,
        span: Option<(usize, usize)>,
    ) -> Option<ViewSnapshot> {
        let mut view = self.snapshot_at(Some(index), None)?;
        view.split |= pane == InspectionSource::Before;
        view.highlight_source = Some(if pane == InspectionSource::Before {
            crate::diff::SourceSide::Before
        } else {
            crate::diff::SourceSide::After
        });
        view.line = line;
        view.pull.as_mut()?.diff_span = span;
        Some(view)
    }

    pub(in crate::ui) fn jump_view(
        &self,
        pane: InspectionSource,
        file: crate::shell::PullFile,
    ) -> Option<ViewSnapshot> {
        let before = pane == InspectionSource::Before;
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
            // so restoring it still goes through the usual PR author trust.
            if !self.repo.is_empty() && self.lookup != Some(n) {
                self.handle(Event::Close, ctx, root);
                self.start(ctx, super::Request::Lookup(self.repo.clone(), n));
            }
            return;
        };
        let continuing = (same_review || local) && self.request_awaiting_trust.is_none();
        // Switching files resets the patch viewer. Only the current side has
        // project-wide inspections that can follow a jump into another file.
        let inspection = if continuing && same_review && self.same_comparison(view) {
            self.viewer.get_mut().take_jump_inspections(view)
        } else {
            None
        };
        if !continuing {
            self.end_visit();
        }
        if view.compare == CompareKind::Commits {
            let selection = if view.requested_base.is_empty() {
                CommitSelection::One {
                    oid: view.requested_head.clone(),
                }
            } else {
                CommitSelection::Pair {
                    base_oid: view.requested_base.clone(),
                    head_oid: view.requested_head.clone(),
                    anchor_oid: view
                        .pull
                        .as_ref()
                        .and_then(|v| v.anchor_oid.clone())
                        .unwrap_or_else(|| view.requested_base.clone()),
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
                self.switch_view(PrTab::Overview, ctx);
            } else {
                self.handle(Event::Open(i), ctx, root);
            }
            if matches!(view.kind, ViewKind::PullReview(_)) {
                self.tab = PrTab::Review;
            } else if matches!(view.kind, ViewKind::PullCommits(_)) {
                self.tab = PrTab::Commits;
                self.expanded.insert(n);
            }
        }
        self.cursor = view.pull.as_ref().map_or(0, |v| {
            v.cursor.min(self.list[i].commits.len().saturating_sub(1))
        });
        self.remember(id);
        // Fill in branch and revisions that were unknown when a stack link was clicked.
        if view.kind == ViewKind::Internal(InternalPage::PullRequest(n))
            && view.requested_head.is_empty()
        {
            self.visit.changed = true;
        }
        let viewer = self.viewer.get_mut();
        viewer.split = view.split;
        viewer.ratio = Some(view.before_pane_width_share);
        if let Some(file) = view.pull.as_ref().and_then(|v| v.file.clone()) {
            self.browse(file);
        } else if !view.path.is_empty()
            || (view.kind == ViewKind::PullDiff(n) && view.compare != CompareKind::Commits)
        {
            self.visit.pending = Some(view.clone());
            self.restore_file();
        }
        if let Some((panes, edge)) = inspection {
            self.viewer.get_mut().restore_jump_inspections(panes, edge);
        }
    }

    fn same_comparison(&self, view: &ViewSnapshot) -> bool {
        // PR and range snapshots identify the requested endpoints. The fetched
        // old file can come from a merge base distinct from the base tip.
        match self.commit.as_ref().map(|c| &c.0) {
            Some(CommitSelection::One { oid }) => {
                view.requested_base.is_empty() && *oid == view.requested_head
            }
            Some(CommitSelection::Pair {
                base_oid, head_oid, ..
            }) => *base_oid == view.requested_base && *head_oid == view.requested_head,
            _ => self.current().is_some_and(|p| {
                p.base_oid == view.requested_base && p.head_oid == view.requested_head
            }),
        }
    }

    pub(super) fn restore_file(&mut self) {
        if self.changes().is_none() || (self.commit.is_some() && self.worker.is_some()) {
            return;
        }
        let (i, view) = if let Some(view) = self.visit.pending.take() {
            // A PR files link may precede PR author trust or comparison loading.
            let index = if view.path.is_empty() {
                self.changes().filter(|c| !c.files.is_empty()).map(|_| 0)
            } else {
                self.change_index(&view.path)
            };
            let Some(i) = index else {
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
            let Some(view) = self.diff_at(i, InspectionSource::After, file.line, file.span) else {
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
        if let Some(side) = view.highlight_source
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
                Some(crate::ui::CodePane::split_index(side)),
            );
            viewer.initial_source = Some(if side.is_before() {
                InspectionSource::Before
            } else {
                InspectionSource::After
            });
        }
        self.visit.changed = true;
        if self
            .changes()
            .is_some_and(|c| matches!(c.patches.get(i), Some(super::SourceDocument::None)))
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

    // Once paint has consumed initial_line, the tab owns the exact location.
    // Keep it across background refreshes and non-navigation sidebar actions.
    pub(in crate::ui) fn refreshed_snapshot(&self, view: &ViewSnapshot) -> Option<ViewSnapshot> {
        let mut next = self.snapshot()?;
        if view.kind == next.kind
            && view.path == next.path
            && view.requested_base == next.requested_base
            && view.requested_head == next.requested_head
            && (view.hunk_index == next.hunk_index
                || self
                    .viewer
                    .borrow()
                    .initial_line
                    .is_some_and(|(line, _)| line == view.line))
            && (view.highlight_source.is_some()
                || view.pull.as_ref().is_some_and(|p| p.comment_id.is_some()))
            && next.pull.as_ref().is_some_and(|p| p.file.is_none())
        {
            next.highlight_source = view.highlight_source;
            next.line = view.line;
            if let Some(p) = next.pull.as_mut() {
                p.comment_id = view.pull.as_ref().and_then(|v| v.comment_id.clone());
                p.diff_span = view.pull.as_ref().and_then(|v| v.diff_span);
            }
        }
        Some(next)
    }

    pub(in crate::ui) fn update_visit(&mut self, id: u64, view: &mut ViewSnapshot) {
        if self.visit.restoring || self.visit.tab != Some(id) {
            return;
        }
        if self.visit.changed
            && let Some(next) = self.refreshed_snapshot(view)
        {
            *view = next;
            self.visit.changed = false;
        }
        let viewer = self.viewer.borrow();
        view.split = viewer.split;
        view.before_pane_width_share = viewer.ratio.unwrap_or(0.5);
    }
}

#[test]
fn before_definition_restores_its_line_in_the_reviewed_diff() {
    let mut state = State::sample();
    state.select_file(0);
    state.list[0].base_oid = "branch-tip".into();
    std::sync::Arc::make_mut(&mut state.details.as_mut().unwrap().changes)
        .revisions
        .before_oid = "merge-base".into();
    let mut target = state.snapshot().unwrap();
    target.highlight_source = Some(crate::diff::SourceSide::Before);
    target.line = 2;
    target.split = true;
    state.visit.pending = Some(target);
    state.restore_file();
    assert_eq!(state.viewer.get_mut().initial_line, Some((2, None)));
    assert_eq!(
        state.viewer.get_mut().initial_source,
        Some(InspectionSource::Before)
    );
}

#[test]
fn definition_tabs_keep_the_comparison_and_leave_the_original_untouched() {
    let mut state = State::sample();
    state.list[0].head_oid = "reviewed-head".into();
    state.select_file(0);
    let original = state.snapshot().unwrap();
    for (pane, path) in [
        (InspectionSource::Before, "renamed.rs"),
        (InspectionSource::After, "src/nav.rs"),
        (InspectionSource::After, "src/diff.rs"),
        (InspectionSource::After, "helper.rs"),
    ] {
        let view = state
            .jump_view(
                pane,
                crate::shell::PullFile {
                    path: path.into(),
                    line: 2,
                    span: None,
                },
            )
            .unwrap();
        assert_eq!(view.requested_head, "reviewed-head");
        assert_eq!(view.line, 2);
        if path == "helper.rs" {
            assert_eq!(view.pull.unwrap().file.unwrap().path, path);
            assert!(view.address.ends_with("/tree/reviewed-head/helper.rs#L2"));
        } else {
            let target = if pane == InspectionSource::Before {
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
                view.highlight_source,
                Some(if pane == InspectionSource::Before {
                    crate::diff::SourceSide::Before
                } else {
                    crate::diff::SourceSide::After
                })
            );
            assert!(view.pull.unwrap().file.is_none());
        }
        assert_eq!(state.snapshot().unwrap(), original);
    }
}

#[cfg(test)]
fn review_diff(state: State) -> crate::ui::ReviewApp {
    let mut app = crate::ui::ReviewApp::new(None);
    app.session = Some(crate::ui::fixtures::file_session(
        ".".into(),
        crate::symbols::SymbolIndex::default(),
        "local.rs",
        "local",
    ));
    app.pulls = state;
    app.pulls.generation = 1;
    app.navigate(
        &app.pulls.snapshot().unwrap(),
        crate::ui::tabs::TabTarget::Current,
    );
    app.pulls.select_file(0);
    app.pulls.viewer.get_mut().split = true;
    app.navigate(
        &app.pulls.snapshot().unwrap(),
        crate::ui::tabs::TabTarget::Current,
    );
    app.pulls.remember(app.tabs.active().id);
    app
}

#[test]
fn pr_definition_history_returns_to_clicked_impl_before_overview() {
    use crate::ui::Cmd;
    let ctx = egui::Context::default();
    let mut app = review_diff(State::sample_with_patch(
        "@@ -1,2 +1,3 @@\n pub(super) struct Document {}\n impl Document {}\n+// change",
    ));
    // Both lines are visible. Repeating the click must not add a second Back stop.
    for _ in 0..2 {
        let mut viewer = app.pulls.viewer.borrow_mut();
        viewer.ctrl_click_in_diff(app.pulls.review_document().unwrap(), 1, 2, 8);
        drop(viewer);
        app.poll_background(&ctx);
        assert_eq!(app.tabs.active().view.line, 1);
    }
    app.apply(Cmd::PullRequest(Event::Expand(248)));
    for (cmd, expected) in [(Cmd::Back, 2), (Cmd::Forward, 1), (Cmd::Back, 2)] {
        app.apply(cmd);
        app.poll_background(&ctx);
        let view = &app.tabs.active().view;
        assert_eq!(view.path, "src/nav.rs");
        assert_eq!(
            (view.highlight_source, view.line),
            (Some(crate::diff::SourceSide::After), expected)
        );
        assert_eq!(
            app.pulls.viewer.borrow().initial_line,
            Some((expected, None))
        );
    }
    app.apply(Cmd::Back);
    assert_eq!(
        app.tabs.active().view.kind,
        ViewKind::Internal(InternalPage::PullRequest(248))
    );
}

#[test]
fn same_definition_from_another_usage_returns_to_the_new_line() {
    let mut app = review_diff(State::sample_with_patch(
        "@@ -1,2 +1,3 @@\n struct Document {}\n impl Document {}\n+fn use_it(_: Document) {}",
    ));
    for (line, column) in [(2, 8), (3, 15)] {
        app.pulls.viewer.borrow_mut().ctrl_click_in_diff(
            app.pulls.review_document().unwrap(),
            1,
            line,
            column,
        );
        app.poll_background(&egui::Context::default());
        assert_eq!(app.tabs.active().view.line, 1);
    }
    for line in [3, 2] {
        app.apply(crate::ui::Cmd::Back);
        app.poll_background(&egui::Context::default());
        assert_eq!(app.tabs.active().view.line, line);
    }
}

#[test]
fn pr_reference_history_distinguishes_two_uses_on_the_same_line() {
    use crate::ui::Cmd;
    let ctx = egui::Context::default();
    let mut app = review_diff(State::sample_with_patch(
        "@@ -1 +1 @@\n-fn f() { go(); go(); }\n+fn f() {}",
    ));
    for start in [9, 15, 15] {
        app.pulls
            .viewer
            .get_mut()
            .open_before_reference("src/nav.rs", start);
        app.poll_background(&ctx);
    }
    for (cmd, span) in [(Cmd::Back, (9, 11)), (Cmd::Forward, (15, 17))] {
        app.apply(cmd);
        app.poll_background(&ctx);
        let viewer = app.pulls.viewer.borrow();
        assert_eq!(viewer.initial_source, Some(InspectionSource::Before));
        assert_eq!(viewer.initial_line, Some((1, Some(span))));
    }
}

#[cfg(test)]
fn cross_file_request() -> PatchNavigation {
    PatchNavigation::File {
        from: Some(2),
        file: crate::shell::PullFile {
            path: "src/diff.rs".into(),
            line: 3,
            span: Some((0, 4)),
        },
    }
}

#[test]
fn patch_navigation_new_tab_wins_without_changing_the_source_or_replaying_other_jumps() {
    for new_tab_first in [false, true] {
        let mut app = review_diff(State::sample());
        let original = app.tabs.active().clone();
        let viewer = app.pulls.viewer.get_mut();
        let new_tab = PatchNavigation::DefinitionTab(
            InspectionSource::After,
            crate::shell::PullFile {
                path: "src/nav.rs".into(),
                line: 2,
                span: None,
            },
        );
        let file = cross_file_request();
        let (first, last) = if new_tab_first {
            (new_tab, file)
        } else {
            (file, new_tab)
        };
        if !new_tab_first {
            viewer.open_before_reference("src/nav.rs", 9);
        }
        viewer.request_navigation(first);
        viewer.request_navigation(last);
        if new_tab_first {
            viewer.open_before_reference("src/nav.rs", 9);
        }
        app.poll_background(&egui::Context::default());
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.tabs.active().view.line, 2);
        assert_eq!(app.tabs.tabs()[0], original);
        assert!(app.pulls.take_navigation(original.id).is_none());
    }
}

#[test]
fn patch_navigation_discards_a_file_jump_from_another_tab() {
    let mut app = review_diff(State::sample());
    let original = app.tabs.active().clone();
    app.pulls
        .viewer
        .get_mut()
        .request_navigation(cross_file_request());
    assert!(app.pulls.take_navigation(original.id + 1).is_none());
    app.poll_background(&egui::Context::default());
    assert_eq!(*app.tabs.active(), original);
}

#[test]
fn patch_navigation_does_not_follow_a_restored_tab() {
    let mut app = review_diff(State::sample());
    let original = app.tabs.active().clone();
    app.pulls
        .viewer
        .get_mut()
        .request_navigation(cross_file_request());
    app.pulls.detach();
    app.pulls.remember(original.id);
    app.poll_background(&egui::Context::default());
    assert_eq!(*app.tabs.active(), original);
}

#[test]
fn pr_inspection_cross_file_jump_stays_in_diff() {
    use crate::ui::Cmd;
    let mut app = review_diff(State::sample());
    app.pulls
        .viewer
        .get_mut()
        .request_navigation(cross_file_request());
    app.poll_background(&egui::Context::default());
    let target = &app.tabs.active().view;
    assert!(
        target.address.ends_with("/files/src/diff.rs"),
        "{}",
        target.address
    );
    assert_eq!(target.line, 3);
    assert_eq!(
        target.highlight_source,
        Some(crate::diff::SourceSide::After)
    );
    assert_eq!(target.pull.as_ref().unwrap().diff_span, Some((0, 4)));
    app.poll_background(&egui::Context::default());
    assert_eq!(app.tabs.active().view.line, 3);
    assert_eq!(app.tabs.active().view.hunk_index, Some(1));
    app.apply(Cmd::Back);
    assert_eq!(app.tabs.active().view.path, "src/nav.rs");
    assert_eq!(app.tabs.active().view.line, 2);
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
    let dest = s.jump_view(InspectionSource::After, hit.clone()).unwrap();
    assert!(
        dest.address.ends_with("/files/src/diff.rs"),
        "{}",
        dest.address
    );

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

#[test]
fn ai_github_link_opens_the_reviewed_diff_instead_of_the_browser() {
    use crate::ui::{Cmd, ReviewApp, fixtures};
    use egui::{Event as Input, PointerButton, RawInput};
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut app = ReviewApp::new(None);
    let _ = app.repaint_ctx.set(ctx.clone());
    app.session = Some(fixtures::file_session(
        ".".into(),
        crate::symbols::SymbolIndex::default(),
        "local.rs",
        "local",
    ));
    app.pulls = State::sample();
    let head = "a".repeat(40);
    app.pulls.list[0].head_oid.clone_from(&head);
    app.apply(Cmd::PullRequest(Event::Open(0)));
    app.pulls.worker = None;
    app.apply(Cmd::PullRequest(Event::File(0)));
    let doc = super::markdown::Markdown::parse(&format!(
        "[target](https://github.com/acme/reviewable/blob/{head}/src/diff.rs#L2-L3)"
    ));
    app.prepare_ai(&ctx);
    let frame = |events| {
        let mut output = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let _ = doc.document.show_answer(ui, None);
            },
        );
        output.textures_delta.clear();
        output
    };
    let pos = frame(vec![])
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "target" => {
                Some(t.pos + t.galley.size() / 2.)
            }
            _ => None,
        })
        .unwrap();
    let button = |pressed| Input::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let result = frame(vec![Input::PointerMoved(pos), button(true), button(false)]);
    app.finish_ai(&ctx);
    assert!(
        !result
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))),
        "opened the browser"
    );
    let target = &app.tabs.active().view;
    assert_eq!(target.path, "src/diff.rs");
    assert_eq!(target.line, 2);
    assert_eq!(
        target.highlight_source,
        Some(crate::diff::SourceSide::After)
    );
    assert_eq!(target.kind, ViewKind::PullDiff(248));
}

#[test]
fn github_citations_respect_repository_revision_and_rename_side() {
    let mut state = State::sample();
    state.select_file(1);
    let head = "a".repeat(40);
    let base = "b".repeat(40);
    state.list[0].head_oid.clone_from(&head);
    let changes = std::sync::Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    changes.revisions.before_oid.clone_from(&base);
    changes.files[0].old_path = Some("old name.rs".into());
    let root = "https://github.com/Acme/Reviewable";
    let resolve = |path: &str| state.github_citation(&format!("{root}/{path}"));
    let (old, end) = resolve(&format!("blob/{base}/old%20name.rs#L80-L84")).unwrap();
    assert_eq!(
        (old.line, end, old.highlight_source),
        (80, 84, Some(crate::diff::SourceSide::Before))
    );
    assert_eq!(old.path, "src/nav.rs");
    assert!(old.split);
    let (tree, _) = resolve(&format!("blob/{head}/src/other.rs#L17")).unwrap();
    assert_eq!(tree.pull.unwrap().file.unwrap().path, "src/other.rs");
    assert_eq!(tree.line, 17);
    assert_eq!(
        resolve("pull/248/files").unwrap().0.kind,
        ViewKind::PullDiff(248)
    );
    assert_eq!(
        resolve("pull/123").unwrap().0.kind,
        ViewKind::Internal(InternalPage::PullRequest(123))
    );
    assert!(
        state
            .github_citation("https://github.com/acme/reviewable-other/pull/123")
            .is_none()
    );
    assert!(resolve(&format!("blob/{}/src/nav.rs#L3", "c".repeat(40))).is_none());
    assert!(resolve(&format!("blob/{head}/%2e%2e/other.rs#L3")).is_none());
    assert!(resolve(&format!("blob/{head}/file.rs#L3-L2")).is_none());
}

#[test]
fn files_citation_waits_for_the_target_pr_comparison() {
    let mut other = State::sample();
    other.list[0].number = 123;
    let (view, _) = other
        .github_citation("https://github.com/acme/reviewable/pull/248/files")
        .unwrap();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    let mut pending = State::pr_access_sample();
    pending.restore(8, 248, &view, &ctx, root);
    pending.handle(Event::ReviewOnce, &ctx, root);
    pending.worker = None;
    pending.details = State::sample().details;
    pending.restore_file();
    assert_eq!(pending.snapshot().unwrap().path, "src/nav.rs");
}

#[test]
fn github_highlight_follows_a_tree_visit_promoted_to_a_diff() {
    use crate::ui::{ReviewApp, ai, fixtures};
    let ctx = egui::Context::default();
    let mut app = ReviewApp::new(None);
    let _ = app.repaint_ctx.set(ctx.clone());
    app.session = Some(fixtures::file_session(
        ".".into(),
        crate::symbols::SymbolIndex::default(),
        "local.rs",
        "local",
    ));
    let head = "b".repeat(40);
    let mut loaded = State::sample();
    loaded.list[0].head_oid.clone_from(&head);
    loaded.select_file(0);
    app.pulls = State::sample();
    app.pulls.selected = None;
    app.pulls.list[0].head_oid.clone_from(&head);
    ai::follow_github(
        &ctx,
        &format!("https://github.com/acme/reviewable/blob/{head}/src/nav.rs#L1-L3"),
        crate::ui::tabs::TabTarget::Current,
    );
    app.finish_ai(&ctx);
    app.pulls = loaded;
    app.prepare_ai(&ctx);
    let mut code = crate::ui::CodeState::default();
    ai::blocks(&ctx, "src/nav.rs", &mut code);
    let flash = code.source_flash.expect("promoted diff lost its highlight");
    assert_eq!(flash.columns(3, 1, 6), Some(0..6));
    assert_eq!(flash.columns(4, 1, 6), None);
}
