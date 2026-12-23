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
    open: bool,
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
        self.open = matches!(action, Action::Expand);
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
        let id = ui.make_persistent_id(("catalog", view.filtered));
        self.rows(ui, view, path, id, 0.);
    }

    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        view: &mut View<'_>,
        path: &[&str],
        parent: egui::Id,
        indent: f32,
    ) {
        for (&label, child) in &mut self.children {
            let selected = path.first() == Some(&label);
            if selected && view.reveal {
                child.open = true;
            }
            let id = parent.with(label);
            let rect = slot(ui, indent, 23.);
            if ui.is_rect_visible(rect) {
                child.header(ui, id, rect, label);
            }
            if child.open {
                let tail = if selected { &path[1..] } else { &[] };
                child.rows(ui, view, tail, id, indent + 13.);
            }
        }
        for &index in &self.entries {
            let active = view.selected == index;
            let rect = slot(ui, indent, 43.);
            if active && view.reveal {
                ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
                view.reveal = false;
            }
            if ui.is_rect_visible(rect) && story_row(ui, parent.with(index), rect, view, index) {
                view.picked = Some(index);
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, id: egui::Id, rect: egui::Rect, label: &str) {
        let response = ui
            .interact(rect, id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, label));
        if response.clicked() {
            // Ctrl can be released after the click in the same frame.
            let modifiers = ui.input(|input| {
                input
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| match event {
                        egui::Event::PointerButton {
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers,
                            ..
                        } => Some(*modifiers),
                        _ => None,
                    })
                    .unwrap_or(input.modifiers)
            });
            if modifiers.ctrl || modifiers.command {
                self.apply(Action::Expand);
            } else {
                self.open = !self.open;
            }
        }
        response.context_menu(|ui| self.menu(ui));
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_expanded(self.open));
        if response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, 4., ui.style().interact(&response).weak_bg_fill);
        }
        let mut arrow = response;
        arrow.rect = egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(7., 0.),
            egui::Vec2::splat(10.),
        );
        let progress = ui.ctx().animate_bool_responsive(id, self.open);
        egui::collapsing_header::paint_default_icon(ui, progress, &arrow);
        let icon = if self.entries.is_empty() {
            "folder"
        } else {
            super::group_icon(label)
        };
        let color = ui.visuals().strong_text_color();
        if let Some((glyph, font)) = kit::phosphor_icon(icon) {
            ui.painter().text(
                rect.left_center() + egui::vec2(17., 0.),
                egui::Align2::LEFT_CENTER,
                glyph,
                font,
                color,
            );
        }
        ui.painter().text(
            rect.left_center() + egui::vec2(38., 0.),
            egui::Align2::LEFT_CENTER,
            label,
            egui::TextStyle::Button.resolve(ui.style()),
            color,
        );
    }
}

// Keep the scroll extent exact without laying out text or registering widgets
// for offscreen rows. IDs follow the path, independent of scroll position.
fn slot(ui: &mut egui::Ui, indent: f32, height: f32) -> egui::Rect {
    let (_, mut rect) = ui.allocate_space(egui::vec2(ui.available_width(), height));
    rect.min.x += indent;
    rect
}

fn story_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    rect: egui::Rect,
    view: &mut View<'_>,
    index: usize,
) -> bool {
    let story = view.stories[index];
    let selected = view.selected == index;
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, story.name));
    let visuals = ui.style().interact_selectable(&response, selected);
    let painter = ui.painter_at(rect);
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 5., visuals.weak_bg_fill);
    }
    let pos = rect.min + egui::vec2(7., 3.);
    let title = painter.layout_no_wrap(
        story.name.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        visuals.text_color(),
    );
    let mut clipped = title.size().x > rect.width() - 12.;
    painter.galley(pos, title, visuals.text_color());
    let bounds = egui::Rect::from_min_max(pos + egui::vec2(0., 19.), rect.max);
    let mut badges = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("tags"))
            .max_rect(bounds)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    badges.shrink_clip_rect(rect);
    badges.spacing_mut().interact_size = egui::vec2(0., 17.);
    badges.spacing_mut().item_spacing.x = 4.;
    badges.spacing_mut().button_padding = egui::vec2(5., 1.);
    for &tag in story.tags {
        let badge = super::tags::badge(&mut badges, tag);
        if badge.clicked() {
            view.tag = Some(tag);
        }
        clipped |= badge.rect.right() > rect.right();
    }
    if clipped {
        response
            .clone()
            .on_hover_text(format!("{}\n#{}", story.name, story.tags.join(" #")));
    }
    response.clicked() && view.tag.is_none()
}

pub(super) struct View<'a> {
    pub stories: &'a [Story],
    pub selected: usize,
    pub filtered: bool,
    pub reveal: bool,
    pub picked: Option<usize>,
    pub tag: Option<&'static str>,
}
