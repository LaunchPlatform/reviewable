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
struct ConsoleExample {
    console: Console,
    open: bool,
}
impl StoryState for ConsoleExample {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if ui.button("Toggle agent console").clicked() {
            self.open = !self.open;
        }
        self.console.example(ui, &mut self.open);
    }
}
pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Preferences",
            tags: &["ai", "diagnostics", "clipboard", "export"],
            group: "Settings",
            name: "Agent console",
            make: || {
                Box::new(ConsoleExample {
                    console: Console::default(),
                    open: true,
                })
            },
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "AI models",
            make: || Box::new(Example::default()),
        },
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "Coding subscriptions",
            make: || Box::new(Subscriptions::default()),
        },
    ]
}
