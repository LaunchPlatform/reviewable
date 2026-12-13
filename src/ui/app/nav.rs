//! Glue between the keyboard navigation state machine, the floating map, and `ReviewApp`.

use crate::diff::DiffLayout;
use crate::ui::Center;
use crate::ui::Cmd;
use crate::ui::DiffMode;
use crate::ui::commits::CommitClick;
use crate::ui::commits::CommitSelection;
use crate::ui::nav::CommitItem;
use crate::ui::nav::FileLanding;
use crate::ui::nav::FileView;
use crate::ui::nav::NavContext;
use crate::ui::nav::NavEffect;
use crate::ui::nav::NavKey;
use crate::ui::nav::NavLevel;
use crate::ui::tabs::JumpSource;
use crate::ui::tabs::TabTarget;

/// How long a local skill-action notice stays visible on the navigation map.
const NOTICE_SECS: f64 = 4.0;

struct OwnedNavSnapshot {
    project_name: String,
    branches: Vec<String>,
    active_branch: String,
    commits: Vec<(String, String, String)>,
    active_commit_oid: Option<String>,
    files: Vec<String>,
    active_file: Option<String>,
    hunk_count: usize,
    active_hunk: Option<usize>,
    line_count: u32,
    active_line: u32,
}

impl OwnedNavSnapshot {
    fn from_app(app: &crate::ui::ReviewApp) -> Option<Self> {
        let session = app.session.as_ref()?;
        let project_name = session
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Project")
            .to_owned();
        let active_file = super::session::selected_path(session).map(str::to_owned);
        let (hunk_count, active_hunk, line_count) = center_metrics(&session.center, app.hunk_at);
        let active_line = session
            .highlight_line
            .or_else(|| (app.hunk_at > 0).then_some(app.hunk_at))
            .unwrap_or(1)
            .clamp(1, line_count.max(1));
        let commits = session
            .history
            .commits
            .iter()
            .map(|c| (c.oid.clone(), c.short_oid.clone(), c.subject.clone()))
            .collect();
        let active_commit_oid = match &session.history.selection {
            CommitSelection::None => None,
            CommitSelection::One { oid } => Some(oid.clone()),
            CommitSelection::Pair { review_oid, .. } => Some(review_oid.clone()),
        };
        let files = session
            .changes
            .iter()
            .map(|file| file.path.clone())
            .collect();
        Some(Self {
            project_name,
            branches: session.branches.clone(),
            active_branch: session.review_branch.clone(),
            commits,
            active_commit_oid,
            files,
            active_file,
            hunk_count,
            active_hunk,
            line_count,
            active_line,
        })
    }

