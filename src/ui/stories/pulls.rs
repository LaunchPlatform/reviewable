//! Offline GitHub states. Story interactions never send requests.
use super::{Story, StoryState};
use crate::ui::pulls::{self, Event, State};
use crate::ui::sidebar::SidebarEvent;

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "Pull requests",
            name: "Connect GitHub",
            make: || Box::new(Fixture(State::signed_out(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Overview and changed files",
            make: || Box::new(Fixture(State::sample(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Pull request page",
            make: || Box::new(Fixture(State::sample(), Layout::Page)),
        },
    ]
}

enum Layout {
    Workspace,
    Page,
    Connection,
}
struct Fixture(State, Layout);

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut event = None;
        if matches!(self.1, Layout::Connection) {
            let _ = crate::ui::github::show(ui, &crate::ui::github::View::default());
            return;
        }
        if matches!(self.1, Layout::Page) {
            event = pulls::page(ui, &self.0);
        } else {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(
                        if self.0.unavailable() { 332. } else { 285. },
                        ui.available_height(),
                    ),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        if let Some(SidebarEvent::PullRequest(action)) =
                            pulls::column(ui, &self.0, 0.5)
                        {
                            event = Some(action);
                        }
                    },
                );
                ui.separator();
                ui.vertical(|ui| {
                    if let Some(action) = pulls::page(ui, &self.0) {
                        event = Some(action);
                    }
                });
            });
        }
        if matches!(event, Some(Event::Connect)) {
            self.1 = Layout::Connection;
        } else if let Some(
            action @ (Event::Expand(_)
            | Event::Step(_)
            | Event::Tab(_)
            | Event::Edit(_)
            | Event::File(_)
            | Event::Confirm
            | Event::Cancel),
        ) = event
        {
            self.0.handle(action, ui.ctx(), std::path::Path::new("."));
        }
    }
}
