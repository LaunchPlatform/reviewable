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
use crate::ui::context::console::Console;
impl StoryState for Console {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.example(ui);
    }
}
struct Suggestion;
impl StoryState for Suggestion {
    fn ui(&mut self, ui: &mut egui::Ui) {
        crate::ui::context::annotations::example(ui);
    }
}
pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "Annotations",
            name: "Proposed agent note",
            make: || Box::new(Suggestion),
        },
        Story {
            group: "Settings",
            name: "Agent console",
            make: || Box::new(Console::default()),
        },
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
    ]
}