    fn with_ctx<R>(&self, f: impl FnOnce(&NavContext<'_>) -> R) -> R {
        let commit_items: Vec<CommitItem<'_>> = self
            .commits
            .iter()
            .map(|(oid, short_oid, subject)| CommitItem {
                oid: oid.as_str(),
                short_oid: short_oid.as_str(),
                subject: subject.as_str(),
            })
            .collect();
        let file_refs: Vec<&str> = self.files.iter().map(String::as_str).collect();
        let ctx = NavContext {
            project_name: &self.project_name,
            branches: &self.branches,
            active_branch: &self.active_branch,
            commits: &commit_items,
            active_commit_oid: self.active_commit_oid.as_deref(),
            files: &file_refs,
            active_file: self.active_file.as_deref(),
            hunk_count: self.hunk_count,
            active_hunk: self.active_hunk,
            line_count: self.line_count,
            active_line: self.active_line,
        };
        f(&ctx)
    }
}

fn center_metrics(center: &Center, hunk_at: u32) -> (usize, Option<usize>, u32) {
    match center {
        Center::Diff { parsed, .. } => {
            let marks = crate::diff::hunk_marks(&parsed.lines);
            let active_hunk = if marks.is_empty() {
                None
            } else {
                marks
                    .iter()
                    .position(|mark| mark.line == hunk_at)
                    .or(Some(0))
            };
            let max_line = parsed
                .lines
                .iter()
                .filter_map(|line| line.new_no.or(line.old_no))
                .max()
                .unwrap_or(1);
            (marks.len(), active_hunk, max_line)
        }
        Center::File { lines, .. } => {
            let count = u32::try_from(lines.len()).unwrap_or(u32::MAX).max(1);
            (0, None, count)
        }
        Center::None => (0, None, 1),
    }
}

impl crate::ui::ReviewApp {
    /// Captures Vim-inspired navigation shortcuts when no text input or modal owns the keyboard.
    pub(super) fn take_nav_shortcuts(&self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        if self.session.is_none()
            || self.picker.is_some()
            || self.cli_dialog.is_some()
            || self.note_flags.open
            || ctx.any_popup_open()
            || ctx.egui_wants_keyboard_input()
            || self.find_has_focus(ctx)
        {
            return;
        }
        let now = ctx.input(|input| input.time);
        let hud_active = self.nav.opacity(now) > 0.01;
        let in_selection = self.nav.level() == NavLevel::Selection;
        let has_visual = self.nav.visual_line_range().is_some();
        let find_open = self.find.is_open();

        let captured = ctx.input_mut(|input| {
            let mut found = None;
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                if found.is_some() {
                    return true;
                }
                let no_ctrl_alt =
                    !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd && !modifiers.alt;
                let plain = no_ctrl_alt && !modifiers.shift;
                let shift_only = no_ctrl_alt && modifiers.shift;
                let ctrl_only =
                    modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd;

                let mapped = match key {
                    egui::Key::H if plain => Some(Cmd::NavKey(NavKey::H)),
                    egui::Key::J if plain => Some(Cmd::NavKey(NavKey::J)),
                    egui::Key::K if plain => Some(Cmd::NavKey(NavKey::K)),
                    egui::Key::L if plain => Some(Cmd::NavKey(NavKey::L)),
                    egui::Key::V if plain => Some(Cmd::NavKey(NavKey::V)),
                    egui::Key::Tab if plain => Some(Cmd::NavKey(NavKey::Tab)),
                    egui::Key::Tab if shift_only => Some(Cmd::NavKey(NavKey::ShiftTab)),
                    egui::Key::G if shift_only => Some(Cmd::NavKey(NavKey::Bottom)),
                    egui::Key::G if plain => Some(Cmd::NavG),
                    egui::Key::D if ctrl_only => Some(Cmd::NavKey(NavKey::HalfPageDown)),
                    egui::Key::U if ctrl_only => Some(Cmd::NavKey(NavKey::HalfPageUp)),
                    egui::Key::PageDown if plain => Some(Cmd::NavKey(NavKey::HalfPageDown)),
                    egui::Key::PageUp if plain => Some(Cmd::NavKey(NavKey::HalfPageUp)),
                    egui::Key::Enter if plain && (in_selection || hud_active) => {
                        Some(Cmd::NavKey(NavKey::Enter))
                    }
                    egui::Key::Escape
                        if plain && !find_open && (in_selection || has_visual || hud_active) =>
                    {
                        Some(Cmd::NavKey(NavKey::Escape))
                    }
                    _ => None,
                };
                if let Some(cmd) = mapped {
                    found = Some(cmd);
                    false
                } else {
                    true
                }
            });
            found
        });
        if let Some(cmd) = captured {
            cmds.push(cmd);
        }
    }

    pub(super) fn apply_nav_key(&mut self, key: NavKey, now: f64) {
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let effect = snap.with_ctx(|ctx| self.nav.on_key(key, ctx, now));
        if let Some(effect) = effect {
            self.apply_nav_effect(effect, now);
        }
    }

    pub(super) fn apply_nav_g(&mut self, now: f64) {
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let effect = snap.with_ctx(|ctx| self.nav.on_g_press(ctx, now));
        if let Some(effect) = effect {
            self.apply_nav_effect(effect, now);
        }
    }

    pub(super) fn paint_nav_map(
        &mut self,
        ui: &mut egui::Ui,
        anchor: egui::Rect,
        cmds: &mut Vec<Cmd>,
    ) {
        let now = ui.ctx().input(|input| input.time);
        if let Some((_, shown_at)) = &self.nav_notice
            && now - *shown_at > NOTICE_SECS
        {
            self.nav_notice = None;
        }
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let notice = self.nav_notice.as_ref().map(|(text, _)| text.as_str());
        let hovered = snap
            .with_ctx(|ctx| super::events::nav_map(ui, &self.nav, ctx, now, anchor, notice, cmds));
        self.nav.set_hover(hovered, now);
        if self.nav.needs_repaint(now) {
            ui.ctx().request_repaint();
        }
    }

    /// Returns the `(side, start_line, end_line)` highlight band for active Vim visual line mode.
    pub(super) fn nav_visual_span(&self) -> Option<(u8, u32, u32)> {
        let (start, end) = self.nav.visual_line_range()?;
        let side = self.nav_active_side();
        Some((side, start, end))
    }

    fn nav_active_side(&self) -> u8 {
        let is_split_diff = self.diff_mode == DiffMode::Split
            && self
                .session
                .as_ref()
                .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
        u8::from(is_split_diff)
    }

    fn apply_nav_effect(&mut self, effect: NavEffect, now: f64) {
        match effect {
            NavEffect::SelectBranch(branch) => {
                self.select_branch(branch);
            }
            NavEffect::SelectCommit(oid) => {
                self.click_commit(&oid, CommitClick::Single);
            }
            NavEffect::RestoreBranchCompare => {
                self.clear_commit_selection();
            }
            NavEffect::OpenFile { path, landing } => {
                self.open_nav_target(&path, JumpSource::Diff, TabTarget::Current);
                self.apply_file_landing(landing);
            }
            NavEffect::SetFileView {
                view,
                focus_hunk,
                focus_line,
            } => {
                match view {
                    FileView::UnifiedHunks => self.diff_mode = DiffMode::Unified,
                    FileView::SplitHunks => self.diff_mode = DiffMode::Split,
                    FileView::Lines => {}
                }
                if let Some(index) = focus_hunk {
                    self.reveal_hunk_index(index);
                } else if let Some(line) = focus_line {
                    self.focus_nav_line(line);
                }
            }
            NavEffect::RevealHunk(index) => {
                self.reveal_hunk_index(index);
            }
            NavEffect::FocusLine(line) => {
                self.focus_nav_line(line);
            }
            NavEffect::OpenComment {
                start_line,
                end_line,
            } => {
                self.open_nav_comment_draft(start_line, end_line);
            }
            NavEffect::InvokeSkill {
                action,
                start_line,
                end_line,
            } => {
                let path = self
                    .session
                    .as_ref()
                    .and_then(super::session::selected_path)
                    .unwrap_or("file");
                let short = path.rsplit('/').next().unwrap_or(path);
                let range = if start_line == end_line {
                    format!("L{start_line}")
                } else {
                    format!("L{start_line}-L{end_line}")
                };
                self.nav_notice = Some((
                    format!(
                        "{} queued on {short}:{range} (prototype: LLM skills not wired yet)",
                        action.label()
                    ),
                    now,
                ));
            }
        }
    }

    fn focus_nav_line(&mut self, line: u32) {
        if let Some(session) = &mut self.session {
            session.highlight_line = Some(line);
            session.scroll_line = Some(line);
            session.scroll_row = None;
            session.scroll_name.clear();
            session.land_name.clear();
        }
    }

    fn apply_file_landing(&mut self, landing: FileLanding) {
        match landing {
            FileLanding::Keep => {
                self.nav.reset_file_cursor(1);
            }
            FileLanding::FirstHunk => {
                self.nav.reset_file_cursor(1);
                self.reveal_hunk_index(0);
            }
            FileLanding::LastHunk => {
                self.nav.reset_file_cursor(1);
                let count = self
                    .session
                    .as_ref()
                    .map_or(0, |session| match &session.center {
                        Center::Diff { parsed, .. } => crate::diff::hunk_marks(&parsed.lines).len(),
                        _ => 0,
                    });
                if count > 0 {
                    self.reveal_hunk_index(count - 1);
                }
            }
        }
    }

    fn reveal_hunk_index(&mut self, index: usize) {
        let layout = if self.diff_mode == DiffMode::Split {
            DiffLayout::Split
        } else {
            DiffLayout::Unified
        };
        let reveal = self.session.as_ref().and_then(|session| {
            let Center::Diff { parsed, .. } = &session.center else {
                return None;
            };
            let marks = crate::diff::hunk_marks(&parsed.lines);
            let mark = marks.get(index)?;
            let unified =
                (layout == DiffLayout::Unified).then(|| crate::diff::unified_model(&parsed.lines));
            Some(super::events::hunk_reveal(mark, layout, unified.as_ref()))
        });
        if let Some(Cmd::RevealHunk { line, row, nav }) = reveal {
            self.apply(Cmd::RevealHunk { line, row, nav });
        }
    }

    fn open_nav_comment_draft(&mut self, start_line: u32, end_line: u32) {
        let Some(path) = self
            .session
            .as_ref()
            .and_then(super::session::selected_path)
            .map(str::to_owned)
        else {
            return;
        };
        let side = self.nav_active_side();
        let mut draft = crate::shell::NoteDraft::from_lines(
            &path,
            start_line,
            end_line,
            side,
            crate::shell::LineOrigin::Review,
        );
        if let Some(oid) = self.diff_commit_oid(side) {
            draft.address = crate::symbols::line_note_address(
                Some(&oid),
                &path,
                draft.start_line,
                draft.end_line,
            );
        }
        self.draft = Some(draft);
        self.note_flags.draft_scroll = true;
        self.note_flags.draft_focus = true;
    }
}

