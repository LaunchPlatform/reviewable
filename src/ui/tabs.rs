//! Tabs and the jump history stored on each tab.

use super::Center;
use super::CodeSelection;
use super::DiffMode;
use super::JumpLoad;

/// A jump keeps the whole file, same as selecting the file from the change list.
pub(super) const JUMP_DIFF_CONTEXT: u32 = crate::git::FULL_FILE_CONTEXT;

#[derive(Clone, Copy)]
pub(super) enum JumpSource {
    Diff,
    File,
}

#[derive(Clone, Copy)]
pub(super) enum TabTarget {
    Current,
    NewTab,
}

#[derive(Clone, Copy)]
pub(super) enum RestoreScroll {
    Keep,
    Force,
}

/// A jump that starts in the diff asks for a diff of the target file.
pub(super) fn jump_load(source: JumpSource, path: &str, line: u32, name: &str) -> JumpLoad {
    match source {
        JumpSource::Diff => JumpLoad::Diff {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
            context: JUMP_DIFF_CONTEXT,
        },
        JumpSource::File => JumpLoad::File {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
        },
    }
}

fn restore_compare_for(
    session: &super::Session,
    view: &crate::shell::ViewSnapshot,
) -> Option<super::app::RestoreCompareRequest> {
    let current_kind = if session.history.selection.is_active() {
        crate::git::CompareKind::Commits
    } else {
        crate::git::CompareKind::Branches
    };
    if current_kind == view.compare
        && session.diff_base == view.base
        && session.diff_review == view.review
    {
        return None;
    }
    let (review_branch, base_branch, commit_selection, reload_commits) = match view.compare {
        crate::git::CompareKind::Branches => {
            let reload = if session.review_branch == view.review {
                super::app::ReloadCommits::No
            } else {
                super::app::ReloadCommits::Yes
            };
            (
                view.review.clone(),
                view.base.clone(),
                super::commits::CommitSelection::None,
                reload,
            )
        }
        crate::git::CompareKind::Commits => {
            let sel = if crate::git::is_empty_tree(&view.base) {
                super::commits::CommitSelection::One {
                    oid: view.review.clone(),
                }
            } else {
                super::commits::CommitSelection::Pair {
                    anchor_oid: view.review.clone(),
                    base_oid: view.base.clone(),
                    review_oid: view.review.clone(),
                }
            };
            (
                session.review_branch.clone(),
                session.base_branch.clone(),
                sel,
                super::app::ReloadCommits::No,
            )
        }
    };
    Some(super::app::RestoreCompareRequest {
        compare_kind: view.compare,
        diff_base: view.base.clone(),
        diff_review: view.review.clone(),
        review_branch,
        base_branch,
        selection: commit_selection,
        reload_commits,
    })
}

fn restore_target_for(
    view: &crate::shell::ViewSnapshot,
    scroll_mode: RestoreScroll,
    jump_span: Option<(usize, usize)>,
) -> super::app::RestoreTarget {
    let force_scroll = matches!(scroll_mode, RestoreScroll::Force);
    let scroll_to = (force_scroll && view.line > 0).then_some(view.line);
    let highlight_only = (scroll_to.is_none() && view.line > 0).then_some(view.line);
    match view.kind {
        crate::shell::ViewKind::None | crate::shell::ViewKind::Settings => {
            super::app::RestoreTarget::None
        }
        crate::shell::ViewKind::Diff => {
            if let Some(line) = scroll_to {
                match jump_load(JumpSource::Diff, &view.path, line, &view.name) {
                    JumpLoad::Diff {
                        path,
                        line,
                        name,
                        context,
                    } => super::app::RestoreTarget::Diff {
                        path,
                        context,
                        scroll_to: Some(line),
                        highlight_only: None,
                        name,
                        jump_span,
                    },
                    JumpLoad::File { path, line, name } => super::app::RestoreTarget::File {
                        path,
                        scroll_to: Some(line),
                        highlight_only: None,
                        name,
                        jump_span,
                    },
                }
            } else {
                super::app::RestoreTarget::Diff {
                    path: view.path.clone(),
                    context: crate::git::FULL_FILE_CONTEXT,
                    scroll_to: None,
                    highlight_only,
                    name: view.name.clone(),
                    jump_span,
                }
            }
        }
        crate::shell::ViewKind::File => super::app::RestoreTarget::File {
            path: view.path.clone(),
            scroll_to,
            highlight_only,
            name: view.name.clone(),
            jump_span,
        },
    }
}

