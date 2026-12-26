//! Trust banner stories.

use super::Story;
use super::StoryState;
use crate::ui::trust;

const GROUP: &str = "Trust";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Application",
            tags: &["permissions"],
            group: GROUP,
            name: "First open",
            make: || {
                Box::new(Fixture {
                    choice: String::new(),
                    package: trust::SwiftPackage::Absent,
                })
            },
        },
        Story {
            folder: "Components/Application",
            tags: &["permissions"],
            group: GROUP,
            name: "Swift package",
            make: || {
                Box::new(Fixture {
                    choice: String::new(),
                    package: trust::SwiftPackage::Present,
                })
            },
        },
        Story {
            folder: "Components/Application",
            tags: &["permissions", "status"],
            group: GROUP,
            name: "Trust status",
            make: || Box::new(Status),
        },
    ]
}

struct Fixture {
    package: trust::SwiftPackage,
    choice: String,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        match trust::show(ui, self.package) {
            trust::TrustBannerEvent::Trust => trust::TRUST_PROJECT.clone_into(&mut self.choice),
            trust::TrustBannerEvent::Syntax => trust::SYNTAX_ONLY.clone_into(&mut self.choice),
            trust::TrustBannerEvent::None => {}
        }
        if !self.choice.is_empty() {
            ui.label(format!("Chose {}", self.choice));
        }
    }
}

struct Status;

impl StoryState for Status {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::analysis::TrustChoice::{Syntax, Trusted};
        for choice in [Syntax, Trusted] {
            ui.horizontal(|ui| trust::show_status(ui, choice));
        }
    }
}
