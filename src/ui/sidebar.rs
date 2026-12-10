//! The left column: changed files, the working-tree file list, and the branch pickers.

use super::file_icons::EntryKind;
use super::file_icons::file_icon;
use super::file_icons::icon_label;
use crate::git::ChangedFile;
use crate::git::FileListMark;
use crate::git::FileStat;
use crate::worktree::TreeNode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SideTab {
    Changes,
    Files,
}

pub(in crate::ui) struct SidebarProps<'a> {
    pub tab: SideTab,
    /// Absent until a repository is open.
    pub repo: Option<SidebarRepo<'a>>,
}

pub(in crate::ui) struct SidebarRepo<'a> {
    pub review: &'a str,
    pub base: &'a str,
    pub changes: &'a [ChangedFile],
    pub tree: &'a TreeNode,
    /// Path open in the center pane, highlighted in both lists.
    pub selected: Option<&'a str>,
}

/// `command` is Ctrl or Cmd held on the click. The host decides what it means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SidebarEvent {
    Tab(SideTab),
    Change { path: String, command: bool },
    File { path: String, command: bool },
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &SidebarProps<'_>) -> Option<SidebarEvent> {
    let mut tab = props.tab;
    let changes_label = props.repo.as_ref().map_or_else(
        || "Changes".to_owned(),
        |repo| format!("Changes ({})", repo.changes.len()),
    );
    ui.horizontal(|ui| {
        ui.selectable_value(&mut tab, SideTab::Changes, changes_label);
        ui.selectable_value(&mut tab, SideTab::Files, "Files");
    });
    let mut event = (tab != props.tab).then_some(SidebarEvent::Tab(tab));
    egui::ScrollArea::both()
        .id_salt("sidebar")
        .auto_shrink([false, false])
        .show(ui, |ui| match tab {
            SideTab::Changes => show_changes(ui, props.repo.as_ref(), &mut event),
            SideTab::Files => show_files(ui, props.repo.as_ref(), &mut event),
        });
    event
}

fn show_changes(
    ui: &mut egui::Ui,
    repo: Option<&SidebarRepo<'_>>,
    event: &mut Option<SidebarEvent>,
) {
    let Some(repo) = repo else {
        ui.label("Open a repository to list changed files.");
        return;
    };
    ui.label(
        egui::RichText::new(format!("{} vs {}", repo.review, repo.base))
            .small()
            .weak(),
    );
    if repo.changes.is_empty() {
        ui.label("No changed files.");
        return;
    }
    for file in repo.changes {
        let on = repo.selected == Some(file.path.as_str());
        let label = change_label(file);
        let job = change_job(ui, &label, file.stat);
        if ui
            .selectable_label(on, job)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            *event = Some(SidebarEvent::Change {
                path: file.path.clone(),
                command: super::text_view::ctrl_or_cmd(ui),
            });
        }
    }
}

fn show_files(ui: &mut egui::Ui, repo: Option<&SidebarRepo<'_>>, event: &mut Option<SidebarEvent>) {
    let Some(repo) = repo else {
        ui.label("Open a repository to browse files.");
        return;
    };
    ui.label(egui::RichText::new("Working tree").small().weak());
    show_tree(ui, repo.tree, 0, repo.selected, event);
}

pub(in crate::ui) struct BranchProps<'a> {
    pub branches: &'a [String],
    pub review: &'a str,
    pub base: &'a str,
    /// The repository's default branch, named in the Base tooltip.
    pub default: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum BranchEvent {
    Review(String),
    Base(String),
}

/// The Review and Base pickers. Both can change on one frame.
pub(in crate::ui) fn show_branches(ui: &mut egui::Ui, props: &BranchProps<'_>) -> Vec<BranchEvent> {
    let mut review = props.review.to_owned();
    let mut base = props.base.to_owned();
    ui.label("Review");
    egui::ComboBox::from_id_salt("review-branch")
        .selected_text(review.as_str())
        .width(150.0)
        .show_ui(ui, |ui| {
            for branch in props.branches {
                ui.selectable_value(&mut review, branch.clone(), branch);
            }
        });
    ui.label("Base")
        .on_hover_text(format!("Repository default is {}", props.default));
    egui::ComboBox::from_id_salt("base-branch")
        .selected_text(base.as_str())
        .width(150.0)
        .show_ui(ui, |ui| {
            for branch in props.branches {
                ui.selectable_value(&mut base, branch.clone(), branch);
            }
        });
    let mut events = Vec::new();
    if review != props.review {
        events.push(BranchEvent::Review(review));
    }
    if base != props.base {
        events.push(BranchEvent::Base(base));
    }
    events
}

fn show_tree(
    ui: &mut egui::Ui,
    node: &TreeNode,
    depth: usize,
    selected: Option<&str>,
    event: &mut Option<SidebarEvent>,
) {
    for child in &node.children {
        let kind = if child.is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        let icon = file_icon(&child.name, kind);
        let label = icon_label(ui, icon, &child.name);
        if child.is_dir {
            egui::CollapsingHeader::new(label)
                .id_salt(&child.rel)
                .default_open(depth == 0)
                .show(ui, |ui| show_tree(ui, child, depth + 1, selected, event));
        } else {
            let state = if selected == Some(child.rel.as_str()) {
                RowState::Selected
            } else {
                RowState::Idle
            };
            if show_file_row(ui, &child.rel, label, state)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *event = Some(SidebarEvent::File {
                    path: child.rel.clone(),
                    command: super::text_view::ctrl_or_cmd(ui),
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RowState {
    Idle,
    Selected,
}

/// File row aligned with a collapsing header: the glyph starts at `indent`.
fn show_file_row(
    ui: &mut egui::Ui,
    id_salt: &str,
    text: egui::text::LayoutJob,
    state: RowState,
) -> egui::Response {
    let selected = matches!(state, RowState::Selected);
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

pub(in crate::ui) fn change_label(file: &ChangedFile) -> String {
    let mark = file.status.chars().next().unwrap_or('?');
    match &file.old_path {
        Some(old) => format!("{mark}  {old} -> {}", file.path),
        None => format!("{mark}  {}", file.path),
    }
}

pub(in crate::ui) fn change_job(
    ui: &egui::Ui,
    label: &str,
    stat: FileStat,
) -> egui::text::LayoutJob {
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

pub(in crate::ui) fn added_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(126, 231, 135)
    } else {
        egui::Color32::from_rgb(15, 122, 55)
    }
}

pub(in crate::ui) fn removed_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(255, 123, 114)
    } else {
        egui::Color32::from_rgb(207, 34, 46)
    }
}
