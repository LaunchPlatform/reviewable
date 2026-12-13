//! Applying queued UI commands.

use super::picker::FolderBrowse;
use super::picker::browse_start;
use crate::ui::Center;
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
    explain: Option<crate::ui::explain::ExplainPane>,
}

impl crate::ui::ReviewApp {
    pub(in crate::ui) fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenPath => self.open_input(),
            Cmd::Drop(outcome) => self.apply_drop(outcome),
            Cmd::CancelOpen => self.cancel_open_repo(),
            Cmd::Browse => self.open_picker(),
            Cmd::Refresh => self.refresh_if_open(),
            Cmd::SelectBranch(branch) => self.select_branch(branch),
            Cmd::Change { path, new_tab } => {
                let target = if new_tab {
                    TabTarget::NewTab
                } else {
                    TabTarget::Current
                };
                self.open_nav_target(&path, JumpSource::Diff, target);
            }
            Cmd::File { path, new_tab } => {
                let target = if new_tab {
                    TabTarget::NewTab
                } else {
                    TabTarget::Current
                };
                self.open_nav_target(&path, JumpSource::File, target);
            }
            Cmd::Focus {
                name,
                file,
                line,
                column,
                role,
                explain,
            } => self.apply_focus(&name, &file, line, column, role, explain),
            Cmd::Goto {
                name,
                file,
                line,
                column,
                from_diff,
                new_tab,
                role,
                explain,
            } => self.apply_goto(&GotoTarget {
                name: &name,
                file: &file,
                line,
                column,
                source: if from_diff {
                    JumpSource::Diff
                } else {
                    JumpSource::File
                },
                target: if new_tab {
                    TabTarget::NewTab
                } else {
                    TabTarget::Current
                },
                role,
                explain,
            }),
            Cmd::CallPath {
                name,
                file,
                line,
                explain,
            } => self.store_call_path(&name, &file, line, explain),
            Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            } => self.apply_open_symbol(&path, line, &name, address, pane),
            Cmd::CycleEdge { from, to, pane } => self.cycle_edge(&from, &to, pane),
            Cmd::PickerUp => self.picker_up(),
            Cmd::PickerEnter(path) => self.picker = Some(FolderBrowse::at(path)),
            Cmd::PickerChoose => self.picker_choose(),
            Cmd::PickerClose => self.picker = None,
            Cmd::ToggleAbout => self.toggle_about(),
            Cmd::CloseAbout => self.about = crate::ui::AboutState::Closed,
            Cmd::Cli(action) => self.apply_cli(action),
            Cmd::SideTab(tab) => self.side_tab = tab,
            Cmd::ClickCommit { oid, click } => self.click_commit(&oid, click),
            Cmd::SwapCommitSelection => self.swap_commit_selection(),
            Cmd::ClearCommitSelection => self.clear_commit_selection(),
            Cmd::LoadMoreCommits => self.load_more_commits(),
            Cmd::GitSplitRatio(ratio) => self.git_split_ratio = ratio,
            Cmd::Back => self.go_back_tab(),
            Cmd::Forward => self.go_forward_tab(),
            Cmd::SelectEarlier(index) => self.select_earlier_visit(index),
            Cmd::SelectLater(index) => self.select_later_visit(index),
            Cmd::SelectTab(index) => self.select_tab(index),
            Cmd::CloseTab(index) => self.close_tab(index),
            Cmd::RevealHunk { line, row, nav } => self.apply_reveal_hunk(line, row, nav),
            Cmd::FileNote => self.open_file_note_draft(),
            Cmd::ToggleNotes => self.note_flags.open = !self.note_flags.open,
            Cmd::CloseNotes => self.note_flags.open = false,
            Cmd::MarkSubmitted(index) => self.mark_note_submitted(index),
            Cmd::TrustProject => self.choose_trust(crate::analysis::TrustChoice::Trusted),
            Cmd::SyntaxOnly => self.choose_trust(crate::analysis::TrustChoice::Syntax),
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

    fn apply_focus(
        &mut self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: crate::symbols::NameRole,
        explain: Option<crate::ui::explain::ExplainPane>,
    ) {
        let info = self.cursor_from(name, file, line, column, role);
        if let Some(session) = &mut self.session {
            crate::ui::explain::place_explain_focus(&mut session.explain, explain, info);
        }
    }

    fn mark_note_submitted(&mut self, index: usize) {
        if let Some(note) = self.notes.get_mut(index) {
            crate::shell::mark_submitted_on_this_machine(note);
        }
    }

    fn open_picker(&mut self) {
        self.picker = Some(FolderBrowse::at(browse_start(&self.path_input)));
    }

    fn toggle_about(&mut self) {
        self.about = match self.about {
            crate::ui::AboutState::Closed => crate::ui::AboutState::Open,
            crate::ui::AboutState::Open => crate::ui::AboutState::Closed,
        };
    }

    fn apply_cli(&mut self, action: crate::ui::CliAction) {
        match action {
            crate::ui::CliAction::Open => {
                if let Some(wait) = &self.cli_wait {
                    let dialog = self.cli_dialog.get_or_insert(crate::ui::CliDialog {
                        status: None,
                        feedback: None,
                        busy: None,
                    });
                    dialog.busy = Some(wait.busy_label);
                    return;
                }
                if self.cli_dialog.is_none() {
                    self.cli_dialog = Some(crate::ui::CliDialog {
                        status: None,
                        feedback: None,
                        busy: None,
                    });
                }
                self.start_cli_job(super::jobs::CliOp::Inspect);
            }
            crate::ui::CliAction::Install => self.start_cli_job(super::jobs::CliOp::Install),
            crate::ui::CliAction::Uninstall => self.start_cli_job(super::jobs::CliOp::Uninstall),
            crate::ui::CliAction::Refresh => self.start_cli_job(super::jobs::CliOp::Inspect),
            crate::ui::CliAction::Close => self.close_cli_install(),
        }
    }

    fn close_cli_install(&mut self) {
        // Keep `cli_wait` running so re-opening the dialog cannot spawn a second
        // concurrent install/uninstall worker racing on files or User PATH.
        self.cli_dialog = None;
    }

    fn refresh_if_open(&mut self) {
        if self.session.is_some() {
            self.open_input();
        }
    }

    fn picker_up(&mut self) {
        if let Some(parent) = self.picker.as_ref().and_then(|browse| browse.dir.parent()) {
            self.picker = Some(FolderBrowse::at(parent.to_path_buf()));
        }
    }

    fn picker_choose(&mut self) {
        if let Some(browse) = &self.picker {
            self.path_input = browse.dir.display().to_string();
            self.open_input();
        }
    }

    fn open_nav_target(&mut self, path: &str, source: JumpSource, target: TabTarget) {
        let dest = self.jumped_view(path, 0, "", source);
        self.navigate(&dest, target);
    }

    fn apply_goto(&mut self, goto: &GotoTarget<'_>) {
        self.jump_span = None;
        let info = self.cursor_from(goto.name, goto.file, goto.line, goto.column, goto.role);
        let found = info
            .best
            .as_ref()
            .map(|symbol| (symbol.path.clone(), symbol.start_line, symbol.name.clone()));
        if let Some(session) = &mut self.session {
            crate::ui::explain::place_explain_focus(&mut session.explain, goto.explain, info);
        }
        if let Some((path, line, landed)) = found {
            let dest = self.jumped_view(&path, line, &landed, goto.source);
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
        address: String,
        pane: crate::ui::explain::ExplainPane,
    ) {
        self.jump_span = None;
        let info = self.cursor_pinned(name, path, line);
        let source = if self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, Center::Diff { .. }))
        {
            JumpSource::Diff
        } else {
            JumpSource::File
        };
        let mut dest = self.jumped_view(path, line, name, source);
        if address.starts_with("reviewable://") {
            dest.address = address;
        }
        self.remember_visit(&dest);
        let mut expanded = self.explain_ui.expanded;
        if let Some(session) = &mut self.session {
            crate::ui::explain::activate_explain_link(
                &mut expanded,
                &mut session.explain,
                pane,
                info,
            );
        } else {
            expanded = false;
        }
        self.explain_ui.expanded = expanded;
    }

    fn apply_reveal_hunk(&mut self, line: u32, row: u32, nav: Option<u32>) {
        self.hunk_at = line;
        self.jump_span = None;
        if let Some(session) = &mut self.session {
            session.highlight_line = nav;
            session.scroll_row = Some(row);
            session.scroll_line = None;
            session.scroll_name.clear();
            session.land_name.clear();
        }
    }

    fn open_file_note_draft(&mut self) {
        if let Some(path) = self
            .session
            .as_ref()
            .and_then(super::session::selected_path)
            .map(str::to_owned)
        {
            let mut draft = crate::shell::NoteDraft::on_file(&path);
            if let Some(oid) = self.diff_commit_oid(0) {
                draft.address = crate::symbols::line_note_address(Some(&oid), &path, 0, 0);
            }
            self.draft = Some(draft);
            self.note_flags.draft_scroll = true;
            self.note_flags.draft_focus = true;
        }
    }
}
