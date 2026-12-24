//! Exercise the same Markdown path as review comments, including the source controls.
use super::{Story, StoryState};
use crate::shell::markdown::Markdown;
use crate::ui::worker::{Priority, Worker};

// Each story needs a non-capturing factory. Embed the files used for
// compatibility checks without reading from disk when a story is selected.
macro_rules! example {
    ($group:expr, $name:literal, $file:literal) => {
        Story {
            folder: "Components/Markdown",
            tags: &["diagrams", "markdown"],
            group: $group,
            name: $name,
            make: || {
                Box::new(Fixture::Start(Input::Mermaid(include_str!(concat!(
                    "../../../docs/",
                    $file,
                    ".mmd"
                )))))
            },
        }
    };
}

pub(super) fn sequences() -> Vec<Story> {
    const GROUP: &str = "Mermaid sequences";
    vec![
        example!(GROUP, "Sign in", "sequences/login"),
        Story {
            folder: "Components/Markdown",
            tags: &["diagrams", "markdown", "ai"],
            group: GROUP,
            name: "Agent sequence reply",
            make: || {
                Box::new(Fixture::Start(Input::AgentReply(
                    "```\nseqDiagram\n    client[Client] --> server[Server]\n    request[request] --> make\n    make[make] --> story\n```",
                )))
            },
        },
        example!(GROUP, "Cache hit or miss", "sequences/cache"),
        example!(GROUP, "Replicate a review", "sequences/replication"),
        example!(
            GROUP,
            "Wide labels and nested frames",
            "sequences/boundaries"
        ),
    ]
}

pub(super) fn missing_header() -> Story {
    Story {
        folder: "Components/Markdown",
        tags: &["diagrams", "markdown", "ai"],
        group: "Mermaid flows",
        name: "Missing diagram header",
        make: || {
            Box::new(Fixture::Start(Input::AgentReply(
                "```mermaid\na[Read] --> b[Check]\n```",
            )))
        },
    }
}

pub(super) fn diagrams() -> Vec<Story> {
    vec![
        example!(
            "Mermaid flows",
            "Flowchart with subgraphs",
            "mermaid/flowchart-subgraph"
        ),
        example!("Mermaid flows", "State diagram", "mermaid/state"),
        example!("Mermaid flows", "Git graph", "mermaid/gitgraph"),
        example!("Mermaid flows", "Agent flow", "mermaid/agentflow"),
        example!("Mermaid flows", "Event modeling", "mermaid/eventmodeling"),
        example!("Mermaid flows", "Railroad diagram", "mermaid/railroad"),
        example!("Mermaid flows", "Swimlanes", "mermaid/swimlanes"),
        example!("Mermaid models", "Class diagram", "mermaid/class"),
        example!("Mermaid models", "Entity relationships", "mermaid/er"),
        example!("Mermaid models", "Requirements", "mermaid/requirement"),
        example!("Mermaid models", "C4 context", "mermaid/c4"),
        example!("Mermaid models", "Architecture", "mermaid/architecture"),
        example!("Mermaid models", "Block diagram", "mermaid/block"),
        example!("Mermaid models", "Packet structure", "mermaid/packet"),
        example!("Mermaid models", "ZenUML", "mermaid/zenuml"),
        example!("Mermaid models", "Use case", "mermaid/usecase"),
        example!("Mermaid planning", "User journey", "mermaid/journey"),
        example!("Mermaid planning", "Gantt chart", "mermaid/gantt"),
        example!("Mermaid planning", "Timeline", "mermaid/timeline"),
        example!("Mermaid planning", "Kanban board", "mermaid/kanban"),
        example!("Mermaid planning", "Wardley map", "mermaid/wardley"),
        example!("Mermaid charts", "Pie chart", "mermaid/pie"),
        example!("Mermaid charts", "Quadrant chart", "mermaid/quadrant"),
        example!("Mermaid charts", "Sankey diagram", "mermaid/sankey"),
        example!("Mermaid charts", "XY chart", "mermaid/xychart"),
        example!("Mermaid charts", "Radar chart", "mermaid/radar"),
        example!("Mermaid charts", "Treemap", "mermaid/treemap"),
        example!("Mermaid charts", "Venn diagram", "mermaid/venn"),
        example!("Mermaid maps", "Mind map", "mermaid/mindmap"),
        example!("Mermaid maps", "Cynefin", "mermaid/cynefin"),
        example!("Mermaid maps", "Ishikawa", "mermaid/ishikawa"),
        example!("Mermaid maps", "Tree view", "mermaid/tree-view"),
    ]
}

// Each selection owns one cancellable job. Switching stories drops the receiver
// and its cancellation token, so a previous result can't enter the next view.
#[derive(Clone, Copy)]
enum Input {
    Mermaid(&'static str),
    AgentReply(&'static str),
}

pub(super) fn agent_reply(source: &'static str) -> Box<dyn StoryState> {
    Box::new(Fixture::Start(Input::AgentReply(source)))
}

enum Fixture {
    Start(Input),
    Loading(Option<Worker<Markdown>>),
    Ready(Markdown),
    Failed,
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if let Self::Start(input) = *self {
            *self = match Worker::queued(Priority::Visible, ctx.clone(), move |cancel| {
                let source = match input {
                    Input::AgentReply(reply) => {
                        return Markdown::agent_reply(reply, cancel, |_| None);
                    }
                    Input::Mermaid(source) => source,
                };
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
