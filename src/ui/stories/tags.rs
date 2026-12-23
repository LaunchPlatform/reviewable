//! Storybook tag badges and the exact search terms they toggle.
use super::{Story, StoryState};
use egui::Color32;

pub(super) const STORY: Story = Story {
    folder: "",
    tags: &["search", "tags"],
    group: "Foundations",
    name: "Tag badges",
    make: || {
        Box::new(Badges {
            tags: catalog(&super::all()),
            query: String::new(),
        })
    },
};

struct Badges {
    tags: Vec<&'static str>,
    query: String,
}

impl StoryState for Badges {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Click badges to try a search here. Click again to remove a tag.");
        ui.text_edit_singleline(&mut self.query);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &tag in &self.tags {
                    if badge(ui, tag).clicked() {
                        toggle(&mut self.query, tag);
                    }
                }
            });
        });
    }
}

pub(super) fn catalog(stories: &[Story]) -> Vec<&'static str> {
    let mut tags: Vec<_> = stories
        .iter()
        .flat_map(|s| s.tags.iter().copied())
        .collect();
    tags.sort_unstable();
    tags.dedup();
    tags
}

pub(super) const COLORS: [(&str, Color32); 8] = [
    ("Blue", Color32::from_rgb(29, 78, 216)),
    ("Purple", Color32::from_rgb(109, 40, 217)),
    ("Pink", Color32::from_rgb(157, 23, 77)),
    ("Red", Color32::from_rgb(180, 35, 24)),
    ("Amber", Color32::from_rgb(146, 64, 14)),
    ("Green", Color32::from_rgb(21, 112, 65)),
    ("Teal", Color32::from_rgb(15, 107, 105)),
    ("Cyan", Color32::from_rgb(3, 105, 145)),
];

// Keep each tag independent of catalog order, theme and randomized hash seeds.
fn color(tag: &str) -> Color32 {
    let hash = tag.bytes().fold(0_usize, |h, b| {
        h.wrapping_mul(31).wrapping_add(usize::from(b))
    });
    COLORS[hash % COLORS.len()].1
}

pub(super) fn badge(ui: &mut egui::Ui, tag: &str) -> egui::Response {
    let text = egui::RichText::new(format!("#{tag}"))
        .size(11.)
        .strong()
        .color(egui::Color32::WHITE);
    ui.add(
        egui::Button::new(text)
            .fill(color(tag))
            .corner_radius(8.)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(format!("Toggle #{tag} filter"))
}

pub(super) fn toggle(query: &mut String, tag: &str) {
    let token = format!("#{tag}");
    let mut terms: Vec<_> = query.split_whitespace().collect();
    let count = terms.len();
    terms.retain(|term| !term.eq_ignore_ascii_case(&token));
    if terms.len() == count {
        terms.push(&token);
    }
    *query = terms.join(" ");
    if !query.is_empty() {
        query.push(' ');
    }
}
