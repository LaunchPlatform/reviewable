//! Applying queued UI commands.

use super::picker::FolderBrowse;
use super::picker::browse_start;
use crate::ui::Center;
use crate::ui::Cmd;

impl crate::ui::ReviewApp {
    pub(in crate::ui) fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenPath => self.open_input(),
            Cmd::Browse => {
                self.picker = Some(FolderBrowse::at(browse_start(&self.path_input)));
            }
            Cmd::Refresh => {
                if self.session.is_some() {
                    self.open_input();
                }
            }
            Cmd::Review(branch) => self.set_review(branch),
            Cmd::Base(branch) => self.set_base(branch),
            Cmd::Change { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", true);
                self.navigate(dest, new_tab);
            }
            Cmd::File { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", false);
                self.navigate(dest, new_tab);
            }
            Cmd::Focus {
                name,
                file,
                line,
                column,
                role,
                explain,
            } => {
                let info = self.cursor_from(&name, &file, line, column, role);
                if let Some(session) = &mut self.session {
                    crate::ui::explain::place_explain_focus(&mut session.explain, explain, info);
                }
            }
            Cmd::Goto {
                name,
                file,
                line,
                column,
                from_diff,
                new_tab,
                role,
                explain,
            } => {
                self.jump_span = None;
                let info = self.cursor_from(&name, &file, line, column, role);
                let found = info
                    .best
                    .as_ref()
                    .map(|symbol| (symbol.path.clone(), symbol.start_line, symbol.name.clone()));
                if let Some(session) = &mut self.session {
                    crate::ui::explain::place_explain_focus(&mut session.explain, explain, info);
                }
                if let Some((path, line, landed)) = found {
                    let dest = self.jumped_view(&path, line, &landed, from_diff);
                    if new_tab {
                        self.navigate(dest, true);
                    } else {
                        self.remember_visit(dest);
                    }
                }
            }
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
            } => {
                self.jump_span = None;
                let info = self.cursor_pinned(&name, &path, line);
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                let mut dest = self.jumped_view(&path, line, &name, from_diff);
                if address.starts_with("reviewable://") {
                    dest.address = address;
                }
                self.remember_visit(dest);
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
            Cmd::CycleEdge { from, to, pane } => self.cycle_edge(&from, &to, pane),
            Cmd::PickerUp => {
                if let Some(parent) = self.picker.as_ref().and_then(|browse| browse.dir.parent()) {
                    self.picker = Some(FolderBrowse::at(parent.to_path_buf()));
                }
            }
            Cmd::PickerEnter(path) => self.picker = Some(FolderBrowse::at(path)),
            Cmd::PickerChoose => {
                if let Some(browse) = &self.picker {
                    self.path_input = browse.dir.display().to_string();
                    self.open_input();
                }
            }
            Cmd::PickerClose => self.picker = None,
            Cmd::SideTab(tab) => self.side_tab = tab,
            Cmd::Back => self.go_back_tab(),
            Cmd::Forward => self.go_forward_tab(),
            Cmd::SelectEarlier(index) => self.select_earlier_visit(index),
            Cmd::SelectLater(index) => self.select_later_visit(index),
            Cmd::SelectTab(index) => self.select_tab(index),
            Cmd::CloseTab(index) => self.close_tab(index),
            Cmd::RevealHunk { line, row, nav } => {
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
            Cmd::FileNote => {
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
                    self.draft_scroll = true;
                    self.draft_focus = true;
                }
            }
            Cmd::ToggleNotes => self.notes_open = !self.notes_open,
            Cmd::CloseNotes => self.notes_open = false,
            Cmd::MarkSubmitted(index) => {
                if let Some(note) = self.notes.get_mut(index) {
                    crate::shell::mark_submitted_on_this_machine(note);
                }
            }
            Cmd::TrustProject => self.choose_trust(crate::analysis::TrustChoice::Trusted),
            Cmd::SyntaxOnly => self.choose_trust(crate::analysis::TrustChoice::Syntax),
        }
    }
}