impl super::ReviewApp {
    pub(super) fn capture(&self) -> crate::shell::ViewSnapshot {
        let Some(session) = &self.session else {
            return self.tabs.active().view.clone();
        };
        let (path, kind) = match &session.center {
            Center::None => (String::new(), crate::shell::ViewKind::None),
            Center::Diff { path, .. } => (path.clone(), crate::shell::ViewKind::Diff),
            Center::File { path, .. } => (path.clone(), crate::shell::ViewKind::File),
        };
        crate::shell::ViewSnapshot {
            path: path.clone(),
            kind,
            line: session.highlight_line.unwrap_or(0),
            name: session.land_name.clone(),
            review: session.diff_review.clone(),
            base: session.diff_base.clone(),
            compare: if session.history.selection.is_active() {
                crate::git::CompareKind::Commits
            } else {
                crate::git::CompareKind::Branches
            },
            split: self.diff_mode == DiffMode::Split,
            split_ratio: self.split_ratio,
            highlight_side: session.highlight_side,
            hunk_at: self.hunk_at,
            hunk_index: self.hunk_index,
            address: self.view_address(
                &path,
                session.highlight_line.unwrap_or(0),
                &session.land_name,
            ),
        }
    }

    pub(super) fn sync_tab(&mut self) {
        if self.restoring || self.pending_tabs_rollback.is_some() {
            return;
        }
        // The open file stays in the session under the settings page. Writing it
        // back would turn the settings tab into that file.
        if self.settings_tab_active() {
            return;
        }
        let index = self.tabs.active_index();
        if let Some(slot) = self.selections.get_mut(index) {
            *slot = self.code.selection;
        }
        let Some(session) = &self.session else {
            self.tab_sync = None;
            return;
        };
        let key = super::TabSyncKey {
            tab_id: self.tabs.active().id,
            center_id: session.center.id(),
            line: session.highlight_line.unwrap_or(0),
            compare: if session.history.selection.is_active() {
                crate::git::CompareKind::Commits
            } else {
                crate::git::CompareKind::Branches
            },
            mode: self.diff_mode,
            split_ratio_bits: self.split_ratio.to_bits(),
            hunk_at: self.hunk_at,
            index_generation: self.index_generation,
            index_ready: session.index_ready,
            index_symbols_len: session.index.symbols.len(),
            index_revision: session.index.revision(),
        };
        let active_view = &self.tabs.active().view;
        let center_path = match &session.center {
            Center::None => "",
            Center::Diff { path, .. } | Center::File { path, .. } => path.as_str(),
        };
        let unchanged = self.tab_sync.as_ref().is_some_and(|cached| {
            cached.key == key
                && cached.review_oid == session.review_oid
                && active_view.path == center_path
                && active_view.name == session.land_name
                && active_view.review == session.diff_review
                && active_view.base == session.diff_base
        });
        if unchanged {
            return;
        }
        let review_oid = session.review_oid.clone();
        let view = self.capture();
        self.tabs.active_mut().view = view;
        self.tab_sync = Some(super::TabSyncCache { key, review_oid });
        #[cfg(test)]
        {
            self.tab_sync_recomputes += 1;
        }
    }

