//! The visible catalog, rebuilt only when the filter changes.
use super::Story;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Folder {
    children: BTreeMap<&'static str, Self>,
    entries: Vec<usize>,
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

    pub(super) fn show(&self, ui: &mut egui::Ui, view: &mut View<'_>, path: &[&str]) {
        for (&label, child) in &self.children {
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
            egui::CollapsingHeader::new(title)
                .id_salt((label, view.filtered))
                .default_open(selected || view.filtered)
                .open(((selected && view.reveal) || view.expand_matches).then_some(true))
                .show(ui, |ui| child.show(ui, view, remaining));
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
    pub expand_matches: bool,
    pub reveal: bool,
    pub picked: Option<usize>,
}
