//! Trust banner stories.

use super::Story;
use super::StoryState;
use crate::ui::trust;

const GROUP: &str = "Trust";

pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        group: GROUP,
        name: "First open",
        make: || {
            Box::new(Fixture {
                choice: String::new(),
            })
        },
    }]
}

struct Fixture {
    choice: String,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        match trust::show(ui, trust::SwiftPackage::Absent) {
            trust::TrustBannerEvent::Trust => "Trust project".clone_into(&mut self.choice),
            trust::TrustBannerEvent::Syntax => "Names only".clone_into(&mut self.choice),
            trust::TrustBannerEvent::None => {}
        }
        if !self.choice.is_empty() {
            ui.label(format!("Chose {}", self.choice));
        }
    }
}
