//! Interactive examples of the production selection controls.

use super::{Story, StoryState};
use crate::settings::PullPageWidth;
use crate::ui::kit::{choice, describe};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Controls",
            tags: &["configuration", "layout"],
            group: "Choices",
            name: "Single selection",
            make: || Box::new(Mode(PullPageWidth::Auto)),
        },
        Story {
            folder: "Components/Controls",
            tags: &["search", "keyboard"],
            group: "Choices",
            name: "Independent toggles",
            make: || Box::new(Filters::default()),
        },
    ]
}

struct Mode(PullPageWidth);

impl StoryState for Mode {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.weak("Choose a width. Use Tab and Space to change it from the keyboard.");
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.label("Page width");
            if let Some(mode) = choice::group(
                ui,
                self.0,
                &[
                    (PullPageWidth::Auto, "Auto"),
                    (PullPageWidth::Custom, "Custom"),
                    (PullPageWidth::Full, "Full width"),
                ],
            ) {
                self.0 = mode;
            }
        });
    }
}

#[derive(Default)]
struct Filters {
    case: bool,
    word: bool,
}

impl StoryState for Filters {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.weak("Toggle either search option. The disabled row mirrors your choices.");
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            if choice::match_case(ui, self.case.into()).clicked() {
                self.case = !self.case;
            }
            if describe(
                choice::toggle(ui, self.word.into(), "Word"),
                "Match whole word",
            )
            .clicked()
            {
                self.word = !self.word;
            }
        });
        ui.add_enabled_ui(false, |ui| {
            ui.horizontal_wrapped(|ui| {
                choice::match_case(ui, self.case.into());
                choice::toggle(ui, self.word.into(), "Word");
            });
        });
    }
}