    pub(super) fn jumped_view(
        &self,
        path: &str,
        line: u32,
        name: &str,
        source: JumpSource,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.capture();
        if view.path != path {
            view.split_ratio = 0.5;
        }
        path.clone_into(&mut view.path);
        view.kind = match source {
            JumpSource::Diff => crate::shell::ViewKind::Diff,
            JumpSource::File => crate::shell::ViewKind::File,
        };
        view.line = line;
        name.clone_into(&mut view.name);
        view.highlight_side = None;
        view.hunk_at = 0;
        view.hunk_index = None;
        view.address = self.view_address(path, line, name);
        view
    }

    fn view_address(&self, path: &str, line: u32, name: &str) -> String {
        if path.is_empty() {
            return String::new();
        }
        if !name.is_empty()
            && let Some(session) = &self.session
            && let Some(symbol) = session.index.symbol_at(path, line, name)
        {
            return symbol.address.clone();
        }
        let commit = self.session.as_ref().and_then(|session| {
            let diff = matches!(session.center, super::Center::Diff { .. });
            if diff && !session.review_oid.is_empty() {
                Some(session.review_oid.as_str())
            } else {
                None
            }
        });
        if line == 0 {
            reviewable_model::line_span_address(commit.filter(|oid| !oid.is_empty()), path, 0, 0)
        } else {
            reviewable_model::line_address(commit.filter(|oid| !oid.is_empty()), path, line)
        }
    }

    pub(super) fn navigate(&mut self, dest: &crate::shell::ViewSnapshot, target: TabTarget) {
        self.navigate_with_span(dest, target, None);
    }

    pub(super) fn navigate_with_span(
        &mut self,
        dest: &crate::shell::ViewSnapshot,
        target: TabTarget,
        jump_span: Option<(usize, usize)>,
    ) {
        self.sync_tab();
        self.ensure_tabs_rollback();
        match target {
            TabTarget::NewTab => {
                self.tabs.open_new(dest.clone());
                self.selections.push(None);
                self.restore(dest, None, RestoreScroll::Force, jump_span);
            }
            TabTarget::Current => {
                self.tabs.record_jump(dest.clone());
                self.restore(dest, None, RestoreScroll::Force, jump_span);
            }
        }
    }

    /// Record `dest` as the current visit. An exact match of the current entry is left as it is.
    pub(super) fn remember_visit(&mut self, dest: &crate::shell::ViewSnapshot) {
        self.sync_tab();
        if self.tabs.active().view.same_place(dest) {
            return;
        }
        self.navigate(dest, TabTarget::Current);
    }

    pub(super) fn restore(
        &mut self,
        view: &crate::shell::ViewSnapshot,
        selection: Option<CodeSelection>,
        scroll_mode: RestoreScroll,
        jump_span: Option<(usize, usize)>,
    ) {
        if view.kind == crate::shell::ViewKind::Settings {
            self.drop_in_flight_view_load();
            self.tab_sync = None;
            self.pending_tabs_rollback = None;
            return;
        }
        self.tab_sync = None;
        let layout = super::RestoreLayout {
            diff_mode: if view.split {
                DiffMode::Split
            } else {
                DiffMode::Unified
            },
            line: view.line,
            highlight_side: view.highlight_side,
            split_ratio: view.split_ratio,
            split_path: view.path.clone(),
            hunk_at: view.hunk_at,
            hunk_index: view.hunk_index,
            selection,
        };
        let Some((root, current_base, current_review, current_range, compare)) =
            self.session.as_ref().map(|session| {
                let range = if session.three_dot {
                    crate::git::DiffRange::ThreeDot
                } else {
                    crate::git::DiffRange::TwoDot
                };
                (
                    session.root.clone(),
                    session.diff_base.clone(),
                    session.diff_review.clone(),
                    range,
                    restore_compare_for(session, view),
                )
            })
        else {
            self.pending_tabs_rollback = None;
            self.apply_layout_only(&layout);
            return;
        };

        let target = restore_target_for(view, scroll_mode, jump_span);
        if compare.is_none() && matches!(target, super::app::RestoreTarget::None) {
            self.apply_blank_restore(&layout);
            return;
        }

        let title = if !view.path.is_empty() {
            format!("Loading {}", super::app::path_title(&view.path))
        } else if compare.is_some() {
            format!("Restoring {}", view.review)
        } else {
            "Restoring view".to_owned()
        };
        let job = super::app::ViewJob::Restore(Box::new(super::app::RestoreJobRequest {
            root,
            compare,
            current_base,
            current_review,
            current_range,
            target,
            layout,
        }));
        self.start_view_load(title, super::app::ViewLoadMode::TabRestore, None, job);
    }

