use super::{Story, StoryState};
use crate::ui::context::models::{Registry, Settings};

#[derive(Default)]
pub(super) struct Example(Settings, Registry);
impl StoryState for Example {
    fn ui(&mut self, ui: &mut egui::Ui) {
        Settings::example(ui, &mut self.1, &mut self.0);
    }
}
use crate::ui::context::subscriptions::Subscriptions;
impl StoryState for Subscriptions {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.example(ui);
    }
}
pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "Settings",
            name: "AI models",
            make: || Box::new(Example::default()),
        },
        Story {
            group: "Settings",
            name: "Coding subscriptions",
            make: || Box::new(Subscriptions::default()),
        },
        Story {
            group: "Settings",
            name: "AI models, first use",
            make: || Box::new(Example(Settings::empty_preview(), Registry::default())),
        },
    ]
}