#[cfg(test)]
mod tests {
    use super::FileView;
    use super::NavKey;
    use crate::ui::Center;
    use crate::ui::DiffMode;
    use crate::ui::ReviewApp;
    use crate::ui::fixtures::file_session;
    use crate::ui::fixtures::regions_diff;

    fn test_app() -> ReviewApp {
        let mut app = ReviewApp::new(None);
        let mut session = file_session(
            std::path::PathBuf::from("."),
            crate::symbols::SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\nfn b() {}\nfn c() {}\n",
        );
        session.center = Center::Diff {
            path: "src/lib.rs".to_owned(),
            parsed: regions_diff(3),
            fallback: false,
        };
        app.session = Some(session);
        app
    }

    #[test]
    fn tab_cycles_unified_split_lines_and_shift_tab_wraps_from_unified_to_lines() {
        let mut app = test_app();
        assert_eq!(app.diff_mode, DiffMode::Unified);
        assert_eq!(app.nav.file_view(), FileView::UnifiedHunks);

        // Tab: Unified hunks -> Split hunks -> Lines -> Unified hunks.
        app.apply_nav_key(NavKey::Tab, 1.0);
        assert_eq!(app.nav.file_view(), FileView::SplitHunks);
        assert_eq!(app.diff_mode, DiffMode::Split);

        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::Lines);

        app.apply_nav_key(NavKey::Tab, 1.2);
        assert_eq!(app.nav.file_view(), FileView::UnifiedHunks);
        assert_eq!(app.diff_mode, DiffMode::Unified);

        // Shift+Tab from Unified hunks wraps straight back to Lines.
        app.apply_nav_key(NavKey::ShiftTab, 1.3);
        assert_eq!(app.nav.file_view(), FileView::Lines);
    }

    #[test]
    fn visual_line_selection_opens_comment_draft_in_app() {
        let mut app = test_app();

        // Shift+Tab from default Unified hunks -> Lines, L into file, V + J + L + Enter.
        app.apply_nav_key(NavKey::ShiftTab, 1.0);
        app.apply_nav_key(NavKey::L, 1.1);
        app.apply_nav_key(NavKey::V, 1.2);
        app.apply_nav_key(NavKey::J, 1.3);
        assert!(app.nav_visual_span().is_some());

        app.apply_nav_key(NavKey::L, 1.4);
        app.apply_nav_key(NavKey::Enter, 1.5);
        assert!(app.draft.is_some());
    }
}
