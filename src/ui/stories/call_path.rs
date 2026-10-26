//! Call-path diagram stories. Each diagram is laid out once, as the app does when it stores a path.

use super::Story;
use super::StoryState;
use crate::ui::call_path::CallPathProps;
use crate::ui::call_path::CallPathView;
use crate::ui::fixtures;

const GROUP: &str = "Call path";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "One caller",
            make: || {
                Box::new(Fixture::new(fixtures::call_path_view(
                    "parse",
                    &[&["main"]],
                )))
            },
        },
        Story {
            group: GROUP,
            name: "Several paths",
            make: || {
                Box::new(Fixture::new(fixtures::call_path_view(
                    "resolve",
                    &[
                        &["lookup", "jump", "on_click"],
                        &["lookup", "hover"],
                        &["cycle_edge", "on_click"],
                        &["store_call_path"],
                    ],
                )))
            },
        },
        Story {
            group: GROUP,
            name: "Shared edge",
            make: || Box::new(Fixture::new(fixtures::shared_edge_view())),
        },
        Story {
            group: GROUP,
            name: "Recursive visit",
            make: || {
                Box::new(Fixture::new(fixtures::call_path_view(
                    "walk",
                    &[&["walk", "outer", "walk"]],
                )))
            },
        },
        Story {
            group: GROUP,
            name: "No callers",
            make: || Box::new(Fixture::new(fixtures::call_path_view("orphan", &[]))),
        },
        Story {
            group: GROUP,
            name: "Scan stopped early",
            make: || {
                let mut view = fixtures::call_path_view("parse", &[&["compile", "main"]]);
                view.path.truncated = true;
                view.path.definitions = 3;
                Box::new(Fixture::new(view))
            },
        },
    ]
}

struct Fixture {
    view: CallPathView,
    last: String,
    hovered: Option<String>,
}

impl Fixture {
    fn new(view: CallPathView) -> Self {
        Self {
            view,
            last: "none".to_owned(),
            hovered: None,
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        ui.label(format!(
            "Box under the pointer: {}",
            self.hovered
                .as_deref()
                .map_or("none", crate::shell::symbol_name_from_node)
        ));
        ui.separator();
        let props = CallPathProps {
            view: &self.view,
            editor_symbol: None,
        };
        let report = ui
            .allocate_ui(egui::vec2(560.0, ui.available_height()), |ui| {
                crate::ui::call_path::show(ui, &props)
            })
            .inner;
        self.hovered = report.node_hover;
        if let Some(event) = report.events.last() {
            self.last = format!("{event:?}");
        }
    }
}
