//! Call path stories with offline caller walks and source excerpts.

use super::Story;
use super::StoryState;
use crate::ui::call_path::CallPathProps;
use crate::ui::call_path::CallPathView;
use crate::ui::fixtures;

const GROUP: &str = "Call path";

pub(super) fn stories() -> Vec<Story> {
    vec![
        file_map(),
        Story {
            name: "Processing files",
            make: || {
                Box::new(FileMap {
                    example: Example::Processing,
                    ..FileMap::default()
                })
            },
            ..file_map()
        },
        Story {
            name: "New callers available",
            make: || {
                Box::new(FileMap {
                    example: Example::Updated,
                    ..FileMap::default()
                })
            },
            ..file_map()
        },
        Story {
            name: "Deep callers",
            make: || {
                Box::new(FileMap {
                    example: Example::Deep,
                    ..FileMap::default()
                })
            },
            ..file_map()
        },
        hop_sequence(),
        Story {
            folder: "Components/Code",
            tags: &["navigation", "graph"],
            group: GROUP,
            name: "Same name in two modules",
            make: || {
                let mut path =
                    fixtures::call_path("commit_id", &[&["checked", "commit_id", "commit_id"]]);
                path.definitions = 3;
                for (site, (file, line)) in path.chains[0].iter_mut().zip([
                    ("src/analysis/providers.rs", 145),
                    ("src/git/mod.rs", 685),
                    ("src/git/cli.rs", 261),
                ]) {
                    file.clone_into(&mut site.path);
                    site.line = line;
                    site.address = format!("reviewable://worktree/{file}#sym/fn:{}@b1", site.name);
                }
                path.address.clone_from(&path.chains[0][2].address);
                Box::new(Fixture::new(CallPathView::new(
                    path,
                    &crate::symbols::SymbolIndex::default(),
                )))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "graph"],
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
            folder: "Components/Code",
            tags: &["navigation", "graph"],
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
            folder: "Components/Code",
            tags: &["navigation", "graph"],
            group: GROUP,
            name: "Shared edge",
            make: || Box::new(Fixture::new(fixtures::shared_edge_view())),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "graph"],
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
            folder: "Components/Code",
            tags: &["navigation", "graph", "empty"],
            group: GROUP,
            name: "No callers",
            make: || Box::new(Fixture::new(fixtures::call_path_view("orphan", &[]))),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "graph"],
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
                crate::ui::call_path::show(ui, &props, crate::ui::kit::Toggle::Off)
            })
            .inner;
        self.hovered = report.node_hover;
        if let Some(event) = report.events.last() {
            self.last = format!("{event:?}");
        }
    }
}

