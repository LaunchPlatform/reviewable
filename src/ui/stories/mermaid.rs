//! Exercise the same Markdown path as review comments, including the source controls.
use super::{Story, StoryState};
use crate::shell::markdown::Markdown;
use crate::ui::worker::{Priority, Worker};

// Each story needs a non-capturing factory. Embed the files used for
// compatibility checks without reading from disk when a story is selected.
macro_rules! example {
    ($group:expr, $name:literal, $file:literal) => {
        Story {
            group: $group,
            name: $name,
            make: || {
                Box::new(Fixture::Start(include_str!(concat!(
                    "../../../docs/",
                    $file,
                    ".mmd"
                ))))
            },
        }
    };
}

pub(super) fn sequences() -> Vec<Story> {
    const GROUP: &str = "Mermaid sequences";
    vec![
        example!(GROUP, "Sign in", "sequences/login"),
        example!(GROUP, "Cache hit or miss", "sequences/cache"),
        example!(GROUP, "Replicate a review", "sequences/replication"),
        example!(
            GROUP,
            "Wide labels and nested frames",
            "sequences/boundaries"
        ),
    ]
}

pub(super) fn diagrams() -> Vec<Story> {
    const GROUP: &str = "Mermaid diagrams";
    vec![
        example!(
            GROUP,
            "Flowchart with subgraphs",
            "mermaid/flowchart-subgraph"
        ),
        example!(GROUP, "Class diagram", "mermaid/class"),
        example!(GROUP, "State diagram", "mermaid/state"),
        example!(GROUP, "Entity relationships", "mermaid/er"),
        example!(GROUP, "Git graph", "mermaid/gitgraph"),
        example!(GROUP, "User journey", "mermaid/journey"),
        example!(GROUP, "Gantt chart", "mermaid/gantt"),
        example!(GROUP, "Pie chart", "mermaid/pie"),
        example!(GROUP, "Mind map", "mermaid/mindmap"),
        example!(GROUP, "Timeline", "mermaid/timeline"),
        example!(GROUP, "Quadrant chart", "mermaid/quadrant"),
        example!(GROUP, "Requirements", "mermaid/requirement"),
        example!(GROUP, "C4 context", "mermaid/c4"),
        example!(GROUP, "Architecture", "mermaid/architecture"),
        example!(GROUP, "Block diagram", "mermaid/block"),
        example!(GROUP, "Packet structure", "mermaid/packet"),
        example!(GROUP, "Sankey diagram", "mermaid/sankey"),
        example!(GROUP, "XY chart", "mermaid/xychart"),
        example!(GROUP, "Kanban board", "mermaid/kanban"),
        example!(GROUP, "Radar chart", "mermaid/radar"),
        example!(GROUP, "Treemap", "mermaid/treemap"),
        example!(GROUP, "ZenUML", "mermaid/zenuml"),
        example!(GROUP, "Agent flow", "mermaid/agentflow"),
        example!(GROUP, "Cynefin", "mermaid/cynefin"),
        example!(GROUP, "Event modeling", "mermaid/eventmodeling"),
        example!(GROUP, "Ishikawa", "mermaid/ishikawa"),
        example!(GROUP, "Railroad diagram", "mermaid/railroad"),
        example!(GROUP, "Swimlanes", "mermaid/swimlanes"),
        example!(GROUP, "Tree view", "mermaid/tree-view"),
        example!(GROUP, "Use case", "mermaid/usecase"),
        example!(GROUP, "Venn diagram", "mermaid/venn"),
        example!(GROUP, "Wardley map", "mermaid/wardley"),
    ]
}

// Each selection owns one cancellable job. Switching stories drops the receiver
// and its cancellation token, so a previous result can't enter the next view.
enum Fixture {
    Start(&'static str),
    Loading(Option<Worker<Markdown>>),
    Ready(Markdown),
    Failed,
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if let Self::Start(source) = *self {
            *self = match Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                Markdown::parse_cancelable(
                    &format!("```mermaid\n{source}```"),
                    cancel,
                    &mut crate::shell::markdown::DiagramBudget::default(),
                )
            }) {
                Ok(worker) => Self::Loading(Some(worker)),
                Err(_) => Self::Failed,
            };
        }
        if let Self::Loading(worker) = self
            && let Some(result) = Worker::poll(worker)
        {
            *self = result.map_or(Self::Failed, Self::Ready);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        match self {
            Self::Start(_) => ui.ctx().request_repaint(),
            Self::Loading(_) => {}
            Self::Ready(doc) => {
                egui::ScrollArea::vertical().show(ui, |ui| doc.show_body(ui));
            }
            Self::Failed => {
                ui.weak("Could not prepare the example.");
            }
        }
    }
}
