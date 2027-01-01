//! Applying queued UI commands.

use super::picker::PickerTarget;
use crate::ui::Cmd;
use crate::ui::tabs::JumpSource;
use crate::ui::tabs::TabTarget;

struct GotoTarget<'a> {
    name: &'a str,
    file: &'a str,
    line: Option<u32>,
    column: Option<u32>,
    source: JumpSource,
    target: TabTarget,
    role: crate::symbols::NameRole,
    inspection_source: Option<crate::ui::inspection::InspectionSource>,
}

impl Cmd {
    // Keep the event vocabulary exhaustive and never format command payloads.
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::TypeDefinition(..) => "type_definition",
            Self::OpenPath(..) => "open_path",
            Self::Drop(..) => "drop",
            Self::CancelOpen => "cancel_open",
            Self::CancelAnalysis => "cancel_analysis",
            Self::RecoverDependencies(..) => "recover_dependencies",
            Self::CancelDependencies => "cancel_dependencies",
            Self::CancelReviewAnalysis => "cancel_review_analysis",
            Self::CancelViewLoad => "cancel_view_load",
            Self::Browse => "browse",
            Self::Refresh => "refresh",
            Self::GitRead(..) => "git_read",
            Self::CancelGitRead => "cancel_git_read",
            Self::SelectBranch(..) => "select_branch",
            Self::Focus { .. } => "focus",
            Self::Goto { .. } => "goto",
            Self::CallPath { .. } => "call_path",
            Self::References { .. } => "references",
            Self::OpenReference { .. } => "open_reference",
            Self::OpenSymbol { .. } => "open_symbol",
            Self::Picker(..) => "picker",
            Self::ToggleAbout => "toggle_about",
            Self::OpenPage(..) => "open_page",
            Self::Github(..) => "github",
            Self::CloseAbout => "close_about",
            Self::Cli(..) => "cli",
            Self::RefreshCallPath => "refresh_call_path",
            Self::RetargetCallPath { .. } => "retarget_call_path",
            Self::CycleEdge { .. } => "cycle_edge",
            Self::Change { .. } => "change",
            Self::File { .. } => "file",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::SelectEarlier(..) => "select_earlier",
            Self::SelectLater(..) => "select_later",
            Self::MoveTab(..) => "move_tab",
            Self::SelectTab(..) => "select_tab",
            Self::TabMenu(..) => "tab_menu",
            Self::CloseTab(..) => "close_tab",
            Self::PullRequest(..) => "pull_request",
            Self::StepHunk(..) => "step_hunk",
            Self::SidebarTab(..) => "sidebar_tab",
            Self::ClickCommit { .. } => "click_commit",
            Self::SwapCommitSelection => "swap_commit_selection",
            Self::ClearCommitSelection => "clear_commit_selection",
            Self::LoadMoreCommits => "load_more_commits",
            Self::SidebarUpperHeightShare(..) => "sidebar_upper_height_share",
            Self::SetBeforePaneWidthShare(..) => "set_before_pane_width_share",
            Self::RevealHunk { .. } => "reveal_hunk",
            Self::ScrollToRow(..) => "scroll_to_row",
            Self::ScrollToAnnotation { .. } => "scroll_to_annotation",
            Self::RevealScope { .. } => "reveal_scope",
            Self::ScrubMinimap(..) => "scrub_minimap",
            Self::CancelMinimap => "cancel_minimap",
            Self::TrustProject => "trust_project",
            Self::SyntaxOnly => "syntax_only",
            Self::ProjectSearch(..) => "project_search",
            Self::ToggleZen => "toggle_zen",
            Self::ToggleFullscreen => "toggle_fullscreen",
            Self::ChooseZen(..) => "choose_zen",
            Self::NavKey(..) => "nav_key",
            Self::NavG => "nav_g",
            Self::Palette(..) => "palette",
            Self::OpenSettings => "open_settings",
            Self::Settings(..) => "settings",
        }
    }
}

