//! Selectable rows in an independently scrolling list.

use super::{Story, StoryState};
use crate::ui::kit::row::RowState;

pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        folder: "Components/Navigation",
        group: "Selectable row",
        tags: &["navigation", "hover", "keyboard"],
        name: "Hover and keyboard selection",
        make: || Box::new(Rows(1)),
    }]
}

struct Rows(usize);

impl StoryState for Rows {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Choose a row with a click or with Tab and Enter.");
        ui.add_space(6.);
        ui.set_max_width(320.);
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .max_height(height * 8.)
            .show_rows(ui, height, 1000, |ui, range| {
                for index in range {
                    let name = format!("Change {} · Update the workspace settings", index + 1);
                    let response = RowState::from(self.0 == index).show(
                        ui,
                        ui.available_width(),
                        &name,
                        |_| name.as_str().into(),
                    );
                    if response.clicked() {
                        self.0 = index;
                    }
                }
            });
    }
}
