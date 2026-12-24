//! Private review controls in isolation, backed by in-memory fixtures.
use super::{Story, StoryState};
use crate::git::ChangedFile;
use crate::ui::{
    fixtures,
    marks::{self, Action, Files, Rating, Target},
    sidebar,
};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Review",
            group: "Review marks",
            name: "Hunk ratings",
            tags: &["diff", "review", "keyboard"],
            make: || Box::new(Ratings::default()),
        },
        Story {
            folder: "Components/Review",
            group: "Review marks",
            name: "Gutter actions",
            tags: &["diff", "review", "hover"],
            make: || Box::new(Gutter(Rating::MARKS)),
        },
        Story {
            folder: "Components/Review",
            group: "Review marks",
            name: "File progress",
            tags: &["diff", "review", "layout"],
            make: || Box::new(FileList::new()),
        },
        Story {
            folder: "Components/Review",
            group: "Review marks",
            name: "Mark confirmation",
            tags: &["review", "feedback"],
            make: || Box::new(Confirmation::default()),
        },
    ]
}

#[derive(Default)]
struct Confirmation(marks::Marks);
impl StoryState for Confirmation {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.weak("Choose a rating to preview the two-second confirmation.");
        let now = ui.input(|i| i.time);
        if let Some(r) = marks::buttons(ui, Some(Rating::Clear)) {
            self.0.notice = Some((
                now,
                format!("{} {}  ·  main.rs  ·  Hunk 2", r.symbol(), r.label()),
            ));
        }
        let (area, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 180.), egui::Sense::hover());
        self.0.show_notice(ui, area, now);
    }
}

#[derive(Default)]
struct Ratings {
    files: Files,
    current: usize,
    width: Option<f32>,
}
impl StoryState for Ratings {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut changes = fixtures::changes();
        changes.truncate(1);
        changes[0].hunk_count = 4;
        let path = &changes[0].path;
        let pos = (0, self.current);
        if !ui.ctx().egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && let Some(action) = ui.ctx().input_mut(marks::take_shortcut)
        {
            let next = match action {
                Action::Advance(r) => {
                    self.files.edit(path, Target::Hunk(self.current), r);
                    self.files.next(&changes, pos, 4)
                }
                Action::Jump(r) => self.files.find(&changes, pos, 4, r),
                _ => {
                    self.files.preview(&changes, Some(pos), action);
                    None
                }
            };
            if let Some((_, h)) = next {
                self.current = h;
            }
        }
        let rating = self.files.rating(path, self.current);
        let label = if rating == Rating::Clear {
            "Unmarked"
        } else {
            rating.label()
        };
        let width = super::preview_width(ui, &mut self.width, label);
        ui.horizontal(|ui| {
            for h in 0..4 {
                let r = self.files.rating(path, h);
                if ui
                    .selectable_label(h == self.current, format!("Hunk {}  {}", h + 1, r.symbol()))
                    .clicked()
                {
                    self.current = h;
                }
            }
        });
        ui.add_space(6.);
        ui.allocate_ui(egui::vec2(width, 24.), |ui| {
            if let Some(r) = marks::buttons(ui, Some(self.files.rating(path, self.current))) {
                self.files
                    .preview(&changes, Some((0, self.current)), Action::Toggle(r));
            }
        });
        ui.add_space(8.);
        ui.weak(
            "Space, Q and X mark and advance. Backspace clears. Shift+Q and Shift+X revisit flags.",
        );
    }
}

struct Gutter([Rating; 3]);
impl StoryState for Gutter {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Hover over a marker to change its rating. Choose it again to clear.");
        ui.add_space(12.);
        let (rail, _) = ui.allocate_exact_size(egui::vec2(20., 108.), egui::Sense::hover());
        let anchors = [0., 36., 72.].map(|y| rail.left_top() + egui::vec2(10., y + 18.));
        for (rating, p) in self.0.iter().zip(anchors) {
            if *rating == Rating::Clear {
                ui.painter().circle_stroke(
                    p,
                    7.5,
                    egui::Stroke::new(1., ui.visuals().weak_text_color()),
                );
            } else {
                rating.paint_marker(ui.painter(), p, 7.5);
            }
            ui.painter().text(
                p + egui::vec2(85., 0.),
                egui::Align2::LEFT_CENTER,
                if *rating == Rating::Clear {
                    "Unmarked"
                } else {
                    rating.label()
                },
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
        }
        marks::gutter_actions(
            ui,
            rail,
            &[(0, anchors[0]), (1, anchors[1]), (2, anchors[2])],
            "preview",
            |a| {
                if let Action::Hunk(i, r) = a {
                    self.0[i] = self.0[i].toggle(r);
                }
            },
        );
    }
}

struct FileList {
    files: Files,
    changes: Vec<ChangedFile>,
    selected: usize,
    width: Option<f32>,
    last: String,
}
impl FileList {
    fn new() -> Self {
        let mut changes = fixtures::changes();
        let mut files = Files::default();
        changes[0].hunk_count = 4;
        changes[1].hunk_count = 2;
        files.mark(&changes[0].path, 0);
        files.edit(&changes[0].path, Target::Hunk(1), Rating::Question);
        files.edit(&changes[1].path, Target::Hunk(0), Rating::Bad);
        files.edit(&changes[1].path, Target::Hunk(1), Rating::Question);
        files.mark(&changes[2].path, 0);
        Self {
            files,
            changes,
            selected: 0,
            width: Some(320.),
            last: "none".into(),
        }
    }
}
impl StoryState for FileList {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        ui.label("Right-click a file to rate all its hunks. Hover for counts and the full path.");
        ui.add_space(8.);
        ui.allocate_ui(egui::vec2(width, ui.available_height()), |ui| {
            let comments = std::collections::HashMap::from([(self.changes[0].path.clone(), 2)]);
            match sidebar::show_change_rows(
                ui,
                "progress",
                Some(&self.files),
                &self.changes,
                Some(&self.changes[self.selected].path),
                Some(&comments),
                |_| {},
            ) {
                Some(sidebar::Choice::Open(i, _)) => {
                    self.selected = i;
                    self.last.clone_from(&self.changes[i].path);
                }
                Some(sidebar::Choice::Mark(a)) => {
                    self.files.preview(&self.changes, None, a);
                    self.last = format!("{a:?}");
                }
                None => {}
            }
        });
    }
}
