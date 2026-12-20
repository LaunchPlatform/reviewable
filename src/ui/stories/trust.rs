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
        match trust::show(
            ui,
            trust::SwiftPackage::Present,
            &[
                crate::analysis::TrustChoice::IsolatedRust,
                crate::analysis::TrustChoice::HostRust,
                crate::analysis::TrustChoice::HostSwift,
            ],
        ) {
            trust::TrustBannerEvent::Select(choice) => self.choice = format!("{choice:?}"),
            trust::TrustBannerEvent::Syntax => trust::SYNTAX_ONLY.clone_into(&mut self.choice),
            trust::TrustBannerEvent::None => {}
        }
        if !self.choice.is_empty() {
            ui.label(format!("Chose {}", self.choice));
        }
    }
}
