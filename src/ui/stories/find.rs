//! Find bar stories. Each one draws the bar from the review window over a code frame.

use super::Story;
use super::StoryState;
use crate::ui::find::CaseMatching;
use crate::ui::find::FindAction;
use crate::ui::find::FindEvent;
use crate::ui::find::FindMatch;
use crate::ui::find::FindPlace;
use crate::ui::find::FindReport;
use crate::ui::find::FindState;
use crate::ui::find::search;
use crate::ui::find::show;

const GROUP: &str = "Find bar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard", "empty"],
            group: GROUP,
            name: "Empty query",
            make: || Box::new(Fixture::open(FindPlace::Single, "", &["fn untouched() {}"])),
        },
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Current match",
            make: || {
                let mut story = Fixture::open(
                    FindPlace::Single,
                    "match",
                    &["match a", "match b", "match c"],
                );
                story
                    .state
                    .on_event(&FindEvent::Step { backward: false }, 3);
                Box::new(story)
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Two matches on a line",
            make: || {
                Box::new(Fixture::open(
                    FindPlace::Single,
                    "start",
                    &["let start = left.start", "return start;"],
                ))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard", "layout"],
            group: GROUP,
            name: "Split view",
            make: || Box::new(SplitFixture::new()),
        },
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Next and previous",
            make: || {
                Box::new(Fixture::open(
                    FindPlace::Single,
                    "alpha",
                    &["alpha one", "alpha two", "alpha three"],
                ))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Close",
            make: || {
                Box::new(Fixture {
                    reopen: true,
                    ..Fixture::open(FindPlace::Single, "close", &["close this bar"])
                })
            },
        },
    ]
}

struct Fixture {
    state: FindState,
    lines: Vec<String>,
    /// Shows an "Open find" button, for the story that closes the bar.
    reopen: bool,
}

impl Fixture {
    fn open(place: FindPlace, query: &str, lines: &[&str]) -> Self {
        let mut state = FindState::default();
        state.on_action(&FindAction::Open {
            place,
            selection: None,
        });
        if !query.is_empty() {
            state.on_event(&FindEvent::Query(query.to_owned()), 0);
        }
        Self {
            state,
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            reopen: false,
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if self.reopen && ui.button("Open find").clicked() {
            self.state.on_action(&FindAction::Open {
                place: FindPlace::Single,
                selection: None,
            });
        }
        host(ui, &mut self.state, &self.lines);
        status(ui, &self.state);
    }
}

struct SplitFixture {
    state: FindState,
    left: Vec<String>,
    right: Vec<String>,
}

impl SplitFixture {
    fn new() -> Self {
        let mut state = FindState::default();
        state.on_action(&FindAction::View {
            key: "split-story".to_owned(),
            split: true,
        });
        for (place, query) in [(FindPlace::Left, "left"), (FindPlace::Right, "right")] {
            state.on_action(&FindAction::Open {
                place,
                selection: None,
            });
            state.on_event(&FindEvent::Query(query.to_owned()), 0);
        }
        Self {
            state,
            left: vec!["left alpha".to_owned(), "left beta".to_owned()],
            right: vec!["right alpha".to_owned(), "right beta".to_owned()],
        }
    }
}

impl StoryState for SplitFixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (label, place) in [("Left", FindPlace::Left), ("Right", FindPlace::Right)] {
                if ui.button(label).clicked() {
                    self.state.on_action(&FindAction::Open {
                        place,
                        selection: None,
                    });
                }
            }
        });
        let lines = if self.state.showing() == Some(FindPlace::Right) {
            &self.right
        } else {
            &self.left
        };
        host(ui, &mut self.state, lines);
        status(ui, &self.state);
    }
}

fn host(ui: &mut egui::Ui, state: &mut FindState, lines: &[String]) {
    ui.label("The find bar from the review window, over a code frame.");
    let rect = code_frame(ui, lines.first().map_or("", String::as_str));
    let place = state.showing().unwrap_or(state.focused());
    let case = if state.case_on(place) {
        CaseMatching::Sensitive
    } else {
        CaseMatching::Insensitive
    };
    let matches = fixture_matches(lines, state.query_on(place), case);
    let Some(mut model) = state.model(&matches, rect) else {
        state.on_report(&FindReport::default(), 0);
        return;
    };
    model.clear_scrollbar = place != FindPlace::Left;
    let report = ui.push_id(place, |ui| show(ui, &model)).inner;
    state.on_report(&report, matches.len());
}

/// Matches from the same search the app runs, over the fixture lines as one pane.
fn fixture_matches<'a>(lines: &'a [String], query: &str, case: CaseMatching) -> Vec<FindMatch<'a>> {
    let cells = lines
        .iter()
        .enumerate()
        .map(|(row, line)| (row, 0, line.as_str()));
    search(cells, query, case)
        .into_iter()
        .map(|hit| FindMatch {
            label: lines[hit.row].as_str(),
        })
        .collect()
}

fn code_frame(ui: &mut egui::Ui, preview: &str) -> egui::Rect {
    let width = ui.available_width().max(320.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 88.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    ui.painter().rect_stroke(
        rect,
        4.0,
        ui.visuals().widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.left_top() + egui::vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        preview,
        egui::TextStyle::Monospace.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    rect
}

fn status(ui: &mut egui::Ui, state: &FindState) {
    let place = state.showing().unwrap_or(state.focused());
    let name = match place {
        FindPlace::Single => "single",
        FindPlace::Left => "left",
        FindPlace::Right => "right",
    };
    ui.label(format!(
        "open: {}    place: {name}    cursor: {}",
        state.is_open(),
        state.cursor_on(place),
    ));
}
