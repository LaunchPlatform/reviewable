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
#[derive(Default)]
struct Continuation {
    continued: bool,
}
impl StoryState for Continuation {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.strong("Partial review · parts 1–8");
        if crate::ui::context::continue_review(ui) {
            self.continued = true;
        }
        if self.continued {
            ui.label("Simulated review resumed at part 9.");
        }
    }
}
pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Review",
            tags: &["ai", "diff"],
            group: "Code annotations",
            name: "Continue review",
            make: || Box::new(Continuation::default()),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "chat"],
            group: "Quote pills",
            name: "Multiple sources",
            make: || {
                Box::new(QuoteExample {
                    quotes: crate::ui::context::quotes::samples(),
                    draft: String::new(),
                })
            },
        },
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
            tags: &[
                "configuration",
                "ai",
                "tools",
                "subscriptions",
                "sign-in",
                "path",
                "cli approval",
                "custom path",
            ],
            group: "Settings",
            name: "AI models",
            make: || Box::new(Example::default()),
        },
        #[cfg(feature = "bedrock")]
        Story {
            folder: "Components/Preferences",
            tags: &["configuration", "ai"],
            group: "Settings",
            name: "Bedrock review tools",
            make: || Box::new(Example(Settings::bedrock_example(), Registry::default())),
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

struct QuoteExample {
    quotes: Vec<crate::ui::context::quotes::Quote>,
    draft: String,
}

impl StoryState for QuoteExample {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::{context::quotes, review::thread};
        ui.set_max_width(440.);
        if ui.button("Restore quotes").clicked() {
            self.quotes = quotes::samples();
        }
        ui.add_space(12.);
        thread::composer_with_header(
            ui,
            &mut self.draft,
            thread::InputMode::Agent("Ask about these quotes…"),
            |ui| {
                quotes::pills(ui, &mut self.quotes);
            },
            |ui, _| {
                ui.weak("Offline preview");
            },
        );
    }
}
