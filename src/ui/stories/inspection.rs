//! Inspection panel stories. The panel's own events update its state; the rest are listed.

use super::Story;
use super::StoryState;
use crate::diff::ParsedDiff;
use crate::symbols::SymbolIndex;
use crate::ui::fixtures;
use crate::ui::inspection::InspectionPanes;
use crate::ui::inspection::InspectionProps;
use crate::ui::inspection::InspectionRepo;
use crate::ui::inspection::InspectionSource;
use crate::ui::tool_dock::DockTool;
use crate::ui::tool_dock::ToolDockState;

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
        use crate::ui::{ai::widgets::title_bar, tool_dock::DetachedTools};
        ui.set_max_width(400.);
        for (name, tool, windows) in [
            ("Docked", DockTool::Inspection, DetachedTools::None),
            ("Docked", DockTool::Ai, DetachedTools::None),
            (
                "Detached",
                DockTool::Ai,
                DetachedTools::One {
                    tool: DockTool::Ai,
                    top: DockTool::Ai,
                },
            ),
        ] {
            ui.weak(name);
            let state = ToolDockState {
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
        crate::ui::ai::widgets::test_filter(ui);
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
            group: "Inspection and AI",
            name: "Title bars",
            make: || Box::<TitleBars>::default(),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "chat"],
            group: "Inspection and AI",
            name: "Single panel",
            make: || Box::new(Fixture::tools(None)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "chat"],
            group: "Inspection and AI",
            name: "Stacked panels",
            make: || Box::new(Fixture::tools(Some(DockTool::Inspection))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "empty"],
            group: GROUP,
            name: "Empty",
            make: || Box::new(Fixture::new(InspectionPanes::default(), None)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection"],
            group: GROUP,
            name: "Single",
            make: || {
                let panes = InspectionPanes {
                    primary: Some(parse_cursor()),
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
                let mut panes = InspectionPanes::default();
                crate::ui::inspection::place_references(
                    &mut panes,
                    InspectionSource::After,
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
                let mut panes = InspectionPanes::default();
                crate::ui::inspection::place_call_path(
                    &mut panes,
                    InspectionSource::After,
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
                crate::ui::inspection::place_call_path(
                    &mut panes,
                    InspectionSource::After,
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
                let mut panes = InspectionPanes {
                    primary: Some(cursor),
                    ..Default::default()
                };
                crate::ui::inspection::place_call_path(&mut panes, InspectionSource::After, path);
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
fn both_sides() -> InspectionPanes {
    let before = crate::ui::CursorInfo {
        from_file: "src/parser.rs".to_owned(),
        ..fixtures::cursor_named("old_parse")
    };
    InspectionPanes {
        primary: Some(parse_cursor()),
        before: Some(before),
        ..Default::default()
    }
}

struct Fixture {
    state: ToolDockState,
    panes: InspectionPanes,
    index: SymbolIndex,
    diff: Option<ParsedDiff>,
    last: String,
}

impl Fixture {
    fn tools(top: Option<DockTool>) -> Self {
        let mut panes = InspectionPanes::default();
        crate::ui::inspection::place_call_path(
            &mut panes,
            InspectionSource::After,
            fixtures::shared_edge_view(),
        );
        let mut story = Self::new(panes, None);
        story.state.top = top;
        story
    }

    fn new(panes: InspectionPanes, diff: Option<&str>) -> Self {
        let symbols = vec![
            fixtures::symbol("parse", "src/parser.rs", 1, 4),
            fixtures::symbol("lex", "src/parser.rs", 5, 7),
            fixtures::symbol("render", "src/parser.rs", 8, 10),
        ];
        Self {
            state: ToolDockState::default(),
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
        let props = InspectionProps {
            repo: Some(InspectionRepo {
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
            crate::ui::tool_dock::WIDTH
        } else if self.state.expanded {
            ui.available_width()
        } else {
            420.0
        };
        let height = ui.available_height().max(360.0);
        let report = ui
            .allocate_ui(egui::vec2(width, height), |ui| {
                ui.set_min_size(egui::vec2(width, height));
                crate::ui::inspection::show(ui, self.state, &props)
            })
            .inner;
        if let Some(action) = report.dock_event {
            self.state.on_event(&action);
        }
        for event in report.events {
            if !matches!(
                event,
                crate::ui::inspection::InspectionEvent::AfterInspectionHeightShare(_)
            ) {
                self.last = format!("{event:?}");
            }
            self.state.apply_inspection(&event);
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
