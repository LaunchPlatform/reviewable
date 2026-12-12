//! References list stories: functions across files, variables with reads/writes, and empty state.

use super::Story;
use super::StoryState;
use crate::symbols::ReferenceList;
use crate::ui::fixtures;
use crate::ui::references::ReferencesProps;
use crate::ui::references::ReferencesView;

const GROUP: &str = "References";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Function across files",
            make: || Box::new(Fixture::new(fixtures::function_references_view())),
        },
        Story {
            group: GROUP,
            name: "Variable reads and writes",
            make: || Box::new(Fixture::new(fixtures::variable_references_view())),
        },
        Story {
            group: GROUP,
            name: "No references",
            make: || {
                Box::new(Fixture::new(ReferencesView::new(ReferenceList {
                    target: "unused_var".to_owned(),
                    kind: "binding".to_owned(),
                    address: "reviewable://worktree/src/lib.rs#sym/var:unused_var@b12".to_owned(),
                    path: "src/lib.rs".to_owned(),
                    line: 2,
                    is_function: false,
                    definitions: 1,
                    references: Vec::new(),
                })))
            },
        },
    ]
}

struct Fixture {
    view: ReferencesView,
    last: String,
}

impl Fixture {
    fn new(view: ReferencesView) -> Self {
        Self {
            view,
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        ui.add_space(8.0);
        let props = ReferencesProps { view: &self.view };
        let report = ui
            .allocate_ui(egui::vec2(420.0, ui.available_height().max(320.0)), |ui| {
                crate::ui::references::show(ui, &props)
            })
            .inner;
        for event in report.events {
            self.last = format!("{event:?}");
        }
    }
}
