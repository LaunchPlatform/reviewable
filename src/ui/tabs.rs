//! Tabs and the jump history stored on each tab.

use super::CodeSelection;
use super::DiffMode;
use super::JumpLoad;
use super::SourceDocument;
use super::inspection::InspectionSource;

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

impl From<bool> for TabTarget {
    fn from(new_tab: bool) -> Self {
        if new_tab { Self::NewTab } else { Self::Current }
    }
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

fn diff_endpoints(session: &super::RepositorySession) -> crate::shell::DiffEndpoints {
    crate::shell::DiffEndpoints {
        before_oid: session.before_oid().unwrap_or_default().to_owned(),
        after_oid: session.head_oid.clone(),
    }
}

fn restore_compare_for(
    session: &super::RepositorySession,
    view: &crate::shell::ViewSnapshot,
) -> Option<super::app::RestoreCompareRequest> {
    let current_kind = if session.history.selection.is_active() {
        crate::git::CompareKind::Commits
    } else {
        crate::git::CompareKind::Branches
    };
    if current_kind == view.compare
        && session.requested_base == view.requested_base
        && session.requested_head == view.requested_head
    {
        return None;
    }
    let (review_branch, base_branch, commit_selection, reload_commits) = match view.compare {
        crate::git::CompareKind::Branches => {
            let reload = if session.review_branch == view.requested_head {
                super::app::ReloadCommits::No
            } else {
                super::app::ReloadCommits::Yes
            };
            (
                view.requested_head.clone(),
                view.requested_base.clone(),
                super::commits::CommitSelection::None,
                reload,
            )
        }
        crate::git::CompareKind::Commits => {
            let sel = if crate::git::is_empty_tree(&view.requested_base) {
                super::commits::CommitSelection::One {
                    oid: view.requested_head.clone(),
                }
            } else {
                super::commits::CommitSelection::Pair {
                    anchor_oid: view.requested_head.clone(),
                    base_oid: view.requested_base.clone(),
                    head_oid: view.requested_head.clone(),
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
        requested_base: view.requested_base.clone(),
        requested_head: view.requested_head.clone(),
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
        crate::shell::ViewKind::None
        | crate::shell::ViewKind::Internal(_)
        | crate::shell::ViewKind::PullDiff(_)
        | crate::shell::ViewKind::PullReview(_)
        | crate::shell::ViewKind::PullCommits(_) => super::app::RestoreTarget::None,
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
            SourceDocument::None => (String::new(), crate::shell::ViewKind::None),
            SourceDocument::Diff { path, .. } => (path.clone(), crate::shell::ViewKind::Diff),
            SourceDocument::File { path, .. } => (path.clone(), crate::shell::ViewKind::File),
        };
        let endpoints = (kind == crate::shell::ViewKind::Diff).then(|| diff_endpoints(session));
        let active = &self.tabs.active().view;
        let reference = active
            .reference
            .as_ref()
            .filter(|_| {
                active.path == path
                    && active.kind == kind
                    && active.endpoints == endpoints
                    && active.highlight_source
                        == session.highlight_side.map(super::CodePane::split_source)
                    && active.name == session.land_name
                    && active.line == session.highlight_line.unwrap_or(0)
                    && active.requested_head == session.requested_head
                    && active.requested_base == session.requested_base
            })
            .cloned();
        let address = if reference.is_some() {
            active.address.clone()
        } else {
            self.view_address(
                &path,
                session.highlight_line.unwrap_or(0),
                &session.land_name,
                session.highlight_side,
            )
        };
        crate::shell::ViewSnapshot {
            source: None,
            pull: None,
            endpoints,
            reference,
            path,
            kind,
            line: session.highlight_line.unwrap_or(0),
            name: session.land_name.clone(),
            requested_head: session.requested_head.clone(),
            requested_base: session.requested_base.clone(),
            compare: if session.history.selection.is_active() {
                crate::git::CompareKind::Commits
            } else {
                crate::git::CompareKind::Branches
            },
            split: self.diff_mode == DiffMode::Split,
            before_pane_width_share: self.before_pane_width_share,
            highlight_source: session.highlight_side.map(super::CodePane::split_source),
            hunk_at: self.hunk_at,
            hunk_index: self.hunk_index,
            address,
        }
    }

    pub(super) fn internal_page(&self) -> Option<crate::shell::InternalPage> {
        self.tabs.active().view.kind.workspace()
    }

    pub(super) fn sync_tab(&mut self) {
        if self.restoring || self.pending_tabs_rollback.is_some() {
            return;
        }
        if self.internal_page().is_some() {
            // A direct sidebar load can install a document without a tab jump.
            if self
                .session
                .as_ref()
                .is_some_and(|s| !matches!(s.center, SourceDocument::None))
            {
                self.tabs.record_jump(self.capture());
            } else {
                return;
            }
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
            before_pane_width_share_bits: self.before_pane_width_share.to_bits(),
            hunk_at: self.hunk_at,
            index_generation: self.index_generation,
            index_ready: session.index_ready,
            index_symbols_len: session.index.symbols.len(),
            index_revision: session.index.revision(),
        };
        let active_view = &self.tabs.active().view;
        let center_path = match &session.center {
            SourceDocument::None => "",
            SourceDocument::Diff { path, .. } | SourceDocument::File { path, .. } => path.as_str(),
        };
        let unchanged = self.tab_sync.as_ref().is_some_and(|cached| {
            cached.key == key
                && cached.head_oid == session.head_oid
                && active_view.endpoints.as_ref().is_none_or(|saved| {
                    saved.before_oid == session.before_oid().unwrap_or_default()
                        && saved.after_oid == session.head_oid
                })
                && active_view.path == center_path
                && active_view.highlight_source
                    == session.highlight_side.map(super::CodePane::split_source)
                && active_view.name == session.land_name
                && active_view.requested_head == session.requested_head
                && active_view.requested_base == session.requested_base
        });
        if unchanged {
            return;
        }
        let head_oid = session.head_oid.clone();
        let view = self.capture();
        self.tabs.active_mut().view = view;
        self.tab_sync = Some(super::TabSyncCache { key, head_oid });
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
            view.before_pane_width_share = 0.5;
        }
        path.clone_into(&mut view.path);
        view.kind = match source {
            JumpSource::Diff => crate::shell::ViewKind::Diff,
            JumpSource::File => crate::shell::ViewKind::File,
        };
        view.endpoints = match source {
            JumpSource::Diff => self.session.as_ref().map(diff_endpoints),
            JumpSource::File => None,
        };
        view.line = line;
        name.clone_into(&mut view.name);
        view.reference = None;
        view.highlight_source = None;
        view.hunk_at = 0;
        view.hunk_index = None;
        view.address = self.view_address(path, line, name, None);
        view
    }

    /// Resolve a definition by its address in the drawn pane. The syntax
    /// node may begin on a different line from the name itself.
    pub(super) fn definition_view(
        &self,
        address: &str,
        name: &str,
        pane: InspectionSource,
    ) -> Option<crate::shell::ViewSnapshot> {
        let session = self.session.as_ref()?;
        let index = session.index_for(pane)?;
        let (symbol, line, target) = if let Some(symbol) = index.symbol_by_address(address) {
            let mark = index.definition_mark(address)?;
            let target = super::references::reference_target(
                session,
                pane,
                &symbol.path,
                mark.line,
                (mark.start, mark.end),
            )?;
            (symbol, mark.line, target)
        } else {
            // An out-of-line module starts at the top of its file. Place
            // a caret instead of selecting an unrelated token on that line.
            let module = index.module_destination(address, name)?;
            let target = super::references::line_target(session, pane, &module.path)?;
            (module, module.start_line, target)
        };
        let source = match session.center {
            SourceDocument::Diff { .. } => JumpSource::Diff,
            SourceDocument::File { .. } => JumpSource::File,
            SourceDocument::None => return None,
        };
        let mut view = self.jumped_view_on(&symbol.path, line, &symbol.name, source, pane);
        address.clone_into(&mut view.address);
        view.reference = Some(target);
        Some(view)
    }

    /// A symbol target uses the source path, while the changed-files list
    /// and diff loader identify a rename by its destination.
    pub(super) fn jumped_view_on(
        &self,
        path: &str,
        line: u32,
        name: &str,
        source: JumpSource,
        pane: InspectionSource,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.jumped_view(path, line, name, source);
        if matches!(source, JumpSource::Diff) {
            let before = pane == InspectionSource::Before;
            view.highlight_source = Some(if before {
                crate::diff::SourceSide::Before
            } else {
                crate::diff::SourceSide::After
            });
            if before {
                // Unified mode hides deleted rows behind a gutter marker.
                view.split = true;
                if let Some(change) = self.session.as_ref().and_then(|session| {
                    session
                        .changes
                        .iter()
                        .find(|change| change.old_path.as_deref() == Some(path))
                }) {
                    view.path.clone_from(&change.path);
                }
            }
            view.address = self.view_address(
                &view.path,
                line,
                name,
                view.highlight_source.map(super::CodePane::split_index),
            );
        }
        view
    }

    fn view_address(&self, path: &str, line: u32, name: &str, side: Option<u8>) -> String {
        if path.is_empty() {
            return String::new();
        }
        let pane = if side == Some(0) {
            InspectionSource::Before
        } else {
            InspectionSource::After
        };
        let session = self.session.as_ref();
        let path = session.map_or(path, |session| session.source_path(pane, path));
        if !name.is_empty()
            && let Some(index) = session.and_then(|s| s.index_for(pane))
            && let Some(symbol) = index.symbol_at(path, line, name)
        {
            return symbol.address.clone();
        }
        let commit = session.and_then(|session| {
            if !matches!(session.center, SourceDocument::Diff { .. }) {
                return None;
            }
            match pane {
                InspectionSource::Before => session.before_oid(),
                InspectionSource::After | InspectionSource::File => Some(session.head_oid.as_str()),
            }
        });
        if line == 0 {
            reviewable_model::line_span_address(commit.filter(|oid| !oid.is_empty()), path, 0, 0)
        } else {
            reviewable_model::line_address(commit.filter(|oid| !oid.is_empty()), path, line)
        }
    }

    pub(super) fn navigate_patch(&mut self, request: super::text_view::PatchNavigation) {
        use super::text_view::PatchNavigation;
        match request {
            PatchNavigation::Dependency(view) => self.navigate(&view, TabTarget::NewTab),
            PatchNavigation::DefinitionTab(pane, file) => {
                if let Some(view) = self.pulls.jump_view(pane, file) {
                    self.navigate(&view, TabTarget::NewTab);
                }
            }
            PatchNavigation::File { file, from } => {
                if let Some(view) = self.pulls.jump_view(InspectionSource::After, file) {
                    self.record_patch_departure(InspectionSource::After, from, &view);
                    self.navigate(&view, TabTarget::Current);
                }
            }
            PatchNavigation::InPlace { jump, from } => {
                if let Some(view) = self.pulls.local_destination(jump) {
                    self.record_patch_departure(jump.pane, from, &view);
                    // The viewer already queued the scroll. Restoring would reset Context.
                    self.tabs.record_jump(view);
                }
            }
        }
    }

    fn record_patch_departure(
        &mut self,
        pane: InspectionSource,
        from: Option<u32>,
        dest: &crate::shell::ViewSnapshot,
    ) {
        let view = &self.tabs.active().view;
        if let Some(line) = from
            && let Some(origin) = self.pulls.patch_location(pane, line, None)
            && (view.line != line || view.highlight_source != origin.highlight_source)
            && !self.tabs.repeats_jump(&origin, dest)
        {
            self.tabs.active_mut().view = origin;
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
        if dest.kind.workspace().is_some() && self.pending_tabs_rollback.is_some() {
            self.cancel_view_load();
        }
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
        self.code.type_hover = None;
        self.tab_sync = None;
        let jump_span = view
            .reference
            .as_ref()
            .map(|target| target.span)
            .or(jump_span);
        let layout = super::RestoreLayout {
            reference: view.reference.clone(),
            diff_mode: if view.split {
                DiffMode::Split
            } else {
                DiffMode::Unified
            },
            line: view.line,
            highlight_side: view.highlight_source.map(super::CodePane::split_index),
            before_pane_width_share: view.before_pane_width_share,
            split_path: view.path.clone(),
            hunk_at: view.hunk_at,
            hunk_index: view.hunk_index,
            selection,
        };
        if let Some(page) = view.kind.workspace() {
            self.pulls.detach();
            if page == crate::shell::InternalPage::ShellCommand {
                self.restore_cli_page();
            }
            // Internal routes never compare branches or load a path from Git.
            self.hover = None;
            self.occurrence = None;
            self.apply_blank_restore(&super::RestoreLayout {
                diff_mode: self.diff_mode,
                ..layout
            });
            return;
        }
        let Some(session) = self.session.as_ref() else {
            self.pending_tabs_rollback = None;
            self.apply_layout_only(&layout);
            return;
        };

        let compare = restore_compare_for(session, view);
        let target = restore_target_for(view, scroll_mode, jump_span);
        if compare.is_none() && matches!(target, super::app::RestoreTarget::None) {
            self.apply_blank_restore(&layout);
            return;
        }

        let title = if !view.path.is_empty() {
            format!("Loading {}", super::app::path_title(&view.path))
        } else if compare.is_some() {
            format!("Restoring {}", view.requested_head)
        } else {
            "Restoring view".to_owned()
        };
        let job = super::app::ViewJob::Restore(Box::new(super::app::RestoreJobRequest {
            root: session.root.clone(),
            compare,
            current_before_oid: session.before_oid().unwrap_or_default().to_owned(),
            current_after_oid: session.head_oid.clone(),
            current_changes: std::sync::Arc::clone(&session.changes),
            saved_endpoints: view.endpoints.clone(),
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
        self.before_pane_width_share = layout.before_pane_width_share;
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
        let was_diff = self
            .session
            .as_ref()
            .is_some_and(|s| s.index_oid().is_some());
        let suspend = was_diff
            && matches!(
                self.internal_page(),
                Some(crate::shell::InternalPage::RustSource(_))
            );
        self.jump = None;
        if let Some(session) = &mut self.session {
            session.suspended_revision = suspend.then(|| session.head_oid.clone());
            session.center = SourceDocument::None;
            session.highlight_line = None;
            session.highlight_side = None;
            session.scroll_line = None;
            session.scroll_row = None;
            session.land_name.clear();
            session.scroll_name.clear();
            session.highlights = None;
        }
        self.cancel_document_jobs();
        if was_diff && !suspend {
            if self.internal_page().is_some() {
                // The next document restore will index the requested sources.
                self.cancel_index();
                self.clear_revision_index();
            } else {
                self.restart_index();
            }
        }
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

    /// Ctrl+W and Cmd+W close the current tab.
    ///
    /// Taken before widgets paint, so a focused text field does not treat the
    /// chord as "delete previous word". An open menu is dismissed so it cannot
    /// roll the close back. Shift and Alt stay free. The folder picker keeps
    /// the key. The last tab stays open.
    pub(super) fn take_close_tab_shortcut(&self, ctx: &egui::Context) -> bool {
        if self.picker.is_some() {
            return false;
        }
        let pressed = ctx.input_mut(consume_close_tab_key);
        if !pressed || self.tabs.tabs().len() <= 1 {
            return false;
        }
        // Menus read egui memory, which still has last frame's popup here.
        // `Context::any_popup_open` is empty until a popup paints later.
        egui::Popup::close_all(ctx);
        true
    }

    pub(super) fn close_tab(&mut self, index: usize) {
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

    pub(super) fn apply_tab_menu(&mut self, id: u64, action: super::tab_bar::TabAction) {
        use super::tab_bar::TabAction;
        let Some(index) = self.tabs.tabs().iter().position(|t| t.id == id) else {
            return;
        };
        match action {
            TabAction::OpenPull | TabAction::OpenPullNewTab => {
                let Some(page @ crate::shell::InternalPage::PullRequest(_)) =
                    self.tabs.tabs()[index].view.kind.workspace()
                else {
                    return;
                };
                let mut overview = page.snapshot();
                // Preserve the repository guard even when opening a background
                // tab, but do not restore its file or commit comparison.
                overview.pull = self.tabs.tabs()[index].view.pull.clone();
                if let Some(visit) = overview.pull.as_mut() {
                    visit.file = None;
                    visit.diff_span = None;
                    visit.comment_id = None;
                    visit.anchor_oid = None;
                }
                if action == TabAction::OpenPullNewTab {
                    self.navigate(&overview, TabTarget::NewTab);
                } else {
                    self.select_tab(index);
                    self.navigate(&overview, TabTarget::Current);
                }
            }
            TabAction::Duplicate => {
                self.sync_tab();
                let view = self.tabs.tabs()[index].view.clone();
                self.navigate(&view, TabTarget::NewTab);
            }
            TabAction::Close => self.close_tabs_by_id(&[id]),
            TabAction::CloseOthers => self.close_except(id),
            TabAction::CloseRight => self.close_after(index),
        }
    }

    pub(super) fn move_tab(&mut self, id: u64, target: u64) {
        let reorder = |tabs: &mut crate::shell::TabStrip,
                       selections: &mut Vec<Option<CodeSelection>>,
                       target: u64| {
            let (from, to) = tabs.move_tab(id, target)?;
            let selection = selections.remove(from);
            selections.insert(to, selection);
            Some((from, to))
        };
        let Some((from, to)) = reorder(&mut self.tabs, &mut self.selections, target) else {
            return;
        };
        // A newly opened destination can disappear on cancellation. Mirror
        // the move as far as the last crossed tab in the saved strip.
        if let Some(saved) = &mut self.pending_tabs_rollback {
            let tabs = self.tabs.tabs();
            let saved_ids: std::collections::HashSet<_> =
                saved.tabs.tabs().iter().map(|tab| tab.id).collect();
            let exists = |tab: &&crate::shell::TabState| saved_ids.contains(&tab.id);
            let crossed = if from < to {
                tabs[from..to].iter().rfind(exists)
            } else {
                tabs[to + 1..=from].iter().find(exists)
            };
            if let Some(tab) = crossed {
                let _ = reorder(&mut saved.tabs, &mut saved.selections, tab.id);
            }
        }
    }

    pub(super) fn close_other_tabs(&mut self) {
        self.close_except(self.tabs.active().id);
    }

    fn close_except(&mut self, active_id: u64) {
        let closing: Vec<u64> = self
            .tabs
            .tabs()
            .iter()
            .filter(|tab| tab.id != active_id)
            .map(|tab| tab.id)
            .collect();
        self.close_tabs_by_id(&closing);
    }

    pub(super) fn close_tabs_to_the_right(&mut self) {
        self.close_after(self.tabs.active_index());
    }

    fn close_after(&mut self, active: usize) {
        let closing: Vec<u64> = self
            .tabs
            .tabs()
            .iter()
            .skip(active.saturating_add(1))
            .map(|tab| tab.id)
            .collect();
        self.close_tabs_by_id(&closing);
    }

    fn close_tabs_by_id(&mut self, ids: &[u64]) {
        if ids.is_empty() {
            return;
        }
        // Higher indexes first, so removing one does not shift a tab still to be closed.
        let indexes: Vec<usize> = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, tab)| ids.contains(&tab.id))
            .map(|(index, _)| index)
            .collect();
        for index in indexes {
            self.close_tab(index);
        }
        self.forget_closed_tabs_in_rollback(ids);
    }

    /// Drop closed tabs from the in-flight navigation snapshot.
    ///
    /// Cancel and a direct load restore that snapshot. Leaving a closed tab in
    /// it would bring the tab back. The snapshot's active tab stays: it is the
    /// file still on screen, and cancel puts that tab back on purpose.
    fn forget_closed_tabs_in_rollback(&mut self, ids: &[u64]) {
        let Some(rollback) = &mut self.pending_tabs_rollback else {
            return;
        };
        let on_screen = rollback.tabs.active().id;
        let indexes: Vec<usize> = rollback
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, tab)| tab.id != on_screen && ids.contains(&tab.id))
            .map(|(index, _)| index)
            .collect();
        for index in indexes {
            if rollback.tabs.close(index).is_none() {
                continue;
            }
            if index < rollback.selections.len() {
                rollback.selections.remove(index);
            }
        }
    }
}

/// The first press closes one tab. Repeats are eaten so a held key does not
/// restart a view load on every frame, and so a text field does not treat the
/// repeat as "delete previous word".
fn consume_close_tab_key(input: &mut egui::InputState) -> bool {
    let mut close = false;
    input.events.retain(|event| {
        let egui::Event::Key {
            key: egui::Key::W,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = event
        else {
            return true;
        };
        if modifiers.alt || modifiers.shift {
            return true;
        }
        let command = modifiers.command || modifiers.ctrl || modifiers.mac_cmd;
        if !command {
            return true;
        }
        if !repeat {
            close = true;
        }
        false
    });
    close
}

#[cfg(test)]
mod tests {
    use super::JumpSource;

    #[test]
    fn blank_restore_cancels_all_document_workers() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc;

        let mut app = crate::ui::ReviewApp::new(None);
        let highlight = Arc::new(AtomicBool::new(false));
        let scope = Arc::new(AtomicBool::new(false));
        let minimap = Arc::new(AtomicBool::new(false));
        app.highlight_wait = Some(crate::ui::HighlightWait::fixture(
            Arc::clone(&highlight),
            mpsc::channel().1,
        ));
        app.scope_wait = Some(crate::ui::ScopeWait::fixture(
            Arc::clone(&scope),
            mpsc::channel().1,
        ));
        app.code.minimap.wait = Some(crate::ui::MinimapWait {
            generation: app.code.minimap.generation,
            progress_visible: false,
            cancel: Arc::clone(&minimap),
            rx: mpsc::channel().1,
        });

        app.session = Some(crate::ui::fixtures::file_session(
            std::path::PathBuf::from("repo"),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "fn example() {}",
        ));
        app.restore(
            &crate::shell::ViewSnapshot::blank(),
            None,
            super::RestoreScroll::Keep,
            None,
        );

        assert!(matches!(
            app.session.as_ref().expect("session").center,
            super::SourceDocument::None
        ));
        assert!(highlight.load(Ordering::Relaxed));
        assert!(scope.load(Ordering::Relaxed));
        assert!(minimap.load(Ordering::Relaxed));
        assert!(app.highlight_wait.is_none());
        assert!(app.scope_wait.is_none());
        assert!(app.code.minimap.wait.is_none());
    }

    #[test]
    fn definition_history_uses_the_name_token_on_its_own_line() {
        let source = "pub fn\r\n    target() {}\r\n";
        let dir =
            crate::test_support::TempDir::with_files("definition-mark", &[("lib.rs", source)]);
        let index = crate::symbols::index_repo(&dir);
        let address = index
            .symbol_at("lib.rs", 1, "target")
            .unwrap()
            .address
            .clone();
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            index,
            "lib.rs",
            source,
        ));
        let pane = super::InspectionSource::After;
        let dest = app
            .definition_view(&address, "target", pane)
            .expect("definition");
        assert_eq!(dest.line, 2);
        let target = dest.reference.as_ref().unwrap();
        assert_eq!(target.span, (4, 10));
        assert_eq!(target.token, "target");
        assert_eq!(target.source_path, "lib.rs");
        assert!(
            app.definition_view(&address, "target", super::InspectionSource::Before)
                .is_none()
        );
        assert!(
            app.definition_view("reviewable://commit/elsewhere/lib.rs", "target", pane)
                .is_none()
        );
    }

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
    fn moving_tabs_preserves_selection_history_and_order_on_cancel() {
        use crate::shell::InternalPage;
        let mut app = crate::ui::ReviewApp::new(None);
        let first = app.tabs.active().id;
        app.tabs.open_new(InternalPage::Settings.snapshot());
        let second = app.tabs.active().id;
        app.tabs.record_jump(InternalPage::GitHub.snapshot());
        let selection = crate::ui::CodeSelection {
            anchor: crate::ui::TextLoc { row: 0, col: 0 },
            head: crate::ui::TextLoc { row: 0, col: 5 },
            display_pane: crate::ui::CodePane::Single,
            dragging: false,
        };
        app.selections.push(Some(selection));
        app.ensure_tabs_rollback();
        app.tabs.open_new(InternalPage::ShellCommand.snapshot());
        app.selections.push(None);
        let third = app.tabs.active().id;
        app.apply(crate::ui::Cmd::MoveTab(first, third));
        assert_eq!(app.tabs.active().id, third);
        assert_eq!(app.selections, [Some(selection), None, None]);
        app.rollback_pending_tabs();
        assert_eq!(app.tabs.active_index(), 0);
        assert_eq!(app.tabs.active().id, second);
        assert_eq!(app.selections, [Some(selection), None]);
        assert_eq!(app.tabs.go_back(), Some(InternalPage::Settings.snapshot()));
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
            display_pane: crate::ui::CodePane::Single,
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
        app.session.as_mut().expect("session").center = crate::ui::SourceDocument::file(
            "src/lib.rs".to_owned(),
            vec!["fn alpha() {}".to_owned(), "fn beta() {}".to_owned()],
            crate::ui::FileExtent::Full,
        );
        app.sync_tab();
        assert_eq!(app.tab_sync_recomputes, 4);
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn file_tab(path: &str) -> crate::shell::ViewSnapshot {
        let mut view = crate::shell::ViewSnapshot::blank();
        view.path = path.to_owned();
        view.kind = crate::shell::ViewKind::File;
        view
    }

    fn open_tabs(app: &mut crate::ui::ReviewApp, paths: &[&str]) {
        let Some((first, rest)) = paths.split_first() else {
            return;
        };
        app.tabs.active_mut().view = file_tab(first);
        for path in rest {
            app.tabs.open_new(file_tab(path));
            app.selections.push(None);
        }
    }

    fn run_frame(
        ctx: &egui::Context,
        app: &mut crate::ui::ReviewApp,
        events: Vec<egui::Event>,
        time: f64,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 700.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn github_page_keeps_the_fullscreen_shortcut() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            "repo".into(),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "fn a() {}",
        ));
        app.nav_mode = crate::ui::NavMode::Zen;
        app.apply(crate::ui::Cmd::OpenPage(
            crate::shell::InternalPage::GitHub,
            super::TabTarget::Current,
        ));
        run_frame(
            &egui::Context::default(),
            &mut app,
            vec![key(egui::Key::F, egui::Modifiers::NONE)],
            0.1,
        );
        assert!(
            app.fullscreen == crate::ui::Fullscreen::Active,
            "F should toggle fullscreen on GitHub"
        );
    }

    #[test]
    fn rust_source_tabs_keep_the_snapshot_across_history_and_close() {
        use crate::analysis::hover::{Source, Target};
        use crate::shell::InternalPage;
        use crate::ui::Cmd;
        let mut app = crate::ui::ReviewApp::new(None);
        app.apply(Cmd::OpenPage(
            InternalPage::Settings,
            super::TabTarget::Current,
        ));
        let source = std::sync::Arc::new(Source {
            label: "dep-1/src/lib.rs".into(),
            lines: vec!["pub struct User;".into(); 200],
            syntax: None,
        });
        app.apply(Cmd::TypeDefinition(Target {
            name: "User".into(),
            line: 125,
            external: Some(source),
            ..Default::default()
        }));
        assert_eq!(app.tabs.tabs().len(), 2);
        let view = app.tabs.active().view.clone();
        assert_eq!(crate::shell::tab_label(&view), "User · Rust");
        assert!(!view.address.contains("dep-1"));
        assert_eq!(view.line, 125);
        let ctx = egui::Context::default();
        run_frame(&ctx, &mut app, vec![], 0.1);
        app.apply(Cmd::OpenPage(
            InternalPage::GitHub,
            super::TabTarget::Current,
        ));
        app.apply(Cmd::Back);
        assert_eq!(app.tabs.active().view, view);
        app.close_tab(app.tabs.active_index());
        assert_eq!(app.internal_page(), Some(InternalPage::Settings));
    }

    #[test]
    fn settings_and_github_share_navigation_without_a_checkout() {
        use super::TabTarget;
        use crate::shell::InternalPage::{GitHub, Settings};
        use crate::ui::Cmd;
        let mut app = crate::ui::ReviewApp::new(None);
        let ctx = egui::Context::default();
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::Comma, egui::Modifiers::COMMAND)],
            0.,
        );
        assert_eq!(app.internal_page(), Some(Settings));
        run_frame(&ctx, &mut app, vec![], 0.1);
        assert_eq!(
            crate::shell::tab_label(&app.tabs.active().view),
            "User Settings"
        );
        assert_eq!(app.tabs.active().view.address, "reviewable://settings");
        app.apply(Cmd::OpenPage(GitHub, TabTarget::Current));
        app.apply(Cmd::Back);
        assert_eq!(app.internal_page(), Some(Settings));
        app.apply(Cmd::Forward);
        assert_eq!(app.internal_page(), Some(GitHub));
        app.apply(Cmd::OpenPage(Settings, TabTarget::NewTab));
        assert_eq!(app.tabs.tabs().len(), 2);
        app.close_tab(app.tabs.active_index());
        assert_eq!(app.internal_page(), Some(GitHub));
    }

    #[test]
    fn pull_request_pages_restore_by_number_and_close_without_a_checkout() {
        use super::TabTarget;
        use crate::shell::InternalPage::PullRequest;
        use crate::ui::Cmd;
        let mut app = crate::ui::ReviewApp::new(None);
        app.apply(Cmd::OpenPage(PullRequest(11), TabTarget::Current));
        app.apply(Cmd::OpenPage(PullRequest(21), TabTarget::Current));
        app.apply(Cmd::Back);
        assert_eq!(app.internal_page(), Some(PullRequest(11)));
        assert_eq!(app.tabs.active().view.address, "reviewable://pull/11");
        app.apply(Cmd::Forward);
        assert_eq!(
            crate::shell::tab_label(&app.tabs.active().view),
            "Pull request #21"
        );
        app.apply(Cmd::OpenPage(PullRequest(22), TabTarget::NewTab));
        assert_eq!(app.tabs.tabs().len(), 2);
        app.close_tab(1);
        assert_eq!(app.internal_page(), Some(PullRequest(21)));
    }

    #[test]
    fn console_toggle_preserves_the_active_review() {
        use crate::ui::{Cmd, command_panel::CommandId};
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs"]);
        let before = app.tabs.active().view.clone();
        let count = app.tabs.tabs().len();
        for open in [true, false] {
            app.apply(Cmd::Palette(CommandId::ToggleAiRequestConsole));
            assert_eq!(app.console_open, open);
            assert_eq!(app.tabs.tabs().len(), count);
            assert_eq!(app.tabs.active().view.path, before.path);
            assert_eq!(app.tabs.active().view.address, before.address);
        }
    }

    #[test]
    fn ai_settings_use_normal_history_and_tab_navigation() {
        use super::TabTarget;
        use crate::shell::InternalPage;
        use crate::ui::Cmd;
        let (page, address) = (InternalPage::AiModels, "reviewable://settings/ai-models");
        for checkout in [false, true] {
            let mut app = crate::ui::ReviewApp::new(None);
            if checkout {
                open_tabs(&mut app, &["src/kept.rs"]);
            }
            let before = app.tabs.active().view.clone();
            app.apply(Cmd::OpenPage(page, TabTarget::Current));
            assert_eq!(app.tabs.active().view.address, address);
            app.apply(Cmd::Back);
            assert_eq!(app.tabs.active().view.path, before.path);
            app.apply(Cmd::Forward);
            let count = app.tabs.tabs().len();
            app.apply(Cmd::OpenPage(page, TabTarget::NewTab));
            assert_eq!(app.tabs.tabs().len(), count + 1);
            app.close_tab(app.tabs.active_index());
            assert_eq!(app.internal_page(), Some(page));
        }
    }
    #[test]
    fn github_page_uses_real_history_and_tabs_without_a_checkout() {
        use super::TabTarget;
        use crate::shell::InternalPage;
        use crate::ui::Cmd;
        let mut app = crate::ui::ReviewApp::new(None);
        let ctx = egui::Context::default();
        app.apply(Cmd::Palette(crate::ui::command_panel::CommandId::Page(
            InternalPage::GitHub,
        )));
        run_frame(&ctx, &mut app, vec![], 0.0);
        let labels = crate::ui::tab_bar::TabBarLabels::of(&app.tabs);
        assert_eq!(
            labels.props(&app.tabs).icons,
            &[crate::ui::page_icon::PageIcon::internal(
                InternalPage::GitHub
            )]
        );
        app.apply(Cmd::OpenPage(InternalPage::GitHub, TabTarget::Current));
        assert_eq!(app.tabs.earlier().len(), 1);
        assert_eq!(
            crate::shell::tab_label(&app.tabs.active().view),
            "GitHub connection"
        );
        app.apply(Cmd::Back);
        assert!(app.internal_page().is_none());
        assert_eq!(
            crate::shell::history_label(&app.tabs.later()[0]),
            "GitHub connection"
        );
        app.apply(Cmd::Forward);
        app.apply(Cmd::OpenPage(InternalPage::GitHub, TabTarget::NewTab));
        assert_eq!(app.tabs.tabs().len(), 2);
        assert!(!app.tabs.can_back());
        app.github.view.signing_in = true;
        app.github.view.code = Some("DISPLAY".into());
        app.close_tab(1);
        run_frame(&ctx, &mut app, vec![], 0.1);
        assert_eq!(app.github.view.code.as_deref(), Some("DISPLAY"));
        app.apply(Cmd::Back);
        run_frame(&ctx, &mut app, vec![], 0.2);
        assert!(app.github.view.code.is_none());
        app.apply(Cmd::Forward);
        assert_eq!(app.tabs.active().view, InternalPage::GitHub.snapshot());
        assert!(!app.github.view.signing_in);
    }

    #[test]
    fn ctrl_or_cmd_w_closes_the_active_tab_and_leaves_the_last_one() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
        assert_eq!(app.tabs.active().view.path, "src/active.rs");

        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::COMMAND)],
            0.1,
        );
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.tabs.active().view.path, "src/kept.rs");
        assert_eq!(app.selections.len(), 1);
        assert!(app.pending_tabs_rollback.is_none());

        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            0.2,
        );
        assert_eq!(app.tabs.tabs().len(), 1, "the last tab stays open");
        assert_eq!(app.tabs.active().view.path, "src/kept.rs");
    }

    #[test]
    fn close_tab_chord_matches_ctrl_and_cmd_without_shift_or_alt() {
        let cases = [
            (egui::Modifiers::CTRL, true),
            (egui::Modifiers::COMMAND, true),
            (
                egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                },
                true,
            ),
            (
                egui::Modifiers {
                    mac_cmd: true,
                    command: true,
                    ..Default::default()
                },
                true,
            ),
            (egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), false),
            (egui::Modifiers::CTRL.plus(egui::Modifiers::ALT), false),
            (egui::Modifiers::NONE, false),
        ];
        for (modifiers, closes) in cases {
            let ctx = egui::Context::default();
            let mut app = crate::ui::ReviewApp::new(None);
            open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
            run_frame(&ctx, &mut app, vec![key(egui::Key::W, modifiers)], 0.1);
            let left = app.tabs.tabs().len();
            if closes {
                assert_eq!(left, 1, "modifiers {modifiers:?} close the active tab");
                assert_eq!(app.tabs.active().view.path, "src/kept.rs");
            } else {
                assert_eq!(left, 2, "modifiers {modifiers:?} leave both tabs open");
            }
        }

        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
        run_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            0.2,
        );
        assert_eq!(app.tabs.tabs().len(), 2, "releasing W does not close a tab");
    }

    #[test]
    fn a_repeated_close_tab_chord_does_not_close_another_tab() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/a.rs", "src/b.rs", "src/c.rs"]);
        app.command_panel
            .open(crate::ui::command_panel::PanelMode::Files);
        run_frame(&ctx, &mut app, Vec::new(), 0.05);
        run_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Text("alpha".to_owned())],
            0.1,
        );
        assert_eq!(app.command_panel.query(), "alpha");

        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            0.2,
        );
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.tabs.active().view.path, "src/b.rs");

        let repeat = egui::Event::Key {
            key: egui::Key::W,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: egui::Modifiers::CTRL,
        };
        run_frame(&ctx, &mut app, vec![repeat], 0.3);
        assert_eq!(
            app.tabs.tabs().len(),
            2,
            "a key repeat does not close again"
        );
        assert_eq!(
            app.command_panel.query(),
            "alpha",
            "the repeat is consumed so the field keeps its text"
        );
    }

    #[test]
    fn close_tab_chord_waits_for_the_folder_picker() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
        app.picker = Some(crate::ui::PickerState {
            input: crate::ui::folder_picker::Input::default(),
            browse: None,
            pending_label: String::new(),
        });
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::COMMAND)],
            0.1,
        );
        assert_eq!(app.tabs.tabs().len(), 2, "the folder picker keeps the key");
    }

    #[test]
    fn close_tab_chord_closes_the_cli_page() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
        app.apply(crate::ui::Cmd::OpenPage(
            crate::shell::InternalPage::ShellCommand,
            super::TabTarget::Current,
        ));
        assert!(app.cli_wait.is_some());
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            0.2,
        );
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.tabs.active().view.path, "src/kept.rs");
    }

    #[test]
    fn close_tab_chord_closes_the_tab_without_editing_a_focused_query() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);
        app.command_panel
            .open(crate::ui::command_panel::PanelMode::Files);
        run_frame(&ctx, &mut app, Vec::new(), 0.1);
        run_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Text("alpha".to_owned())],
            0.2,
        );
        assert_eq!(
            app.command_panel.query(),
            "alpha",
            "the command field must be focused before the chord"
        );

        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::W, egui::Modifiers::CTRL)],
            0.3,
        );
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.tabs.active().view.path, "src/kept.rs");
        assert_eq!(
            app.command_panel.query(),
            "alpha",
            "Ctrl+W closes the tab instead of deleting a word"
        );
        assert!(app.command_panel.is_open());
    }

    #[test]
    fn close_tab_chord_dismisses_an_open_menu_before_it_can_undo_the_close() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        open_tabs(&mut app, &["src/kept.rs", "src/active.rs"]);

        let mut popup_id = None;
        let open_menu = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 700.0),
            )),
            time: Some(0.1),
            ..Default::default()
        };
        let mut output = ctx.run_ui(open_menu, |ui| {
            let response = ui.button("history");
            let id = response.id.with("popup");
            popup_id = Some(id);
            egui::Popup::menu(&response).id(id).show(|ui| {
                let _ = ui.button("earlier");
            });
            egui::Popup::open_id(ui.ctx(), id);
        });
        output.textures_delta.clear();
        let popup_id = popup_id.expect("menu id");
        assert!(egui::Popup::is_id_open(&ctx, popup_id));

        let mut menu_ran = false;
        let close_tab = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 700.0),
            )),
            time: Some(0.2),
            events: vec![key(egui::Key::W, egui::Modifiers::COMMAND)],
            ..Default::default()
        };
        let mut output = ctx.run_ui(close_tab, |ui| {
            assert!(app.take_close_tab_shortcut(ui.ctx()));
            app.close_tab(app.tabs.active_index());
            let response = ui.button("history");
            egui::Popup::menu(&response).id(popup_id).show(|ui| {
                menu_ran = true;
                let _ = ui.button("earlier");
            });
        });
        output.textures_delta.clear();

        assert!(!menu_ran, "the menu must not run after the tab closes");
        assert!(!egui::Popup::is_id_open(&ctx, popup_id));
        assert_eq!(app.tabs.tabs().len(), 1);
        assert_eq!(app.tabs.active().view.path, "src/kept.rs");
    }
}
