//! Tab bar stories. Events drive a real `TabStrip`, the same history the app keeps.

use super::Story;
use super::StoryState;
use crate::shell::TabStrip;
use crate::shell::ViewKind;
use crate::ui::fixtures::view;
use crate::ui::tab_bar::TabBarEvent;
use crate::ui::tab_bar::TabBarLabels;

const GROUP: &str = "Tab bar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Navigation",
            tags: &["history", "empty"],
            group: GROUP,
            name: "One tab, no history",
            make: || {
                Box::new(Fixture::new(TabStrip::new(
                    crate::shell::ViewSnapshot::blank(),
                )))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["history"],
            group: GROUP,
            name: "Active review and other tabs",
            make: || {
                let mut strip = TabStrip::new(view("src/main.rs", ViewKind::File, 0, ""));
                for n in [152, 159, 152] {
                    strip.open_new(view("src/view.rs", ViewKind::PullDiff(n), 0, ""));
                }
                Box::new(Fixture::new(strip))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["history"],
            group: GROUP,
            name: "Several tabs",
            make: || {
                let mut strip = TabStrip::new(view("src/main.rs", ViewKind::Diff, 0, ""));
                strip.open_new(view("src/ui/tabs.rs", ViewKind::File, 0, ""));
                strip.open_new(view("README.md", ViewKind::File, 0, ""));
                let _ = strip.select(1);
                strip.record_jump(view("src/ui/app.rs", ViewKind::File, 18, ""));
                strip.record_jump(view("src/ui/tabs.rs", ViewKind::File, 25, ""));
                Box::new(Fixture::new(strip))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["history"],
            group: GROUP,
            name: "Back and forward menus",
            make: || {
                let mut strip = TabStrip::new(view("src/main.rs", ViewKind::Diff, 0, ""));
                for (path, line, name) in [
                    ("src/ui/app/mod.rs", 120, "update"),
                    ("src/ui/tabs.rs", 121, "navigate"),
                    ("src/shell/history.rs", 221, "record_jump"),
                    ("src/shell/history.rs", 231, "go_back"),
                ] {
                    strip.record_jump(view(path, ViewKind::File, line, name));
                }
                strip.record_jump(crate::shell::InternalPage::GitHub.snapshot());
                let _ = strip.go_back();
                Box::new(Fixture::new(strip))
            },
        },
    ]
}

struct Fixture {
    strip: TabStrip,
    last: String,
    modes: crate::ui::document_modes::Props<'static>,
}

impl Fixture {
    fn new(strip: TabStrip) -> Self {
        Self {
            strip,
            last: "none".to_owned(),
            modes: crate::ui::document_modes::Props {
                has_repository: true,
                ..Default::default()
            },
        }
    }

    fn apply(&mut self, event: TabBarEvent, now: f64) {
        use crate::ui::{NavMode, document_modes::Event};
        match event {
            TabBarEvent::Mode(Event::Zen) => {
                self.modes.nav = if self.modes.nav == NavMode::Zen {
                    NavMode::Off
                } else {
                    NavMode::Zen
                };
            }
            TabBarEvent::Mode(Event::Fullscreen) => {
                self.modes.fullscreen_since = self.modes.fullscreen_since.is_none().then_some(now);
            }
            TabBarEvent::Mode(Event::About) => {}
            TabBarEvent::Back => drop(self.strip.go_back()),
            TabBarEvent::Forward => drop(self.strip.go_forward()),
            TabBarEvent::Earlier(index) => drop(self.strip.select_earlier(index)),
            TabBarEvent::Later(index) => drop(self.strip.select_later(index)),
            TabBarEvent::Move(id, target) => {
                let _ = self.strip.move_tab(id, target);
            }
            TabBarEvent::Select(index) => drop(self.strip.select(index)),
            TabBarEvent::Close(index) => drop(self.strip.close(index)),
            TabBarEvent::Menu(id, action) => {
                use crate::ui::tab_bar::TabAction;
                let Some(i) = self.strip.tabs().iter().position(|t| t.id == id) else {
                    return;
                };
                let view = self.strip.tabs()[i].view.clone();
                match action {
                    TabAction::OpenPull => {
                        if let Some(page) = view.kind.workspace() {
                            let _ = self.strip.select(i);
                            self.strip.record_jump(page.snapshot());
                        }
                    }
                    TabAction::OpenPullNewTab => {
                        if let Some(page) = view.kind.workspace() {
                            self.strip.open_new(page.snapshot());
                        }
                    }
                    TabAction::Duplicate => self.strip.open_new(view),
                    TabAction::Close => drop(self.strip.close(i)),
                    TabAction::CloseOthers | TabAction::CloseRight => {
                        for j in (0..self.strip.tabs().len()).rev() {
                            if j > i || (j < i && action == TabAction::CloseOthers) {
                                let _ = self.strip.close(j);
                            }
                        }
                    }
                }
            }
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let labels = TabBarLabels::of(&self.strip);
        let mut history = crate::ui::tab_bar::HistoryControls::new(&self.strip);
        let tab_event = crate::ui::tab_bar::show(ui, &labels.props(&self.strip), &self.modes);
        let current = &self.strip.active().view;
        if current.path.is_empty() {
            history.page(ui);
        } else {
            use crate::ui::ai::widgets;
            widgets::document_header(
                ui,
                &widgets::Title {
                    path: &current.path,
                    notice: "Read only",
                    change: None,
                },
                &mut history,
                None,
                None,
            );
        }
        let keyboard_free = !ui.ctx().egui_wants_keyboard_input();
        let event = tab_event.or(history.event).or_else(|| {
            ui.input_mut(|input| {
                if keyboard_free && input.consume_key(egui::Modifiers::NONE, egui::Key::F) {
                    Some(TabBarEvent::Mode(
                        crate::ui::document_modes::Event::Fullscreen,
                    ))
                } else if input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft) {
                    Some(TabBarEvent::Back)
                } else if input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowRight) {
                    Some(TabBarEvent::Forward)
                } else {
                    None
                }
            })
        });
        if let Some(event) = event {
            self.last = format!("{event:?}");
            self.apply(event, ui.input(|i| i.time));
        }
        ui.add_space(12.0);
        if self.strip.can_back() || self.strip.can_forward() {
            ui.label("Click an arrow to navigate. Right-click it to pick a view from this tab’s history.");
        }
        if self.strip.tabs().len() > 1 {
            ui.label("Drag a tab to rearrange it. Release outside the strip to cancel.");
        }
        ui.label(format!("Last event: {}", self.last));
        ui.label(format!(
            "Showing: {}",
            crate::shell::history_label(&self.strip.active().view)
        ));
        if ui.button("Open a new tab").clicked() {
            let count = self.strip.tabs().len() + 1;
            self.strip.open_new(view(
                &format!("src/extra_{count}.rs"),
                ViewKind::File,
                0,
                "",
            ));
        }
    }
}

#[test]
fn typing_in_catalog_search_does_not_toggle_fullscreen() {
    let ctx = egui::Context::default();
    let mut fixture = Fixture::new(TabStrip::new(crate::shell::ViewSnapshot::blank()));
    let mut search = String::new();
    for events in [
        vec![],
        vec![
            egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("f".into()),
        ],
    ] {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.text_edit_singleline(&mut search).request_focus();
                fixture.ui(ui);
            },
        )
        .drop_without_applying_deltas();
    }
    assert_eq!(search, "f");
    assert!(fixture.modes.fullscreen_since.is_none());
}
