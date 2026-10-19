//! Tabs and the jump history stored on each tab.

use super::Center;
use super::Cmd;
use super::CodeSelection;
use super::DiffMode;
use super::JumpLoad;

/// A jump keeps the whole file, same as selecting the file from the change list.
pub(super) const JUMP_DIFF_CONTEXT: u32 = crate::git::FULL_FILE_CONTEXT;

/// A jump that starts in the diff asks for a diff of the target file.
pub(super) fn jump_load(from_diff: bool, path: &str, line: u32, name: &str) -> JumpLoad {
    if from_diff {
        JumpLoad::Diff {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
            context: JUMP_DIFF_CONTEXT,
        }
    } else {
        JumpLoad::File {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
        }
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
            review: session.review_branch.clone(),
            base: session.base_branch.clone(),
            split: self.diff_mode == DiffMode::Split,
            split_ratio: self.split_ratio,
            hunk_at: self.hunk_at,
            address: self.view_address(
                &path,
                session.highlight_line.unwrap_or(0),
                &session.land_name,
            ),
        }
    }

    pub(super) fn sync_tab(&mut self) {
        if self.restoring {
            return;
        }
        let view = self.capture();
        let index = self.tabs.active_index();
        self.tabs.active_mut().view = view;
        if let Some(slot) = self.selections.get_mut(index) {
            *slot = self.code.selection;
        }
    }

    pub(super) fn jumped_view(
        &self,
        path: &str,
        line: u32,
        name: &str,
        from_diff: bool,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.capture();
        if view.path != path {
            view.split_ratio = 0.5;
        }
        view.path = path.to_owned();
        view.kind = if from_diff {
            crate::shell::ViewKind::Diff
        } else {
            crate::shell::ViewKind::File
        };
        view.line = line;
        view.name = name.to_owned();
        view.hunk_at = 0;
        view.address = self.view_address(path, line, name);
        view
    }

    fn view_address(&self, path: &str, line: u32, name: &str) -> String {
        if path.is_empty() {
            return String::new();
        }
        if !name.is_empty()
            && let Some(session) = &self.session
            && let Some(symbol) = session.index.symbols.iter().find(|symbol| {
                symbol.path == path && symbol.name == name && symbol.start_line == line
            })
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

    pub(super) fn navigate(&mut self, dest: crate::shell::ViewSnapshot, new_tab: bool) {
        self.sync_tab();
        if new_tab {
            self.tabs.open_new(dest.clone());
            self.selections.push(None);
            self.restore(&dest, None, true);
        } else {
            self.tabs.record_jump(dest.clone());
            self.restore(&dest, None, true);
        }
    }

    /// Record `dest` as the current visit. An exact match of the current entry is left as it is.
    pub(super) fn remember_visit(&mut self, dest: crate::shell::ViewSnapshot) {
        self.sync_tab();
        if self.tabs.active().view.same_place(&dest) {
            return;
        }
        self.navigate(dest, false);
    }

    pub(super) fn restore(
        &mut self,
        view: &crate::shell::ViewSnapshot,
        selection: Option<CodeSelection>,
        force_scroll: bool,
    ) {
        self.restoring = true;
        self.diff_mode = if view.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        self.split_ratio = view.split_ratio;
        self.split_path = view.path.clone();
        self.hunk_at = view.hunk_at;
        self.jump_span = None;
        if self.session.is_some() {
            self.assign_branches(&view.base, &view.review);
            let scroll = (force_scroll && view.line > 0).then_some(view.line);
            match view.kind {
                crate::shell::ViewKind::None => {
                    if let Some(session) = &mut self.session {
                        session.center = Center::None;
                        session.highlight_line = None;
                        session.scroll_line = None;
                        session.land_name.clear();
                    }
                }
                crate::shell::ViewKind::Diff => {
                    if let Some(line) = scroll {
                        match jump_load(true, &view.path, line, &view.name) {
                            JumpLoad::Diff {
                                path,
                                line,
                                name,
                                context,
                            } => self.show_diff_at(&path, line, &name, context),
                            JumpLoad::File { path, line, name } => {
                                self.show_file(&path, Some(line), &name);
                            }
                        }
                    } else {
                        self.show_diff(&view.path);
                        if view.line > 0
                            && let Some(session) = &mut self.session
                        {
                            session.highlight_line = Some(view.line);
                            session.land_name.clone_from(&view.name);
                        }
                    }
                }
                crate::shell::ViewKind::File => {
                    self.show_file(&view.path, scroll, &view.name);
                    if scroll.is_none()
                        && view.line > 0
                        && let Some(session) = &mut self.session
                    {
                        session.highlight_line = Some(view.line);
                        session.land_name.clone_from(&view.name);
                    }
                }
            }
        }
        self.code.selection = selection;
        self.code.focused = selection.is_some();
        if let Some(session) = &self.session {
            self.code.view_key = super::text_view::view_key(session, self.diff_mode);
        }
        self.restoring = false;
    }

    pub(super) fn assign_branches(&mut self, base: &str, review: &str) {
        let same = self
            .session
            .as_ref()
            .is_some_and(|session| session.base_branch == base && session.review_branch == review);
        if same {
            return;
        }
        if let Some(session) = &mut self.session {
            session.base_branch = base.to_owned();
            session.review_branch = review.to_owned();
        }
        let (root, base, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (
                session.root.clone(),
                session.base_branch.clone(),
                session.review_branch.clone(),
            )
        };
        match crate::git::compare(&root, &base, &review) {
            Ok(compared) => {
                if let Some(session) = &mut self.session {
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
                }
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    session.changes.clear();
                }
            }
        }
    }

    pub(super) fn go_back_tab(&mut self) {
        self.sync_tab();
        let Some(previous) = self.tabs.go_back() else {
            return;
        };
        self.restore(&previous, None, true);
    }

    pub(super) fn select_earlier_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_earlier(index) else {
            return;
        };
        self.restore(&view, None, true);
    }

    pub(super) fn select_later_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_later(index) else {
            return;
        };
        self.restore(&view, None, true);
    }

    pub(super) fn go_forward_tab(&mut self) {
        self.sync_tab();
        let Some(next) = self.tabs.go_forward() else {
            return;
        };
        self.restore(&next, None, true);
    }

    pub(super) fn select_tab(&mut self, index: usize) {
        if index == self.tabs.active_index() {
            return;
        }
        self.sync_tab();
        let Some(view) = self.tabs.select(index) else {
            return;
        };
        let selection = self.selections.get(index).cloned().flatten();
        self.restore(&view, selection, false);
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        self.sync_tab();
        let current_id = self.tabs.active().id;
        let Some(view) = self.tabs.close(index) else {
            return;
        };
        self.selections.remove(index);
        if self.tabs.active().id == current_id {
            return;
        }
        let selection = self
            .selections
            .get(self.tabs.active_index())
            .cloned()
            .flatten();
        self.restore(&view, selection, false);
    }

    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            self.history_group(ui, cmds, HistorySide::Back);
            self.history_group(ui, cmds, HistorySide::Forward);
            let active = self.tabs.active_index();
            let count = self.tabs.len();
            let labels: Vec<String> = self
                .tabs
                .tabs()
                .iter()
                .map(|tab| crate::shell::tab_label(&tab.view))
                .collect();
            for (index, label) in labels.into_iter().enumerate() {
                ui.push_id(index, |ui| {
                    if ui
                        .selectable_label(index == active, label)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        cmds.push(Cmd::SelectTab(index));
                    }
                    if count > 1 && ui.small_button("×").on_hover_text("Close tab").clicked() {
                        cmds.push(Cmd::CloseTab(index));
                    }
                });
            }
        });
    }

    fn history_group(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>, side: HistorySide) {
        let (id, icon, fallback, step_tip, menu_tip, can_step, labels) = match side {
            HistorySide::Back => (
                "history-back",
                "arrow-left",
                "Back",
                "Back in this tab",
                "Earlier views",
                self.tabs.can_back(),
                self.tabs
                    .earlier()
                    .iter()
                    .map(crate::shell::history_label)
                    .collect::<Vec<_>>(),
            ),
            HistorySide::Forward => (
                "history-forward",
                "arrow-right",
                "Forward",
                "Forward in this tab",
                "Later views",
                self.tabs.can_forward(),
                self.tabs
                    .later()
                    .iter()
                    .map(crate::shell::history_label)
                    .collect::<Vec<_>>(),
            ),
        };
        let menu_enabled = !labels.is_empty();
        ui.push_id(id, |ui| {
            let radius = ui.visuals().widgets.inactive.corner_radius;
            let seam = ui.visuals().widgets.inactive.bg_stroke.width;
            let height = ui.spacing().interact_size.y;
            let step_pad = ui.spacing().button_padding;
            ui.spacing_mut().item_spacing.x = -seam;
            let step = history_mark_button(
                ui,
                icon,
                fallback,
                can_step,
                egui::CornerRadius {
                    nw: radius.nw,
                    ne: 0,
                    sw: radius.sw,
                    se: 0,
                },
                egui::vec2(height, height),
            )
            .on_hover_text(step_tip);
            let step = point_when(step, can_step);
            ui.spacing_mut().button_padding.x = (step_pad.x * 0.5).max(2.0);
            let toggle = history_mark_button(
                ui,
                "caret-down",
                "",
                menu_enabled,
                egui::CornerRadius {
                    nw: 0,
                    ne: radius.ne,
                    sw: 0,
                    se: radius.se,
                },
                egui::vec2(0.0, height),
            )
            .on_hover_text(menu_tip);
            let toggle = point_when(toggle, menu_enabled);
            ui.spacing_mut().button_padding = step_pad;
            if step.clicked() {
                cmds.push(match side {
                    HistorySide::Back => Cmd::Back,
                    HistorySide::Forward => Cmd::Forward,
                });
            }
            egui::Popup::menu(&toggle).show(|ui| {
                ui.set_min_width(220.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (index, label) in labels.iter().enumerate() {
                            if ui
                                .button(label)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                cmds.push(match side {
                                    HistorySide::Back => Cmd::SelectEarlier(index),
                                    HistorySide::Forward => Cmd::SelectLater(index),
                                });
                            }
                        }
                    });
            });
        });
    }
}

