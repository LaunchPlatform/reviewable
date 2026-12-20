//! Component stories: each public widget drawn alone, with no repository and no review shell.
//!
//! A [`Story`] names one fixture and builds its state. [`all`] is the registry the
//! `storybook` binary lists and the test below paints. Add a story by writing a
//! [`StoryState`] next to the component's other stories and listing it in [`all`].

mod about;
mod call_path;
mod cli_install;
mod command_panel;
mod commits;
mod drop_overlay;
mod explain;
mod find;
mod folder_picker;
mod github;
mod global_search;
mod hover_toolbar;
mod hunk_bar;
mod minimap;
mod nav;
mod notes;
mod progress;
mod pulls;
mod references;
mod settings;
mod sidebar;
mod sticky_scope;
mod tab_bar;
mod trust;

/// What a story keeps between frames. `ui` draws the component and any story controls.
pub trait StoryState {
    /// Paints one frame of the story inside `ui`.
    fn ui(&mut self, ui: &mut egui::Ui);
}

/// One entry in the storybook. `make` builds fresh state, so a story can be reset.
#[derive(Clone, Copy)]
pub struct Story {
    /// Section heading that groups related stories in the sidebar.
    pub group: &'static str,
    /// Display name of this story within its group.
    pub name: &'static str,
    /// Factory that constructs a fresh [`StoryState`] instance.
    pub make: fn() -> Box<dyn StoryState>,
}

impl std::fmt::Debug for Story {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Story")
            .field("group", &self.group)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Every story, in the order the browser lists them. Groups stay contiguous.
pub fn all() -> Vec<Story> {
    [
        sidebar::stories(),
        pulls::stories(),
        commits::stories(),
        global_search::stories(),
        tab_bar::stories(),
        hunk_bar::stories(),
        minimap::stories(),
        command_panel::stories(),
        find::stories(),
        nav::stories(),
        hover_toolbar::stories(),
        sticky_scope::stories(),
        explain::stories(),
        call_path::stories(),
        references::stories(),
        notes::stories(),
        folder_picker::stories(),
        drop_overlay::stories(),
        progress::stories(),
        cli_install::stories(),
        about::stories(),
        github::stories(),
        settings::stories(),
        trust::stories(),
    ]
    .concat()
}

/// Draws one story the way the browser does: the title, then the component.
pub fn stage(ui: &mut egui::Ui, story: &Story, state: &mut dyn StoryState) {
    ui.heading(story.name);
    ui.add_space(12.0);
    ui.push_id((story.group, story.name), |ui| state.ui(ui));
}

/// Paints `story` headless for `frames` frames on a fresh context with the app fonts.
/// A panic in the component fails the caller.
pub fn run_story(story: &Story, frames: usize) {
    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    super::kit::install_fonts(&ctx);
    let mut state = (story.make)();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 780.0));
    for frame in 0..frames {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(f64::from(u32::try_from(frame).unwrap_or(u32::MAX)) / 60.0),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| stage(ui, story, state.as_mut()));
        output.drop_without_applying_deltas();
    }
}

/// The storybook window: a story list on the left, the selected story on the right.
pub struct Browser {
    stories: Vec<Story>,
    selected: usize,
    state: Box<dyn StoryState>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("story_count", &self.stories.len())
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

impl Default for Browser {
    fn default() -> Self {
        let stories = all();
        let state = (stories[0].make)();
        Self {
            stories,
            selected: 0,
            state,
        }
    }
}

impl Browser {
    fn select(&mut self, index: usize) {
        if index != self.selected {
            self.selected = index;
            self.state = (self.stories[index].make)();
        }
    }
}

impl eframe::App for Browser {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut picked = None;
        egui::Panel::left("storybook-components")
            .exact_size(240.0)
            .resizable(false)
            .show(ui, |ui| {
                ui.heading("Components");
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut group = "";
                    for (index, story) in self.stories.iter().enumerate() {
                        if story.group != group {
                            group = story.group;
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(group).strong());
                            ui.add_space(4.0);
                        }
                        if ui
                            .selectable_label(self.selected == index, story.name)
                            .clicked()
                        {
                            picked = Some(index);
                        }
                    }
                });
            });
        if let Some(index) = picked {
            self.select(index);
        }
        let story = self.stories[self.selected];
        stage(ui, &story, self.state.as_mut());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_story_paints_a_few_frames() {
        let stories = super::all();
        assert!(!stories.is_empty());
        let mut seen: Vec<&str> = Vec::new();
        for story in &stories {
            if seen.last() != Some(&story.group) {
                assert!(
                    !seen.contains(&story.group),
                    "{} stories are split in the list",
                    story.group
                );
                seen.push(story.group);
            }
            super::run_story(story, 4);
        }
    }
}
