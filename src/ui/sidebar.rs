//! Changed files and the working-tree file list.

use super::Center;
use super::Cmd;
use super::Session;
use super::SideTab;
use super::file_icons::file_icon;
use super::file_icons::icon_label;
use crate::git::ChangedFile;
use crate::git::FileListMark;
use crate::git::FileStat;
use crate::shell::file_click_opens_new_tab;
use crate::worktree::TreeNode;

pub(super) fn show_tree(
    ui: &mut egui::Ui,
    node: &TreeNode,
    depth: usize,
    selected: Option<&str>,
    cmds: &mut Vec<Cmd>,
) {
    for child in &node.children {
        let icon = file_icon(&child.name, child.is_dir);
        let label = icon_label(ui, icon, &child.name);
        if child.is_dir {
            egui::CollapsingHeader::new(label)
                .id_salt(&child.rel)
                .default_open(depth == 0)
                .show(ui, |ui| show_tree(ui, child, depth + 1, selected, cmds));
        } else {
            let on = selected == Some(child.rel.as_str());
            if show_file_row(ui, &child.rel, label, on)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                cmds.push(Cmd::File {
                    path: child.rel.clone(),
                    new_tab: file_click_opens_new_tab(super::text_view::ctrl_or_cmd(ui)),
                });
            }
        }
    }
}

/// File row aligned with a collapsing header: the glyph starts at `indent`.
fn show_file_row(
    ui: &mut egui::Ui,
    id_salt: &str,
    text: egui::text::LayoutJob,
    selected: bool,
) -> egui::Response {
    let button_padding = ui.spacing().button_padding;
    let available = ui.available_rect_before_wrap();
    let text_pos = available.min + egui::vec2(ui.spacing().indent, 0.0);
    let wrap_width = (available.right() - text_pos.x).max(0.0);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        wrap_width,
        egui::TextStyle::Button,
    );
    let desired_size = egui::vec2(
        (text_pos.x + galley.size().x + button_padding.x - available.left())
            .max(ui.spacing().interact_size.x),
        (galley.size().y + 2.0 * button_padding.y).max(ui.spacing().interact_size.y),
    );
    let (_, rect) = ui.allocate_space(desired_size);
    let response = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pos = egui::pos2(text_pos.x, response.rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, visuals.text_color());
    }
    response
}

pub(super) fn selected_path(session: &Session) -> Option<&str> {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => Some(path.as_str()),
        Center::None => None,
    }
}

pub(super) fn change_label(file: &ChangedFile) -> String {
    let mark = file.status.chars().next().unwrap_or('?');
    match &file.old_path {
        Some(old) => format!("{mark}  {old} -> {}", file.path),
        None => format!("{mark}  {}", file.path),
    }
}

pub(super) fn change_job(ui: &egui::Ui, label: &str, stat: FileStat) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font_id = egui::FontId::new(
        egui::TextStyle::Body.resolve(ui.style()).size,
        egui::FontFamily::Monospace,
    );
    let format = |color: egui::Color32| egui::TextFormat {
        font_id: font_id.clone(),
        color,
        ..Default::default()
    };
    job.append(label, 0.0, format(egui::Color32::PLACEHOLDER));
    match stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => {
            job.append(&format!("  {added}"), 0.0, format(added_count_color(ui)));
            job.append(&format!(" {removed}"), 0.0, format(removed_count_color(ui)));
        }
        Some(FileListMark::Marker(marker)) => {
            job.append(
                &format!("  {marker}"),
                0.0,
                format(ui.visuals().weak_text_color()),
            );
        }
        None => {}
    }
    job
}

pub(super) fn added_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(126, 231, 135)
    } else {
        egui::Color32::from_rgb(15, 122, 55)
    }
}

pub(super) fn removed_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(255, 123, 114)
    } else {
        egui::Color32::from_rgb(207, 34, 46)
    }
}

impl super::ReviewApp {
    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let changes_label = self
            .session
            .as_ref()
            .map(|session| format!("Changes ({})", session.changes.len()))
            .unwrap_or_else(|| "Changes".to_owned());
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.side_tab, SideTab::Changes, changes_label);
            ui.selectable_value(&mut self.side_tab, SideTab::Files, "Files");
        });
        let tab = self.side_tab;
        egui::ScrollArea::both()
            .id_salt("sidebar")
            .auto_shrink([false, false])
            .show(ui, |ui| match tab {
                SideTab::Changes => self.show_changes(ui, cmds),
                SideTab::Files => self.show_files(ui, cmds),
            });
    }

    pub(super) fn show_changes(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let Some(session) = &self.session else {
            ui.label("Open a repository to list changed files.");
            return;
        };
        ui.label(
            egui::RichText::new(format!(
                "{} vs {}",
                session.review_branch, session.base_branch
            ))
            .small()
            .weak(),
        );
        if session.changes.is_empty() {
            ui.label("No changed files.");
            return;
        }
        let selected = selected_path(session);
        for file in &session.changes {
            let on = selected == Some(file.path.as_str());
            let label = change_label(file);
            let job = change_job(ui, &label, file.stat);
            if ui
                .selectable_label(on, job)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                cmds.push(Cmd::Change {
                    path: file.path.clone(),
                    new_tab: file_click_opens_new_tab(super::text_view::ctrl_or_cmd(ui)),
                });
            }
        }
    }

    pub(super) fn show_files(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let Some(session) = &self.session else {
            ui.label("Open a repository to browse files.");
            return;
        };
        ui.label(egui::RichText::new("Working tree").small().weak());
        let selected = selected_path(session);
        show_tree(ui, &session.tree, 0, selected, cmds);
    }
}