    pub(super) fn apply_restore_layout(&mut self, layout: &super::RestoreLayout) {
        self.diff_mode = layout.diff_mode;
        self.nav
            .sync_diff_layout_for_side(self.diff_mode, layout.highlight_side);
        if layout.line > 0 {
            self.nav.reset_file_cursor(layout.line);
        } else {
            self.nav.clear_file_cursor();
        }
        self.nav_line_pulse = None;
        self.line_border_fade = None;
        self.split_ratio = layout.split_ratio;
        self.split_path.clone_from(&layout.split_path);
        self.hunk_at = layout.hunk_at;
        self.hunk_index = layout.hunk_index;
    }

    fn apply_layout_only(&mut self, layout: &super::RestoreLayout) {
        self.apply_restore_layout(layout);
        self.jump_span = None;
        self.code.selection = layout.selection;
        self.code.focused = layout.selection.is_some();
    }

    fn apply_blank_restore(&mut self, layout: &super::RestoreLayout) {
        if let Some(wait) = self.view_wait.take() {
            wait.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.view_generation = self.view_generation.saturating_add(1);
        self.deferred_nav = None;
        self.nav.clear_list_cursors();
        self.pending_tabs_rollback = None;
        self.restoring = true;
        self.apply_layout_only(layout);
        self.jump = None;
        if let Some(session) = &mut self.session {
            session.center = Center::None;
            session.highlight_line = None;
            session.highlight_side = None;
            session.scroll_line = None;
            session.scroll_row = None;
            session.land_name.clear();
            session.scroll_name.clear();
            session.highlights = None;
        }
        self.highlight_wait = None;
        self.stop_scope_scan();
        if let Some(session) = &self.session {
            self.code.view_key = super::text_view::view_key(session, self.diff_mode);
        }
        self.restoring = false;
    }

    pub(super) fn go_back_tab(&mut self) {
        self.sync_tab();
        if !self.tabs.can_back() {
            return;
        }
        self.ensure_tabs_rollback();
        let Some(previous) = self.tabs.go_back() else {
            return;
        };
        self.restore(&previous, None, RestoreScroll::Force, None);
    }

    pub(super) fn select_earlier_visit(&mut self, index: usize) {
        self.sync_tab();
        if index >= self.tabs.earlier().len() {
            return;
        }
        self.ensure_tabs_rollback();
        let Some(view) = self.tabs.select_earlier(index) else {
            return;
        };
        self.restore(&view, None, RestoreScroll::Force, None);
    }

    pub(super) fn select_later_visit(&mut self, index: usize) {
        self.sync_tab();
        if index >= self.tabs.later().len() {
            return;
        }
        self.ensure_tabs_rollback();
        let Some(view) = self.tabs.select_later(index) else {
            return;
        };
        self.restore(&view, None, RestoreScroll::Force, None);
    }

    pub(super) fn go_forward_tab(&mut self) {
        self.sync_tab();
        if !self.tabs.can_forward() {
            return;
        }
        self.ensure_tabs_rollback();
        let Some(next) = self.tabs.go_forward() else {
            return;
        };
        self.restore(&next, None, RestoreScroll::Force, None);
    }

    pub(super) fn select_tab(&mut self, index: usize) {
        if index == self.tabs.active_index() || index >= self.tabs.tabs().len() {
            return;
        }
        self.sync_tab();
        self.ensure_tabs_rollback();
        let Some(view) = self.tabs.select(index) else {
            return;
        };
        let selection = self.selections.get(index).copied().flatten();
        self.restore(&view, selection, RestoreScroll::Keep, None);
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        if self.tabs.tabs().len() == 1 && self.settings_tab_active() && index == 0 {
            self.tabs.active_mut().view = crate::shell::ViewSnapshot::blank();
            if let Some(slot) = self.selections.first_mut() {
                *slot = None;
            }
            self.tab_sync = None;
            return;
        }
        self.sync_tab();
        if self.tabs.tabs().len() <= 1 || index >= self.tabs.tabs().len() {
            return;
        }
        if index != self.tabs.active_index() {
            let _ = self.tabs.close(index);
            self.selections.remove(index);
            return;
        }
        self.ensure_tabs_rollback();
        let Some(view) = self.tabs.close(index) else {
            return;
        };
        self.selections.remove(index);
        let selection = self
            .selections
            .get(self.tabs.active_index())
            .copied()
            .flatten();
        self.restore(&view, selection, RestoreScroll::Keep, None);
    }

    /// Open the settings page in its own editor tab, or focus that tab.
    pub(super) fn open_settings_tab(&mut self) {
        if let Some(index) = self
            .tabs
            .tabs()
            .iter()
            .position(|tab| tab.view.kind == crate::shell::ViewKind::Settings)
        {
            self.select_tab(index);
            return;
        }
        self.sync_tab();
        self.drop_in_flight_view_load();
        self.pending_tabs_rollback = None;
        self.tabs.open_new(crate::shell::ViewSnapshot::settings());
        self.selections.push(None);
        self.tab_sync = None;
    }

    pub(super) fn settings_tab_active(&self) -> bool {
        self.tabs.active().view.kind == crate::shell::ViewKind::Settings
    }
}

#[cfg(test)]
mod tests {
    use super::JumpSource;