fn file_map() -> Story {
    Story {
        folder: "Components/Code",
        tags: &["navigation", "graph"],
        group: GROUP,
        name: "File map",
        make: || Box::<FileMap>::default(),
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Example {
    #[default]
    Map,
    Processing,
    Updated,
    Deep,
    Sequence,
}

#[derive(Default)]
struct FileMap {
    example: Example,
    job: Option<crate::ui::worker::Worker<(CallPathView, crate::symbols::SymbolIndex)>>,
    index: Option<crate::symbols::SymbolIndex>,
    cursor: Option<crate::ui::EdgeCursor>,
    view: Option<CallPathView>,
    last: String,
}

fn sample(
    example: Example,
    cancel: &std::sync::atomic::AtomicBool,
) -> (CallPathView, crate::symbols::SymbolIndex) {
    let mut sources: std::collections::BTreeMap<_, _> = [
        (
            "src/main.rs",
            r"mod api;
mod import;
mod cli;
mod search;
mod app;
mod keys;

fn main() {
    let input = std::env::args().nth(1).unwrap_or_default();
    cli::run(&input, &input);
}
",
        ),
        (
            "src/keys.rs",
            r"/// Canonical form used for lookups.
pub fn normalize(key: &str) -> String {
    key.trim().to_lowercase()
}

pub fn matches(left: &str, right: &str) -> bool {
    normalize(left) == normalize(right)
}
",
        ),
        (
            "src/api.rs",
            r"use std::collections::HashMap;

pub fn lookup(
    records: &HashMap<String, usize>,
    query: &str,
) -> Option<usize> {
    let key = crate::keys::normalize(query);
    records.get(&key).copied()
}

pub fn first_key(input: &str) -> Option<String> {
    crate::import::load(input).into_iter().next()
}
",
        ),
        (
            "src/import.rs",
            r"pub fn load(input: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for line in input.lines() {
        let key = crate::keys::normalize(line);
        if !key.is_empty() {
            keys.push(key);
        }
    }
    keys
}
",
        ),
        (
            "src/app.rs",
            r"pub fn on_submit(text: &str, query: &str) -> bool {
    crate::search::contains(text, query)
}
",
        ),
        (
            "src/search.rs",
            r"pub fn contains(text: &str, query: &str) -> bool {
    crate::cli::run(text, query).is_some()
}
",
        ),
        (
            "src/cli.rs",
            r"use std::collections::HashMap;

pub fn run(input: &str, query: &str) -> Option<usize> {
    let keys = crate::import::load(input);
    let mut records = HashMap::new();
    for (i, key) in keys.into_iter().enumerate() {
        records.insert(key, i);
    }
    crate::api::lookup(&records, query)
}
",
        ),
    ]
    .into_iter()
    .map(|(p, s)| (p.to_owned(), s.to_owned()))
    .collect();
    if example == Example::Updated {
        let (mut view, _) = sample(Example::Map, cancel);
        let (_, index) = sample(Example::Deep, cancel);
        view.prepare_update(&index);
        return (view, index);
    }
    if example == Example::Deep {
        sources.insert(
            "src/main.rs".into(),
            r"mod api;
mod import;
mod cli;
mod search;
mod app;
mod keys;
mod events;

fn main() { events::start(); }
"
            .into(),
        );
        sources.insert(
            "src/events.rs".into(),
            r#"pub fn start() { listen(); }
fn listen() { dispatch(); }
fn dispatch() { crate::app::on_submit("records", "query"); }
"#
            .into(),
        );
    }
    let index = crate::symbols::SymbolIndex::from_source_tree(
        &sources,
        "abc",
        crate::git::review::Retention::Session,
        cancel,
    );
    let address = index
        .symbols
        .iter()
        .find(|n| n.name == "normalize")
        .map_or("", |n| n.address.as_str());
    (
        CallPathView::new(index.call_path_for(address), &index),
        index,
    )
}

impl StoryState for FileMap {
    fn logic(&mut self, ctx: &egui::Context) {
        use crate::ui::worker::Worker;
        if let Some(result) = Worker::poll(&mut self.job) {
            match result {
                Ok((view, index)) => {
                    self.view = Some(view);
                    self.index = Some(index);
                }
                Err(error) => self.last = error.to_string(),
            }
        } else if self.view.is_none() && self.job.is_none() && self.last.is_empty() {
            let example = self.example;
            match Worker::start("map-story", ctx.clone(), move |cancel| {
                sample(example, cancel)
            }) {
                Ok(job) => self.job = Some(job),
                Err(error) => self.last = error.to_string(),
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let hint = if self.example == Example::Deep && self.last.is_empty() {
            "Expand events.rs or choose 8 layers to trace the call back to main."
        } else if matches!(
            self.example,
            Example::Map | Example::Processing | Example::Updated
        ) && self.last.is_empty()
        {
            "Click a curve to pin its route. Click a highlighted call line to open the call site."
        } else {
            &self.last
        };
        ui.add(egui::Label::new(hint).truncate());
        if let Some(view) = &mut self.view {
            if self.example == Example::Sequence {
                crate::ui::call_path::map::sequence_story(ui, view);
                return;
            }
            let props = CallPathProps {
                view,
                editor_symbol: None,
            };
            let report = crate::ui::call_path::show(
                ui,
                &props,
                (self.example == Example::Processing).into(),
            );
            if report.refresh {
                view.apply_update();
            }
            if let Some(event) = report.events.last()
                && let Some(index) = &self.index
            {
                use crate::ui::call_path::CallPathEvent;
                self.last = match event {
                    CallPathEvent::CycleEdge { from, to } => {
                        let sites = crate::symbols::sites_for_edge(index, from, to);
                        crate::ui::call_path::advance_edge(&mut self.cursor, from, to, &sites)
                            .map_or_else(
                                || "No call site found".to_owned(),
                                |site| format!("{}:{}  ·  {}", site.path, site.line, site.text),
                            )
                    }
                    CallPathEvent::Retarget(address) => {
                        self.view = CallPathView::retarget(index, address);
                        String::new()
                    }
                    CallPathEvent::Open {
                        path, line, name, ..
                    } => format!("{path}:{line}  ·  {name}()"),
                };
            }
        }
    }
}

fn hop_sequence() -> Story {
    Story {
        name: "Hop sequence",
        make: || {
            Box::new(FileMap {
                example: Example::Sequence,
                ..FileMap::default()
            })
        },
        ..file_map()
    }
}
