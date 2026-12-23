//! Catalog tree and recursive folder actions.
use super::Story;
use crate::ui::kit;
use std::collections::BTreeMap;

const EXPAND: &str = "arrows-out-line-vertical";
const COLLAPSE: &str = "arrows-in-line-vertical";

#[derive(Clone, Copy)]
pub(super) enum Action {
    Expand,
    Collapse,
}

#[derive(Default)]
pub(super) struct Folder {
    children: BTreeMap<&'static str, Self>,
    entries: Vec<usize>,
    // A closed parent can hide a child for many frames. Apply its command
    // once the header actually renders, then resume normal egui toggling.
    pending: Option<bool>,
}

impl Folder {
    pub(super) fn build(stories: &[Story], visible: &[usize]) -> Self {
        let mut root = Self::default();
        for &index in visible {
            let mut node = &mut root;
            for part in stories[index].path() {
                node = node.children.entry(part).or_default();
            }
            node.entries.push(index);
        }
        root
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.heading("Catalog");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!self.children.is_empty(), |ui| {
                    if kit::icon_button(ui, COLLAPSE, "Collapse all folders").clicked() {
                        self.set_descendants(Action::Collapse);
                        changed = true;
                    }
                    if kit::icon_button(ui, EXPAND, "Expand all folders").clicked() {
                        self.set_descendants(Action::Expand);
                        changed = true;
                    }
                });
            });
        });
        changed
    }

    pub(super) fn set_descendants(&mut self, action: Action) {
        for child in self.children.values_mut() {
            child.apply(action);
        }
    }

    fn apply(&mut self, action: Action) {
        self.pending = Some(matches!(action, Action::Expand));
        self.set_descendants(action);
    }

    fn menu(&mut self, ui: &mut egui::Ui) {
        let action = if kit::menu_item(ui, EXPAND, "Expand folder and subfolders") {
            Action::Expand
        } else if kit::menu_item(ui, COLLAPSE, "Collapse folder and subfolders") {
            Action::Collapse
        } else {
            return;
        };
        self.apply(action);
        ui.ctx().request_repaint();
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, view: &mut View<'_>, path: &[&str]) {
        for (&label, child) in &mut self.children {
            let icon = if child.entries.is_empty() {
                "folder"
            } else {
                super::group_icon(label)
            };
            let title = crate::ui::review::thread::icon_label(
                ui,
                icon,
                label,
                ui.visuals().strong_text_color(),
            );
            let selected = path.first() == Some(&label);
            let remaining = if selected { &path[1..] } else { &[] };
            let open = child.pending.take();
            egui::CollapsingHeader::new(title)
                .id_salt((label, view.filtered))
                .default_open(selected || view.filtered)
                .open(if selected && view.reveal {
                    Some(true)
                } else {
                    open
                })
                .show(ui, |ui| child.show(ui, view, remaining))
                .header_response
                .context_menu(|ui| child.menu(ui));
        }
        for &index in &self.entries {
            let active = view.selected == index;
            let response = ui.selectable_label(active, view.stories[index].name);
            if active && view.reveal {
                response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                view.reveal = false;
            }
            if response.clicked() {
                view.picked = Some(index);
            }
        }
    }
}

pub(super) struct View<'a> {
    pub stories: &'a [Story],
    pub selected: usize,
    pub filtered: bool,
    pub reveal: bool,
    pub picked: Option<usize>,
}
