//! Component stories. No repository and no review shell.
//!
//! The left column lists components. The main area shows the selected story.
//! Each story draws the same widget the app draws, on the same dark surface.

use reviewable::ui::find::FindMatch;
use reviewable::ui::find::FindModel;
use reviewable::ui::find::FindOut;
use reviewable::ui::find::FindPlace;
use reviewable::ui::find::FindState;
use reviewable::ui::find::apply;
use reviewable::ui::find::show;

fn main() -> eframe::Result {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Storybook")
            .with_inner_size([960.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Storybook",
        native_options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            install_icon_fonts(&cc.egui_ctx);
            Ok(Box::new(Storybook::new()))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StoryId {
    Empty,
    CurrentMatch,
    Split,
    Cycle,
    Close,
}

impl StoryId {
    const ALL: [Self; 5] = [
        Self::Empty,
        Self::CurrentMatch,
        Self::Split,
        Self::Cycle,
        Self::Close,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Empty => "Empty query",
            Self::CurrentMatch => "Current match",
            Self::Split => "Split view",
            Self::Cycle => "Next and previous",
            Self::Close => "Close",
        }
    }

    fn salt(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::CurrentMatch => "indexed",
            Self::Split => "split",
            Self::Cycle => "cycle",
            Self::Close => "close",
        }
    }
}

struct Story {
    state: FindState,
    lines: Vec<String>,
}

struct SplitStory {
    state: FindState,
    left: Vec<String>,
    right: Vec<String>,
}

struct Storybook {
    selected: StoryId,
    empty: Story,
    indexed: Story,
    split: SplitStory,
    cycle: Story,
    close: Story,
}

impl Storybook {
    fn new() -> Self {
        Self {
            selected: StoryId::Empty,
            empty: open_story(FindPlace::Single, "", &["fn untouched() {}"]),
            indexed: indexed_story(),
            split: split_story(),
            cycle: open_story(
                FindPlace::Single,
                "alpha",
                &["alpha one", "alpha two", "alpha three"],
            ),
            close: open_story(FindPlace::Single, "close", &["close this bar"]),
        }
    }

    fn show_selected(&mut self, ui: &mut egui::Ui) {
        match self.selected {
            StoryId::Empty => {
                host(
                    ui,
                    StoryId::Empty.salt(),
                    &mut self.empty.state,
                    &self.empty.lines,
                );
                status(ui, &self.empty.state);
            }
            StoryId::CurrentMatch => {
                host(
                    ui,
                    StoryId::CurrentMatch.salt(),
                    &mut self.indexed.state,
                    &self.indexed.lines,
                );
                status(ui, &self.indexed.state);
            }
            StoryId::Split => {
                ui.horizontal(|ui| {
                    if ui.button("Left").clicked() {
                        apply(
                            &mut self.split.state,
                            &FindOut::Open {
                                place: FindPlace::Left,
                                selection: None,
                            },
                        );
                    }
                    if ui.button("Right").clicked() {
                        apply(
                            &mut self.split.state,
                            &FindOut::Open {
                                place: FindPlace::Right,
                                selection: None,
                            },
                        );
                    }
                });
                let lines = if self.split.state.showing() == Some(FindPlace::Right) {
                    &self.split.right
                } else {
                    &self.split.left
                };
                host(ui, StoryId::Split.salt(), &mut self.split.state, lines);
                status(ui, &self.split.state);
            }
            StoryId::Cycle => {
                host(
                    ui,
                    StoryId::Cycle.salt(),
                    &mut self.cycle.state,
                    &self.cycle.lines,
                );
                status(ui, &self.cycle.state);
            }
            StoryId::Close => {
                if ui.button("Open find").clicked() {
                    apply(
                        &mut self.close.state,
                        &FindOut::Open {
                            place: FindPlace::Single,
                            selection: None,
                        },
                    );
                }
                host(
                    ui,
                    StoryId::Close.salt(),
                    &mut self.close.state,
                    &self.close.lines,
                );
                status(ui, &self.close.state);
            }
        }
    }
}

impl eframe::App for Storybook {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::left("storybook-components")
            .exact_size(240.0)
            .resizable(false)
            .show(ui, |ui| {
                ui.heading("Components");
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Find bar").strong());
                ui.add_space(4.0);
                for story in StoryId::ALL {
                    if ui
                        .selectable_label(self.selected == story, story.name())
                        .clicked()
                    {
                        self.selected = story;
                    }
                }
            });
        ui.heading(self.selected.name());
        ui.label("The find bar from the review window, over a code frame.");
        ui.add_space(12.0);
        self.show_selected(ui);
    }
}

fn open_story(place: FindPlace, query: &str, lines: &[&str]) -> Story {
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
    Story {
        state,
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
    }
}

fn indexed_story() -> Story {
    let mut story = open_story(
        FindPlace::Single,
        "match",
        &["match a", "match b", "match c"],
    );
    apply(&mut story.state, &FindOut::Next { count: 3 });
    story
}

fn split_story() -> SplitStory {
    let mut state = FindState::default();
    apply(
        &mut state,
        &FindOut::View {
            key: "split-story".to_owned(),
            split: true,
        },
    );
    apply(
        &mut state,
        &FindOut::Open {
            place: FindPlace::Left,
            selection: None,
        },
    );
    apply(&mut state, &FindOut::Query("left".to_owned()));
    apply(
        &mut state,
        &FindOut::Open {
            place: FindPlace::Right,
            selection: None,
        },
    );
    apply(&mut state, &FindOut::Query("right".to_owned()));
    SplitStory {
        state,
        left: vec!["left alpha".to_owned(), "left beta".to_owned()],
        right: vec!["right alpha".to_owned(), "right beta".to_owned()],
    }
}

fn host(ui: &mut egui::Ui, salt: &str, state: &mut FindState, lines: &[String]) {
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
    let events = ui.push_id(salt, |ui| show(ui, &model)).inner;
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

fn install_icon_fonts(ctx: &egui::Context) {
    let mut definitions = egui::FontDefinitions::default();
    let fallback_fonts: Vec<String> = definitions.font_data.keys().cloned().collect();
    for font in iconflow::fonts() {
        definitions.font_data.insert(
            font.family.to_string(),
            std::sync::Arc::new(egui::FontData::from_static(font.bytes)),
        );
        let family = definitions
            .families
            .entry(egui::FontFamily::Name(font.family.into()))
            .or_default();
        family.insert(0, font.family.to_string());
        for fallback in &fallback_fonts {
            if fallback != font.family {
                family.push(fallback.clone());
            }
        }
    }
    ctx.set_fonts(definitions);
}
