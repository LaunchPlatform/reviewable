//! Context panel stories. The panel's own events update its state; the rest are listed.

use super::Story;
use super::StoryState;
use crate::diff::ParsedDiff;
use crate::symbols::SymbolIndex;
use crate::ui::context::dock::Tool;
use crate::ui::context::panel::ContextPane;
use crate::ui::context::panel::ContextPanes;
use crate::ui::context::panel::ContextProps;
use crate::ui::context::panel::ContextRepo;
use crate::ui::context::panel::ContextUiState;
use crate::ui::fixtures;

const GROUP: &str = "Symbol inspection";

const DIFF: &str = "\
@@ -1,6 +1,9 @@
-fn parse(text: &str) -> Ast {
-    old_parse(text)
+fn parse(text: &str, strict: bool) -> Ast {
+    let tokens = lex(text);
+    build(tokens, strict)
 }
+fn lex(text: &str) -> Vec<Token> {
+    text.split(' ').map(Token::new).collect()
+}
 fn render(ast: &Ast) -> String {
     ast.to_string()
 }
";

pub(super) fn stories() -> Vec<Story> {
    [pane_layouts(), symbol_examples()].concat()
}

#[derive(Default)]
struct TitleBars(String);

impl StoryState for TitleBars {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::context::{dock::Windows, widgets::title_bar};
        ui.set_max_width(400.);
        for (name, tool, windows) in [
            ("Docked", Tool::Context, Windows::None),
            ("Docked", Tool::Ai, Windows::None),
            (
                "Detached",
                Tool::Ai,
                Windows::One {
                    tool: Tool::Ai,
                    top: Tool::Ai,
                },
            ),
        ] {
            ui.weak(name);
            let state = ContextUiState {
                windows,
                ..Default::default()
            };
            let action = ui.push_id(ui.next_auto_id(), |ui| title_bar(ui, state, tool));
            if let Some(event) = action.inner {
                self.0 = format!("{event:?}");
            }
            ui.separator();
        }
        ui.label(format!("Last action  {}", self.0));
    }
}

struct TestFilter;

impl StoryState for TestFilter {
    fn ui(&mut self, ui: &mut egui::Ui) {
        crate::ui::context::widgets::test_filter(ui);
    }
}

fn pane_layouts() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["inspection", "tests"],
            group: GROUP,
            name: "Test filter",
            make: || Box::new(TestFilter),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "chat"],
            group: "Context and AI",
            name: "Title bars",
            make: || Box::<TitleBars>::default(),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "chat"],
            group: "Context and AI",
            name: "Single panel",
            make: || Box::new(Fixture::tools(None)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "chat"],
            group: "Context and AI",
            name: "Stacked panels",
            make: || Box::new(Fixture::tools(Some(Tool::Context))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "empty"],
            group: GROUP,
            name: "Empty",
            make: || Box::new(Fixture::new(ContextPanes::default(), None)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Single",
            make: || {
                let panes = ContextPanes {
                    current: Some(parse_cursor()),
                    ..Default::default()
                };
                Box::new(Fixture::new(panes, None))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Stacked",
            make: || Box::new(Fixture::new(both_sides(), Some(DIFF))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Expanded",
            make: || {
                let mut story = Fixture::new(both_sides(), Some(DIFF));
                story.state.expanded = true;
                Box::new(story)
            },
        },
    ]
}

