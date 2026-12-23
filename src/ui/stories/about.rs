//! About dialog and status-bar version button stories.

use super::Story;
use super::StoryState;
use crate::ui::about::AboutEvent;
use crate::ui::about::AboutProps;
use crate::ui::about::VersionBadgeEvent;

const GROUP: &str = "About";

fn story(name: &'static str, make: fn() -> Box<dyn StoryState>) -> Story {
    Story {
        folder: "Components/Application",
        tags: &["info"],
        group: GROUP,
        name,
        make,
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        story("About dialog", || {
            Box::new(DialogFixture {
                open: true,
                last: "none".to_owned(),
            })
        }),
        story("Status bar version", || {
            Box::new(StatusBarFixture {
                open: false,
                preview: None,
            })
        }),
        story("Preview build", || {
            Box::new(StatusBarFixture {
                open: false,
                preview: Some("PR #123 · feature · abc1234"),
            })
        }),
    ]
}

struct DialogFixture {
    open: bool,
    last: String,
}

impl StoryState for DialogFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Last event: {}", self.last));
            if !self.open && ui.button("Reopen About").clicked() {
                self.open = true;
            }
        });
        if !self.open {
            return;
        }
        let props = AboutProps::current();
        if let Some(event) = crate::ui::about::show(ui, &props) {
            self.last = format!("{event:?}");
            match event {
                AboutEvent::Close => self.open = false,
            }
        }
    }
}

struct StatusBarFixture {
    open: bool,
    preview: Option<&'static str>,
}

impl StoryState for StatusBarFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let props = AboutProps::current();
        ui.label("Click the version at the right end of the bar to toggle the About dialog.");
        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            crate::ui::appearance::apply_colors(ui.visuals_mut());
            egui::Sides::new().shrink_left().show(
                ui,
                |ui| {
                    ui.label("Comparing main..feature");
                },
                |ui| {
                    if let Some(VersionBadgeEvent::Clicked) =
                        crate::ui::about::show_version_button(ui, props.version, self.preview)
                    {
                        self.open = !self.open;
                    }
                },
            );
        });
        if self.open && crate::ui::about::show(ui, &props) == Some(AboutEvent::Close) {
            self.open = false;
        }
    }
}
