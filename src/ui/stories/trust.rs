//! Trust banner stories.

use super::Story;
use super::StoryState;
use crate::ui::trust;

const GROUP: &str = "Trust";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Analysis logs",
            make: || {
                let mut logs = crate::ui::logs::Logs::default();
                logs.visible = true;
                logs.push("Finding Podman or Docker…");
                logs.push("Install Podman or Docker Desktop to enable Rust analysis.");
                Box::new(logs)
            },
        },
        Story {
            group: GROUP,
            name: "First open",
            make: || {
                Box::new(Fixture {
                    mode: crate::settings::LspMode::Container,
                    choice: String::new(),
                })
            },
        },
        Story {
            group: GROUP,
            name: "Host warning",
            make: || {
                Box::new(Fixture {
                    mode: crate::settings::LspMode::Host,
                    choice: String::new(),
                })
            },
        },
    ]
}

impl StoryState for crate::ui::logs::Logs {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if !self.visible && ui.button("Show logs").clicked() {
            self.visible = true;
        }
        self.show(ui);
    }
}

struct Fixture {
    mode: crate::settings::LspMode,
    choice: String,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        match trust::show(
            ui,
            trust::SwiftPackage::Present,
            self.mode,
            &[
                crate::analysis::TrustChoice::IsolatedRust,
                crate::analysis::TrustChoice::HostRust,
                crate::analysis::TrustChoice::HostSwift,
            ],
        ) {
            trust::TrustBannerEvent::Select(choice) => self.choice = format!("{choice:?}"),
            trust::TrustBannerEvent::Syntax => trust::SYNTAX_ONLY.clone_into(&mut self.choice),
            trust::TrustBannerEvent::Logs => self.choice = "Logs".into(),
            trust::TrustBannerEvent::Settings => self.choice = "Settings".into(),
            trust::TrustBannerEvent::None => {}
        }
        if !self.choice.is_empty() {
            ui.label(format!("Chose {}", self.choice));
        }
    }
}