    #[test]
    fn diff_origin_jump_asks_for_a_diff() {
        match super::jump_load(JumpSource::Diff, "src/lib.rs", 12, "added") {
            super::super::JumpLoad::Diff {
                path,
                line,
                name,
                context,
            } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 12);
                assert_eq!(name, "added");
                assert_eq!(context, super::JUMP_DIFF_CONTEXT);
            }
            super::super::JumpLoad::File { .. } => panic!("a diff jump must ask for a diff"),
        }
        match super::jump_load(JumpSource::File, "src/lib.rs", 4, "kept") {
            super::super::JumpLoad::File { path, line, name } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 4);
                assert_eq!(name, "kept");
            }
            super::super::JumpLoad::Diff { .. } => panic!("a file jump stays in the file"),
        }
        let parsed = crate::diff::parse_unified("@@ -1,1 +1,2 @@\n kept\n+fn added() {}\n");
        let unified = crate::diff::unified_model(&parsed.lines);
        assert_eq!(
            super::super::text_view::diff_row_for_line(
                &parsed,
                &unified,
                2,
                super::super::DiffMode::Unified,
            ),
            Some(2)
        );
    }

    #[test]
    fn sync_tab_skips_redundant_captures_and_invalidates_on_view_change() {
        let dir = crate::test_support::TempDir::with_files(
            "sync-tab-cache",
            &[("src/lib.rs", "fn alpha() {}\nfn beta() {}\n")],
        );
        let index = crate::symbols::index_repo(&dir);
        let alpha_addr = index
            .symbol_at("src/lib.rs", 1, "alpha")
            .expect("alpha symbol")
            .address
            .clone();
        let beta_addr = index
            .symbol_at("src/lib.rs", 2, "beta")
            .expect("beta symbol")
            .address
            .clone();

        let mut app = crate::ui::ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "src/lib.rs",
            "fn alpha() {}\nfn beta() {}\n",
        );
        session.highlight_line = Some(1);
        session.land_name = "alpha".to_owned();
        app.session = Some(session);

        app.sync_tab();
        assert_eq!(app.tab_sync_recomputes, 1);
        assert_eq!(app.tabs.active().view.address, alpha_addr);

        // Steady frames do not recompute capture/view_address, while still syncing selection.
        let sel = crate::ui::CodeSelection {
            anchor: crate::ui::TextLoc { row: 0, col: 0 },
            head: crate::ui::TextLoc { row: 0, col: 5 },
            side: 0,
            dragging: false,
        };
        app.code.selection = Some(sel);
        for _ in 0..5 {
            app.sync_tab();
        }
        assert_eq!(app.tab_sync_recomputes, 1);
        assert_eq!(app.selections[0], Some(sel));

        // Changing highlight_line + land_name invalidates and resolves the new symbol via index.
        {
            let session = app.session.as_mut().expect("session");
            session.highlight_line = Some(2);
            session.land_name = "beta".to_owned();
        }
        app.sync_tab();
        assert_eq!(app.tab_sync_recomputes, 2);
        assert_eq!(app.tabs.active().view.address, beta_addr);

        // Changing diff_mode invalidates once.
        app.diff_mode = crate::ui::DiffMode::Split;
        app.sync_tab();
        assert_eq!(app.tab_sync_recomputes, 3);
        assert!(app.tabs.active().view.split);

        // Replacing center on the same path invalidates once.
        app.session.as_mut().expect("session").center = crate::ui::Center::file(
            "src/lib.rs".to_owned(),
            vec!["fn alpha() {}".to_owned(), "fn beta() {}".to_owned()],
            crate::ui::FileExtent::Full,
        );
        app.sync_tab();
        assert_eq!(app.tab_sync_recomputes, 4);
    }

    #[test]
    fn settings_is_an_editor_tab_and_closing_it_returns_to_the_file() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.tabs.active_mut().view =
            crate::ui::fixtures::view("src/lib.rs", crate::shell::ViewKind::File, 1, "");
        app.open_settings_tab();
        assert_eq!(app.tabs.tabs().len(), 2);
        assert!(app.settings_tab_active());
        assert_eq!(crate::shell::tab_label(&app.tabs.active().view), "Settings");
        app.open_settings_tab();
        assert_eq!(app.tabs.tabs().len(), 2, "a second open focuses the tab");

        app.apply(crate::ui::Cmd::SelectTab(0));
        assert_eq!(app.tabs.active().view.kind, crate::shell::ViewKind::File);
        assert_eq!(
            app.tabs.tabs()[1].view.kind,
            crate::shell::ViewKind::Settings
        );
        app.apply(crate::ui::Cmd::OpenSettings);
        assert!(app.settings_tab_active());
        assert_eq!(app.tabs.tabs().len(), 2);

        let settings_index = app.tabs.active_index();
        app.apply(crate::ui::Cmd::CloseTab(settings_index));
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.tabs.active().view.kind, crate::shell::ViewKind::File);
        assert_eq!(app.tabs.active().view.path, "src/lib.rs");
    }

    #[test]
    fn the_open_file_does_not_replace_the_settings_tab() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            std::path::PathBuf::from("/tmp/reviewable-settings-tab"),
            crate::symbols::SymbolIndex::default(),
            "src/lib.rs",
            "fn alpha() {}\n",
        ));
        app.sync_tab();
        assert_eq!(app.tabs.active().view.path, "src/lib.rs");
        app.open_settings_tab();
        app.sync_tab();
        app.sync_tab();
        assert!(app.settings_tab_active());
        assert_eq!(app.tabs.tabs()[0].view.path, "src/lib.rs");
        assert_eq!(app.tab_sync_recomputes, 1);

        app.apply(crate::ui::Cmd::CloseTab(0));
        assert!(app.settings_tab_active());
        assert_eq!(app.tabs.tabs().len(), 1);
        app.apply(crate::ui::Cmd::CloseTab(0));
        app.sync_tab();
        assert_eq!(app.tabs.active().view.kind, crate::shell::ViewKind::File);
        assert_eq!(app.tabs.active().view.path, "src/lib.rs");
    }
}