#[derive(Clone, Copy)]
enum HistorySide {
    Back,
    Forward,
}

fn point_when(response: egui::Response, enabled: bool) -> egui::Response {
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn history_mark_button(
    ui: &mut egui::Ui,
    icon: &str,
    fallback: &str,
    enabled: bool,
    radius: egui::CornerRadius,
    min_size: egui::Vec2,
) -> egui::Response {
    let button = match super::app::phosphor_icon(icon) {
        Some((glyph, font)) => egui::Button::new(egui::RichText::new(glyph.to_string()).font(font))
            .corner_radius(radius)
            .min_size(min_size),
        None if icon == "caret-down" => egui::Button::new(down_triangle())
            .corner_radius(radius)
            .min_size(min_size),
        None => egui::Button::new(fallback.to_owned())
            .corner_radius(radius)
            .min_size(min_size),
    };
    ui.add_enabled(enabled, button)
}

/// Downward triangle. Rotation `0.0` points down, same as an egui combo box.
fn down_triangle() -> egui::Atom<'static> {
    egui::Atom::paint(egui::vec2(10.0, 8.0), |ui, args| {
        let rect = egui::Rect::from_center_size(
            args.rect.center(),
            egui::vec2(args.rect.width(), args.rect.height() * 0.7),
        );
        ui.painter().add(egui::Shape::rotated_triangle(
            rect,
            0.0,
            args.fallback_text_color,
        ));
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn diff_origin_jump_asks_for_a_diff() {
        match super::jump_load(true, "src/lib.rs", 12, "added") {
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
        match super::jump_load(false, "src/lib.rs", 4, "kept") {
            super::super::JumpLoad::File { path, line, name } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 4);
                assert_eq!(name, "kept");
            }
            super::super::JumpLoad::Diff { .. } => panic!("a file jump stays in the file"),
        }
        let parsed = crate::diff::parse_unified("@@ -1,1 +1,2 @@\n kept\n+fn added() {}\n");
        assert_eq!(
            super::super::text_view::diff_row_for_line(&parsed, 2, super::super::DiffMode::Unified),
            Some(2)
        );
    }
}