fn symbol_examples() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Cross-file references",
            make: || {
                let mut panes = ContextPanes::default();
                crate::ui::context::panel::place_references(
                    &mut panes,
                    ContextPane::Current,
                    super::references::function_list(),
                );
                Box::new(Fixture::new(panes, None))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "loading"],
            group: GROUP,
            name: "Call paths while loading a file",
            make: || {
                let mut panes = ContextPanes::default();
                crate::ui::context::panel::place_call_path(
                    &mut panes,
                    ContextPane::Current,
                    fixtures::shared_edge_view(),
                );
                Box::new(Fixture::new(panes, None))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "With graph",
            make: || {
                let mut panes = both_sides();
                crate::ui::context::panel::place_call_path(
                    &mut panes,
                    ContextPane::Current,
                    fixtures::call_path_view(
                        "parse",
                        &[&["main", "run"], &["check", "run"], &["parse_all"]],
                    ),
                );
                Box::new(Fixture::new(panes, Some(DIFF)))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Many definitions",
            make: || {
                let mut cursor = parse_cursor();
                cursor.alternatives = (1..=12)
                    .map(|n| {
                        fixtures::symbol("parse", &format!("src/lang_{n:02}.rs"), n * 7, n * 7 + 5)
                    })
                    .collect();
                cursor.enclosing = Some(fixtures::symbol("compile", "src/driver.rs", 30, 60));
                let mut path = fixtures::call_path_view("parse", &[&["compile"]]);
                path.path.definitions = 13;
                let mut panes = ContextPanes {
                    current: Some(cursor),
                    ..Default::default()
                };
                crate::ui::context::panel::place_call_path(&mut panes, ContextPane::Current, path);
                Box::new(Fixture::new(panes, None))
            },
        },
    ]
}

fn parse_cursor() -> crate::ui::CursorInfo {
    fixtures::cursor_symbol(crate::symbols::Symbol {
        signature: "fn parse(text: &str, strict: bool) -> Ast".to_owned(),
        ..fixtures::symbol("parse", "src/parser.rs", 1, 4)
    })
}

/// The current commit's `parse` above, the removed `old_parse` call below.
fn both_sides() -> ContextPanes {
    let before = crate::ui::CursorInfo {
        from_file: "src/parser.rs".to_owned(),
        ..fixtures::cursor_named("old_parse")
    };
    ContextPanes {
        current: Some(parse_cursor()),
        before: Some(before),
        ..Default::default()
    }
}

struct Fixture {
    state: ContextUiState,
    panes: ContextPanes,
    index: SymbolIndex,
    diff: Option<ParsedDiff>,
    last: String,
}

impl Fixture {
    fn tools(top: Option<Tool>) -> Self {
        let mut panes = ContextPanes::default();
        crate::ui::context::panel::place_call_path(
            &mut panes,
            ContextPane::Current,
            fixtures::shared_edge_view(),
        );
        let mut story = Self::new(panes, None);
        story.state.top = top;
        story
    }

    fn new(panes: ContextPanes, diff: Option<&str>) -> Self {
        let symbols = vec![
            fixtures::symbol("parse", "src/parser.rs", 1, 4),
            fixtures::symbol("lex", "src/parser.rs", 5, 7),
            fixtures::symbol("render", "src/parser.rs", 8, 10),
        ];
        Self {
            state: ContextUiState::default(),
            panes,
            index: fixtures::index(symbols, 42),
            diff: diff.map(crate::diff::parse_unified),
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let props = ContextProps {
            repo: Some(ContextRepo {
                panes: &self.panes,
                index: &self.index,
                index_ready: true,
                before_index: Some(&self.index),
                indexing: false,
                processing_paths: false,
                diff: self
                    .diff
                    .as_ref()
                    .map(|parsed| ("src/parser.rs", parsed.lines.as_slice())),
            }),
            editor_symbol: Some("reviewable://commit/abc/src/symbols.rs#sym/fn:run@b14"),
        };
        let width = if !self.state.open {
            crate::ui::context::dock::WIDTH
        } else if self.state.expanded {
            ui.available_width()
        } else {
            420.0
        };
        let height = ui.available_height().max(360.0);
        let report = ui
            .allocate_ui(egui::vec2(width, height), |ui| {
                ui.set_min_size(egui::vec2(width, height));
                crate::ui::context::panel::show(ui, self.state, &props)
            })
            .inner;
        for event in report.events {
            if !matches!(
                event,
                crate::ui::context::panel::ContextEvent::StackRatio(_)
            ) {
                self.last = format!("{event:?}");
            }
            self.state.on_event(&event);
        }
    }
}

#[test]
fn title_bar_examples_use_independent_controls() {
    let ctx = egui::Context::default();
    ctx.options_mut(|o| o.warn_on_id_clash = true);
    let mut story = TitleBars::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| story.ui(ui));
    let clash = output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text().contains("First use of widget ID"))
    });
    output.drop_without_applying_deltas();
    assert!(!clash, "the example title bars share a widget ID");
}
