//! References list stories. The rows are the uses Context draws for one symbol.

use super::Story;
use super::StoryState;
use crate::symbols::ReferenceAccess;
use crate::symbols::ReferenceList;
use crate::symbols::ReferenceSite;
use crate::ui::references::ReferenceProps;

const GROUP: &str = "References";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["navigation", "references"],
            group: GROUP,
            name: "Reads and writes",
            make: || Box::new(Fixture::new(field_list())),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "references"],
            group: GROUP,
            name: "Calls and values",
            make: || Box::new(Fixture::new(function_list())),
        },
    ]
}

fn site(
    path: &str,
    line: u32,
    access: ReferenceAccess,
    enclosing: &str,
    preview: &str,
    name: &str,
) -> ReferenceSite {
    let colors = crate::highlight::highlight_source(path, preview)
        .and_then(|painted| painted.lines.into_iter().next())
        .unwrap_or_default();
    let start = preview[..preview.rfind(name).expect("fixture reference")]
        .chars()
        .count();
    ReferenceSite {
        test: false,
        path: path.to_owned(),
        line,
        start,
        preview_start: start,
        end: start + name.chars().count(),
        access,
        enclosing: enclosing.to_owned(),
        preview: preview.to_owned(),
        colors,
    }
}

pub(super) fn field_list() -> ReferenceList {
    ReferenceList {
        name: "deferred_nav".to_owned(),
        kind: "field".to_owned(),
        path: "src/nav.rs".to_owned(),
        line: 12,
        address: "reviewable://src/nav.rs#field:deferred_nav@12".to_owned(),
        sites: vec![
            site(
                "src/nav.rs",
                40,
                ReferenceAccess::Read,
                "read_field",
                "nav.deferred_nav",
                "deferred_nav",
            ),
            site(
                "src/nav.rs",
                44,
                ReferenceAccess::Write,
                "write_field",
                "nav.deferred_nav = 1;",
                "deferred_nav",
            ),
            ReferenceSite {
                test: true,
                ..site(
                    "src/other.rs",
                    3,
                    ReferenceAccess::Read,
                    "peek",
                    "let _ = nav.deferred_nav;",
                    "deferred_nav",
                )
            },
        ],
        omitted: 0,
        production_omitted: 0,
    }
}

pub(super) fn function_list() -> ReferenceList {
    ReferenceList {
        name: "render".to_owned(),
        kind: "function".to_owned(),
        path: "src/ui.rs".to_owned(),
        line: 80,
        address: "reviewable://src/ui.rs#fn:render@80".to_owned(),
        sites: vec![
            site(
                "src/main.rs",
                12,
                ReferenceAccess::Call,
                "main",
                "render();",
                "render",
            ),
            site(
                "src/ui.rs",
                40,
                ReferenceAccess::Value,
                "draw",
                "map(render)",
                "render",
            ),
            ReferenceSite {
                test: true,
                ..site(
                    "src/ui.rs",
                    1902,
                    ReferenceAccess::Call,
                    "disconnect_clears_the_review_and_draft_when_the_session_changes",
                    "if let Some(view) = context.current_session().active_tab().selected_view() { render(view); }",
                    "render",
                )
            },
            site(
                "src/ui.rs",
                2037,
                ReferenceAccess::Value,
                "",
                "use super::{Center, Changes, Event, File, Navigation, Review, Session, render};",
                "render",
            ),
        ],
        omitted: 2,
        production_omitted: 2,
    }
}

struct Fixture {
    list: ReferenceList,
    last: String,
}

impl Fixture {
    fn new(list: ReferenceList) -> Self {
        Self {
            list,
            last: String::new(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Last: {}", self.last));
            crate::ui::context::widgets::test_filter(ui);
        });
        let report = crate::ui::references::show(ui, &ReferenceProps { list: &self.list });
        if let Some(event) = report.events.last() {
            self.last = format!("{event:?}");
        }
    }
}
