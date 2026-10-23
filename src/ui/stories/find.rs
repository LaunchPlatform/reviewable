//! Find bar stories. Each one draws the bar from the review window over a code frame.

use super::Story;
use super::StoryState;
use crate::ui::find::FindMatch;
use crate::ui::find::FindModel;
use crate::ui::find::FindOut;
use crate::ui::find::FindPlace;
use crate::ui::find::FindState;
use crate::ui::find::apply;
use crate::ui::find::show;

const GROUP: &str = "Find bar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Empty query",
            make: || Box::new(Fixture::open(FindPlace::Single, "", &["fn untouched() {}"])),
        },
        Story {
            group: GROUP,
            name: "Current match",
            make: || {
                let mut story = Fixture::open(
                    FindPlace::Single,
                    "match",
                    &["match a", "match b", "match c"],
                );
                apply(&mut story.state, &FindOut::Next { count: 3 });
                Box::new(story)
            },
        },
        Story {
            group: GROUP,
            name: "Split view",
            make: || Box::new(SplitFixture::new()),
        },
        Story {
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
        apply(
            &mut state,
            &FindOut::Open {
                place,
                selection: None,
            },
        );
        if !query.is_empty() {
            apply(&mut state, &FindOut::Query(query.to_owned()));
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
            apply(
                &mut self.state,
                &FindOut::Open {
                    place: FindPlace::Single,
                    selection: None,
                },
            );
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
        apply(
            &mut state,
            &FindOut::View {
                key: "split-story".to_owned(),
                split: true,
            },
        );
        for (place, query) in [(FindPlace::Left, "left"), (FindPlace::Right, "right")] {
            apply(
                &mut state,
                &FindOut::Open {
                    place,
                    selection: None,
                },
            );
            apply(&mut state, &FindOut::Query(query.to_owned()));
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
                    apply(
                        &mut self.state,
                        &FindOut::Open {
                            place,
                            selection: None,
                        },
                    );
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
    let rect = code_frame(ui, lines.first().map(String::as_str).unwrap_or(""));
    let place = state.showing().unwrap_or(state.focused());
    let matches = fixture_matches(lines, state.query_on(place), state.case_on(place));
    let model = FindModel {
        open: state.is_open(),
        query: state.query_on(place),
        place,
        active: state.cursor_on(place),
        matches: &matches,
        anchor: Some(rect),
        case_sensitive: state.case_on(place),
        request_focus: state.wants_focus(),
        keys_blocked: false,
        clear_scrollbar: place != FindPlace::Left,
    };
    let events = ui.push_id(place, |ui| show(ui, &model)).inner;
    for event in &events {
        apply(state, event);
    }
}

fn fixture_matches<'a>(
    lines: &'a [String],
    query: &str,
    case_sensitive: bool,
) -> Vec<FindMatch<'a>> {
    if query.is_empty() {
        return Vec::new();
    }
    lines
        .iter()
        .filter(|line| line_has(line, query, case_sensitive))
        .map(|line| FindMatch {
            label: line.as_str(),
        })
        .collect()
}

fn line_has(line: &str, query: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        line.contains(query)
    } else {
        let line = line.to_ascii_lowercase();
        let query = query.to_ascii_lowercase();
        line.contains(&query)
    }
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