impl crate::ui::ReviewApp {
    #[expect(
        clippy::too_many_lines,
        reason = "keep command routing and navigation updates in one exhaustive match"
    )]
    pub(in crate::ui) fn apply(&mut self, cmd: Cmd) {
        crate::diagnostics::event(
            crate::diagnostics::Level::Trace,
            "command",
            cmd.diagnostic_name(),
        );
        match cmd {
            Cmd::TypeDefinition(target) => self.open_type(&target),
            Cmd::OpenPath(path) => self.start_open_repo(path, crate::ui::OpenKind::AnyPath),
            Cmd::Drop(outcome) => self.apply_drop(outcome),
            Cmd::CancelOpen => self.cancel_open_repo(),
            Cmd::CancelAnalysis => self.cancel_analysis(),
            Cmd::RecoverDependencies(client, download) => {
                self.recover_dependencies(&client, download);
            }
            Cmd::CancelDependencies => self.dependency_refresh = None,
            Cmd::CancelReviewAnalysis => self.pulls.cancel_review_analysis(),
            Cmd::CancelViewLoad => self.cancel_view_load(),
            Cmd::Browse => self.open_picker(),
            Cmd::Refresh => self.refresh_if_open(),
            Cmd::GitRead(kind) => self.start_git_read(kind),
            Cmd::CancelGitRead => self.cancel_git_read(),
            Cmd::SelectBranch(branch) => {
                self.select_branch(branch);
                self.nav_sync_branch();
            }
            Cmd::Change { path, new_tab } => {
                self.open_from_sidebar(&path, JumpSource::Diff, new_tab.into());
            }
            Cmd::File { path, new_tab } => {
                self.open_from_sidebar(&path, JumpSource::File, new_tab.into());
            }
            Cmd::Focus {
                name,
                file,
                line,
                column,
                role,
                inspection_source,
            } => self.apply_focus(&name, &file, line, column, role, inspection_source),
            Cmd::Goto {
                name,
                file,
                line,
                column,
                from_diff,
                new_tab,
                role,
                inspection_source,
            } => {
                self.apply_goto(&GotoTarget {
                    name: &name,
                    file: &file,
                    line,
                    column,
                    source: if from_diff {
                        JumpSource::Diff
                    } else {
                        JumpSource::File
                    },
                    target: new_tab.into(),
                    role,
                    inspection_source,
                });
                self.nav_sync_file(line);
            }
            Cmd::CallPath {
                name,
                file,
                line,
                column,
                role,
                inspection_source,
            } => self.store_call_path(&name, &file, line, column, role, inspection_source),
            Cmd::References {
                name,
                file,
                line,
                column,
                role,
                inspection_source,
            } => self.store_references(&name, &file, line, column, role, inspection_source),
            Cmd::OpenReference {
                pane,
                path,
                line,
                name,
                start,
                end,
            } => {
                self.open_reference(&path, line, &name, start, end, pane);
            }
            Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            } => {
                self.apply_open_symbol(&path, line, &name, &address, pane);
            }
            Cmd::RefreshCallPath => {
                if let Some(session) = &mut self.session {
                    session.inspections.refresh_path();
                }
            }
            Cmd::RetargetCallPath { address, pane } => self.retarget_call_path(&address, pane),
            Cmd::CycleEdge { from, to, pane } => self.cycle_edge(&from, &to, pane),
            Cmd::Picker(action) => self.apply_picker(action),
            Cmd::ToggleAbout => self.toggle_about(),
            Cmd::OpenPage(page, target) => self.navigate(&page.snapshot(), target),
            Cmd::Github(event) => self
                .github
                .apply(event, &self.repaint_ctx.get().cloned().unwrap_or_default()),
            Cmd::CloseAbout => self.about = crate::ui::AboutState::Closed,
            Cmd::Cli(action) => self.apply_cli(action),
            Cmd::StepHunk(key) => self.step_changed_hunk(key),
            Cmd::PullRequest(event) => self.apply_pull_request(event),
            Cmd::SidebarTab(tab) => self.select_sidebar_tab(tab),
            Cmd::ClickCommit { oid, click } => {
                self.click_commit(&oid, click);
                self.nav_sync_commit();
            }
            Cmd::SwapCommitSelection => self.swap_commit_selection(),
            Cmd::ClearCommitSelection => {
                self.clear_commit_selection();
                self.nav_sync_branch();
            }
            Cmd::LoadMoreCommits => self.load_more_commits(),
            Cmd::SidebarUpperHeightShare(ratio) => self.sidebar_upper_height_share = ratio,
            Cmd::SetBeforePaneWidthShare(ratio) if self.in_review() => {
                self.pulls.resize_split(ratio.clamp(0.15, 0.85));
            }
            Cmd::SetBeforePaneWidthShare(ratio) => {
                self.before_pane_width_share = ratio.clamp(0.15, 0.85);
            }
            Cmd::Back => self.go_back_tab(),
            Cmd::Forward => self.go_forward_tab(),
            Cmd::SelectEarlier(index) => self.select_earlier_visit(index),
            Cmd::SelectLater(index) => self.select_later_visit(index),
            Cmd::MoveTab(id, target) => self.move_tab(id, target),
            Cmd::SelectTab(index) => {
                self.select_tab(index);
                self.nav_sync_file(None);
            }
            Cmd::CloseTab(index) => self.close_tab(index),
            Cmd::TabMenu(id, action) => self.apply_tab_menu(id, action),
            Cmd::RevealHunk {
                line,
                row,
                end_row,
                nav,
                side,
                index,
            } => self.apply_hunk_click(line, row, end_row, nav, side, index),
            Cmd::ScrollToRow(row) | Cmd::ScrollToAnnotation { row, .. } => {
                self.apply_scroll_to_row(row);
                if let Cmd::ScrollToAnnotation { key, .. } = cmd {
                    self.code.pending_minimap_scroll =
                        Some(crate::ui::PendingMinimapScroll::Comment(key));
                }
                self.sync_code_position(Some(crate::idx(row.saturating_sub(1))));
            }
            Cmd::RevealScope { row, line, side } => self.apply_reveal_scope(row, line, side),
            Cmd::ScrubMinimap(fraction) => self.apply_scrub_minimap(fraction),
            Cmd::CancelMinimap => self.cancel_minimap_by_user(),
            Cmd::TrustProject => self.choose_trust(crate::analysis::TrustChoice::Trusted),
            Cmd::SyntaxOnly => self.choose_trust(crate::analysis::TrustChoice::Syntax),
            Cmd::ProjectSearch(action) => self.apply_project_search(action),
            Cmd::ToggleZen => self.toggle_zen_without_ctx(),
            Cmd::ToggleFullscreen => self.toggle_fullscreen(),
            Cmd::NavKey(key) => self.apply_nav_key(key, self.frame_time),
            Cmd::ChooseZen(target) => self.choose_zen(target),
            Cmd::NavG => self.apply_nav_g(self.frame_time),
            Cmd::Palette(id) => self.apply_palette(id),
            Cmd::OpenSettings => self.navigate(
                &crate::shell::InternalPage::Settings.snapshot(),
                TabTarget::Current,
            ),
            Cmd::Settings(event) => self.apply_settings_event(event),
        }
    }

    pub(super) fn apply_palette(&mut self, id: crate::ui::command_panel::CommandId) {
        use crate::ui::command_panel::CommandId;
        match id {
            CommandId::OpenWorkspace => self.open_picker(),
            CommandId::Refresh => self.refresh_if_open(),
            CommandId::Pull => self.start_git_read(crate::ui::GitReadKind::Pull),
            CommandId::Fetch => self.start_git_read(crate::ui::GitReadKind::Fetch),
            CommandId::EnterZen | CommandId::ExitZen => self.toggle_zen_without_ctx(),
            CommandId::SetZenHud(hud) => {
                self.apply_settings_event(crate::ui::settings::SettingsEvent::ZenHud(hud));
                if hud == crate::settings::ZenHud::Shown && self.nav_mode == crate::ui::NavMode::Zen
                {
                    self.nav.reveal_at(self.frame_time);
                }
            }
            CommandId::EnterFullscreen | CommandId::ExitFullscreen => {
                self.toggle_fullscreen();
            }
            CommandId::FindInFile if self.in_review() => self.pulls.open_find(),
            CommandId::FindInFile => self.open_find_here(),
            CommandId::SearchProject => self.open_project_search(),

            CommandId::WrapLines | CommandId::ScrollLines => {
                self.line_wrap = self.line_wrap.toggle();
            }
            CommandId::CloseTab => self.close_tab(self.tabs.active_index()),
            CommandId::CloseOtherTabs => self.close_other_tabs(),
            CommandId::CloseTabsToTheRight => self.close_tabs_to_the_right(),
            CommandId::About => self.toggle_about(),
            CommandId::ToggleAiRequestConsole => self.console_open = !self.console_open,
            CommandId::Page(page) => self.navigate(&page.snapshot(), TabTarget::Current),
            // The frame loop closes the window. This arm has no egui context.
            CommandId::Exit => {}
        }
    }

    fn open_type(&mut self, target: &crate::analysis::hover::Target) {
        if let Some(view) = crate::shell::ViewSnapshot::dependency(target) {
            self.navigate(&view, TabTarget::NewTab);
        } else {
            let source = if self
                .session
                .as_ref()
                .is_some_and(|s| matches!(s.center, crate::ui::SourceDocument::Diff { .. }))
            {
                JumpSource::Diff
            } else {
                JumpSource::File
            };
            let view = self.jumped_view_on(
                &target.path,
                target.line,
                &target.name,
                source,
                crate::ui::inspection::InspectionSource::After,
            );
            self.remember_visit(&view);
        }
    }
    fn apply_pull_request(&mut self, event: crate::ui::pulls::Event) {
        use crate::ui::pulls::Event;
        if let Event::Filter(query) = event {
            self.pulls.set_filter(query);
            return;
        }
        // The active tab may still be waiting to restore a different view of this PR.
        // Cancellation must not replace its snapshot with the PR overview.
        if event == Event::CancelOperation {
            self.pulls.cancel_operation();
            return;
        }
        if self.pulls.write_blocks(&event) {
            return;
        }
        if matches!(event, Event::LeaveReview) {
            let local = self.capture();
            self.navigate(&local, TabTarget::Current);
            return;
        }
        if matches!(event, Event::Back) {
            if self.tabs.can_back() {
                self.go_back_tab();
            } else if self.tabs.tabs().len() > 1 {
                self.close_tab(self.tabs.active_index());
            } else {
                self.navigate(&crate::shell::ViewSnapshot::blank(), TabTarget::Current);
            }
            return;
        }
        if event == Event::Refresh && self.github.view.busy.is_some() {
            return;
        }
        if event == Event::Refresh
            && let Some(retry) = self.github.view.retry_action()
        {
            if matches!(retry, crate::ui::github::Event::SignIn) {
                self.navigate(
                    &crate::shell::InternalPage::GitHub.snapshot(),
                    TabTarget::Current,
                );
            }
            self.apply(Cmd::Github(retry));
            return;
        }
        if matches!(event, Event::Connect) {
            self.navigate(
                &crate::shell::InternalPage::GitHub.snapshot(),
                TabTarget::Current,
            );
            return;
        }
        if matches!(event, Event::AllowRepoImages)
            && let Some(repo) = self.pulls.image_repo()
        {
            self.preferences.allow_images(repo);
            return;
        }
        if matches!(event, Event::TrustAuthor)
            && let Some(author) = self.pulls.author_awaiting_trust()
        {
            self.preferences.trust_author(author.clone());
            self.pulls
                .sync_trust(&self.preferences.settings().trusted_pr_authors);
        }
        if let Event::OpenStackPull {
            number,
            title,
            new_tab,
        } = event
        {
            let view = self.pulls.overview_snapshot(number, title);
            self.navigate(&view, new_tab.into());
            return;
        }
        if let Event::ReviewComment(view, new_tab) = event {
            self.navigate(&view, new_tab.into());
            return;
        }
        let target = match event {
            Event::OpenReview(_, true)
            | Event::Browse(_, true)
            | Event::OpenTab(_)
            | Event::FileTab(_) => Some(TabTarget::NewTab),
            Event::Browse(_, false)
            | Event::OpenReview(_, false)
            | Event::Open(_)
            | Event::SelectPrTab(_)
            | Event::Commit(..)
            | Event::Step(_)
            | Event::File(_) => Some(TabTarget::Current),
            _ => None,
        };
        if let (Some(ctx), Some(session)) = (self.repaint_ctx.get(), &self.session) {
            if matches!(event, Event::Predict(_)) {
                self.pulls.handle(event, ctx, &session.root);
                return;
            }
            self.pulls.handle(event, ctx, &session.root);
            let dest = if target.is_some() {
                self.pulls.snapshot()
            } else {
                self.pulls.refreshed_snapshot(&self.tabs.active().view)
            };
            let Some(dest) = dest else {
                return;
            };
            if let Some(target) = target
                && (!self.tabs.active().view.same_place(&dest)
                    || matches!(target, TabTarget::NewTab))
            {
                self.navigate(&dest, target);
            }
            if matches!(
                self.internal_page(),
                Some(crate::shell::InternalPage::PullRequest(_))
            ) {
                self.tabs.active_mut().view = dest;
                self.pulls.remember(self.tabs.active().id);
            }
        }
    }

    fn select_sidebar_tab(&mut self, tab: crate::ui::sidebar::SidebarTab) {
        self.sidebar_tab = tab;
        if tab == crate::ui::sidebar::SidebarTab::Search {
            self.project_search.focus = crate::ui::project_search::FocusRequest::Query;
        }
    }

    fn apply_drop(&mut self, outcome: crate::ui::drop_overlay::DropOutcome) {
        match outcome {
            crate::ui::drop_overlay::DropOutcome::OpenFolder(path) => {
                self.start_open_repo(path, crate::ui::OpenKind::DroppedFolder);
            }
            crate::ui::drop_overlay::DropOutcome::Rejected(message) => self.error = Some(message),
        }
    }

    fn open_from_sidebar(&mut self, path: &str, source: JumpSource, target: TabTarget) {
        if self.in_review() {
            use crate::ui::pulls::Event;
            let new_tab = matches!(target, TabTarget::NewTab);
            match source {
                JumpSource::File => self.apply_pull_request(Event::Browse(
                    crate::shell::PullFile {
                        path: path.into(),
                        line: 0,
                        span: None,
                    },
                    new_tab,
                )),
                JumpSource::Diff => {
                    if let Some(i) = self.pulls.change_index(path) {
                        self.apply_pull_request(if new_tab {
                            Event::FileTab(i)
                        } else {
                            Event::File(i)
                        });
                    }
                }
            }
            return;
        }
        self.open_nav_target(path, source, target);
        self.nav_sync_file(None);
    }

    fn apply_hunk_click(
        &mut self,
        line: u32,
        row: u32,
        end_row: u32,
        nav: Option<u32>,
        side: Option<u8>,
        index: Option<usize>,
    ) {
        // A minimap click during closing comes from painted split rows,
        // while screen_scroll expects the final unified range.
        let (row, end_row) = if self.painted_diff_mode() != self.diff_mode
            && let Some(crate::ui::SourceDocument::Diff { cache, .. }) =
                self.session.as_ref().map(|s| &s.center)
            && let Some(mark) = index.and_then(|i| cache.hunk_marks.get(i))
        {
            let layout = crate::diff::DiffLayout::Unified;
            (
                crate::diff::hunk_scroll_row(mark, layout),
                crate::diff::hunk_scroll_end_row(mark, layout),
            )
        } else {
            (row, end_row)
        };
        self.apply_reveal_hunk(
            line,
            (row, end_row),
            nav,
            side,
            index,
            crate::ui::ScrollPolicy::IfOffscreen,
        );
        self.nav_sync_hunk(side);
    }

    fn apply_focus(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        inspection_source: Option<crate::ui::inspection::InspectionSource>,
    ) {
        let info = self.cursor_from(name, file, line, column, role, inspection_source);
        if let Some(session) = &mut self.session {
            crate::ui::inspection::place_inspection_focus(
                &mut session.inspections,
                inspection_source,
                info,
            );
        }
    }

    fn apply_picker(&mut self, action: crate::ui::PickerAction) {
        match action {
            crate::ui::PickerAction::Up => self.picker_up(),
            crate::ui::PickerAction::Enter(path) => self.picker_enter(path),
            crate::ui::PickerAction::Choose => self.picker_choose(),
            crate::ui::PickerAction::Cancel => self.cancel_picker_load(),
            crate::ui::PickerAction::Close => self.close_picker(),
        }
    }

    fn open_picker(&mut self) {
        // Start alongside the open checkout so switching to a sibling takes one selection.
        let input = self
            .session
            .as_ref()
            .and_then(|s| s.root.parent())
            .and_then(std::path::Path::to_str)
            .unwrap_or(self.path_input.trim())
            .to_owned();
        let pending_label = if input.is_empty() {
            "Locating home folder…".to_owned()
        } else {
            input.clone()
        };
        if let Some(state) = &mut self.picker {
            state.pending_label = pending_label;
        } else {
            self.picker = Some(crate::ui::PickerState {
                input: crate::ui::folder_picker::Input::default(),
                browse: None,
                pending_label,
            });
        }
        self.start_picker_load(PickerTarget::FromInput(input), "Opening folder");
    }

    fn toggle_about(&mut self) {
        self.about = match self.about {
            crate::ui::AboutState::Closed => crate::ui::AboutState::Open,
            crate::ui::AboutState::Open => crate::ui::AboutState::Closed,
        };
    }

    fn apply_cli(&mut self, action: crate::ui::CliAction) {
        match action {
            crate::ui::CliAction::Install => self.start_cli_job(super::jobs::CliOp::Install),
            crate::ui::CliAction::Uninstall => self.start_cli_job(super::jobs::CliOp::Uninstall),
            crate::ui::CliAction::Refresh => self.start_cli_job(super::jobs::CliOp::Inspect),
            crate::ui::CliAction::Cancel => self.cancel_cli_job(),
        }
    }

    fn refresh_if_open(&mut self) {
        if let Some(session) = &self.session {
            crate::diagnostics::event(crate::diagnostics::Level::Info, "repository", "refresh");
            self.start_open_repo(session.root.clone(), crate::ui::OpenKind::AnyPath);
        }
    }

    fn picker_up(&mut self) {
        let Some(parent) = self
            .picker
            .as_ref()
            .and_then(|state| state.browse.as_ref())
            .and_then(|browse| browse.dir.parent())
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        self.picker_enter(parent);
    }

    fn picker_enter(&mut self, path: std::path::PathBuf) {
        if self.picker.is_none() {
            self.picker = Some(crate::ui::PickerState {
                input: crate::ui::folder_picker::Input::default(),
                browse: None,
                pending_label: path.display().to_string(),
            });
        }
        self.start_picker_load(PickerTarget::Directory(path), "Loading folder");
    }

    fn picker_choose(&mut self) {
        let Some(state) = &self.picker else {
            return;
        };
        let Some(browse) = &state.browse else {
            return;
        };
        let dir = state
            .input
            .selected
            .clone()
            .unwrap_or_else(|| browse.dir.clone());
        self.start_open_repo(dir, crate::ui::OpenKind::AnyPath);
    }

    pub(super) fn open_nav_target(&mut self, path: &str, source: JumpSource, target: TabTarget) {
        let dest = self.jumped_view(path, 0, "", source);
        self.navigate(&dest, target);
    }

    fn apply_goto(&mut self, goto: &GotoTarget<'_>) {
        self.jump_span = None;
        let info = self.cursor_from(
            goto.name,
            goto.file,
            goto.line,
            goto.column,
            goto.role,
            goto.inspection_source,
        );
        let found = info
            .best
            .as_ref()
            .map(|symbol| (symbol.address.clone(), symbol.name.clone()));
        if let Some(session) = &mut self.session {
            crate::ui::inspection::place_inspection_focus(
                &mut session.inspections,
                goto.inspection_source,
                info,
            );
        }
        if let Some((address, name)) = found {
            let pane = goto
                .inspection_source
                .unwrap_or(crate::ui::inspection::InspectionSource::After);
            let Some(dest) = self.definition_view(&address, &name, pane) else {
                self.error = Some("The definition is unavailable in this revision.".to_owned());
                return;
            };
            if matches!(goto.source, JumpSource::Diff)
                != (dest.kind == crate::shell::ViewKind::Diff)
            {
                self.error = Some("The view changed before the definition could open.".to_owned());
                return;
            }
            match goto.target {
                TabTarget::NewTab => self.navigate(&dest, TabTarget::NewTab),
                TabTarget::Current => self.remember_visit(&dest),
            }
        }
    }

    fn apply_open_symbol(
        &mut self,
        path: &str,
        line: u32,
        name: &str,
        address: &str,
        pane: crate::ui::inspection::InspectionSource,
    ) {
        self.jump_span = None;
        let Some(dest) = self.definition_view(address, name, pane).filter(|dest| {
            dest.name == name
                && dest
                    .reference
                    .as_ref()
                    .is_some_and(|target| target.source_path == path)
        }) else {
            self.error = Some("The definition is unavailable in this revision.".to_owned());
            return;
        };
        let info = self.cursor_pinned(name, &dest.path, line, Some(pane));
        self.remember_visit(&dest);
        let mut expanded = self.tool_dock.expanded;
        if let Some(session) = &mut self.session {
            crate::ui::inspection::activate_inspection_link(
                &mut expanded,
                &mut session.inspections,
                pane,
                info,
            );
        } else {
            expanded = false;
        }
        self.tool_dock.expanded = expanded;
    }

    pub(super) fn apply_reveal_hunk(
        &mut self,
        line: u32,
        rows: (u32, u32),
        nav: Option<u32>,
        side: Option<u8>,
        index: Option<usize>,
        policy: crate::ui::ScrollPolicy,
    ) {
        self.hunk_at = line;
        self.hunk_index = index;
        self.start_minimap_hunk_flash(line, self.frame_time);
        self.jump_span = None;
        self.code.pending_minimap_scroll = None;
        if let Some(session) = &mut self.session {
            session.highlight_line = nav;
            session.highlight_side = side;
            session.scroll_row = Some((rows.0, rows.1.max(rows.0)));
            session.scroll_line = None;
            session.scroll_policy = policy;
            session.scroll_name.clear();
            session.land_name.clear();
        }
    }

    fn apply_scroll_to_row(&mut self, row: u32) {
        self.deferred_layout_scroll = None;
        self.jump = None;
        self.jump_span = None;
        self.code.pending_minimap_scroll = Some(crate::ui::PendingMinimapScroll::Row(row));
        if let Some(session) = &mut self.session {
            session.scroll_row = None;
            session.scroll_line = None;
            session.scroll_name.clear();
            session.land_name.clear();
        }
    }

    /// Scrolls to the scope and flashes that pane's own line.
    ///
    /// `line` is the gutter number on `side` (base on the left, review on the
    /// right). The outline stays there after the flash fades, and Zen focus
    /// follows the pane that was clicked.
    fn apply_reveal_scope(&mut self, row: u32, line: u32, side: Option<u8>) {
        self.apply_scroll_to_row(row);
        if let Some(session) = &mut self.session {
            if line > 0 {
                session.highlight_line = Some(line);
            }
            session.highlight_side = side;
        }
        if side.is_some() {
            self.nav.sync_diff_layout_for_side(self.diff_mode, side);
        }
        if line > 0 {
            if self.nav_mode == crate::ui::NavMode::Zen
                && self.nav.level() == crate::ui::nav::NavLevel::Hunk
            {
                self.nav.sync_to_scope_line(line);
            }
            self.nav_line_pulse = Some(crate::ui::NavLinePulse::jump(side, line, self.frame_time));
        }
    }

    fn apply_scrub_minimap(&mut self, fraction: f32) {
        self.deferred_layout_scroll = None;
        self.jump = None;
        self.jump_span = None;
        self.code.pending_minimap_scroll = Some(crate::ui::PendingMinimapScroll::Fraction(
            fraction.clamp(0.0, 1.0),
        ));
        if let Some(session) = &mut self.session {
            session.scroll_row = None;
            session.scroll_line = None;
            session.scroll_name.clear();
            session.land_name.clear();
        }
    }
}
