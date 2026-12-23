use super::{Story, StoryState};
use crate::ui::context::models::{Registry, Settings};

#[derive(Default)]
pub(super) struct Example(Settings, Registry);
impl StoryState for Example {
    fn ui(&mut self, ui: &mut egui::Ui) {
        Settings::example(ui, &mut self.1, &mut self.0);
    }
}
pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        group: "Settings",
        name: "AI models",
        make: || Box::new(Example::default()),
    }]
}
