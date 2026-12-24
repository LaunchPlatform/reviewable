//! Standalone actions, using the same controls as the review and project views.
use super::{Story, StoryState};
use crate::ui::kit::{self, HoverActions, Readiness};
use egui::{Color32, Ui};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Controls",
            group: "Hover actions",
            tags: &["hover", "keyboard", "clipboard"],
            name: "Copy a branch",
            make: || Box::new(Branches),
        },
        Story {
            folder: "Components/Controls",
            group: "Primary button",
            tags: &["keyboard", "form"],
            name: "Save a draft",
            make: || Box::new(Draft(String::from("Ready for review"))),
        },
        Story {
            folder: "Components/Controls",
            group: "Action label",
            tags: &["icons", "theme"],
            name: "Default, accent and fallback",
            make: || Box::new(Labels),
        },
    ]
}

struct Branches;

impl StoryState for Branches {
    fn ui(&mut self, ui: &mut Ui) {
        ui.weak("Hover a branch or press Tab to reveal its copy button.");
        ui.add_space(6.);
        for branch in ["main", "feature/search"] {
            ui.push_id(branch, |ui| {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width().min(300.));
                    let actions = HoverActions::for_card(ui);
                    ui.horizontal(|ui| {
                        ui.label(kit::action_label(ui, "git-branch", branch, kit::accent(ui)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            actions.copy(ui, branch, "Copy branch name");
                        });
                    });
                });
            });
        }
    }
}

struct Draft(String);

impl StoryState for Draft {
    fn ui(&mut self, ui: &mut Ui) {
        ui.weak("Save clears this sample draft. Type to enable the button again.");
        ui.text_edit_singleline(&mut self.0);
        let readiness = if self.0.trim().is_empty() {
            Readiness::Empty
        } else {
            Readiness::Ready
        };
        if kit::primary(ui, "check", "Save draft", readiness) {
            self.0.clear();
        }
    }
}

struct Labels;

impl StoryState for Labels {
    fn ui(&mut self, ui: &mut Ui) {
        ui.label(kit::action_label(
            ui,
            "folder",
            "Open folder",
            Color32::PLACEHOLDER,
        ));
        ui.label(kit::action_label(
            ui,
            "git-branch",
            "Switch branch",
            kit::accent(ui),
        ));
        ui.label(kit::action_label(
            ui,
            "missing-icon",
            "Unavailable icon",
            ui.visuals().weak_text_color(),
        ));
    }
}
