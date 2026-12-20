//! Inline agent explanations. All content, including replies, is local to Storybook.

use super::{Story, StoryState};
use crate::ui::kit;
use egui::{Align, Align2, Color32, FontId, Frame, Layout, RichText, Stroke, Ui, vec2};

const ACCENT: Color32 = Color32::from_rgb(154, 191, 255);
const MINT: Color32 = Color32::from_rgb(121, 217, 188);
const MUTED: Color32 = Color32::from_rgb(159, 170, 189);
const INK: Color32 = Color32::from_rgb(222, 229, 240);
const SURFACE: Color32 = Color32::from_rgb(23, 27, 35);
const MODELS: [&str; 3] = ["Claude Sonnet 4", "GPT-5", "Gemini 2.5 Pro"];
const GROUP: &str = "Code annotations";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Cache lookup diagram",
            make: || Box::new(Example::new(Format::Diagram)),
        },
        Story {
            group: GROUP,
            name: "Single-line explanation",
            make: || Box::new(Example::new(Format::Brief)),
        },
        Story {
            group: GROUP,
            name: "Inline article",
            make: || Box::new(Example::new(Format::Article)),
        },
        Story {
            group: GROUP,
            name: "Follow-up conversation",
            make: || {
                let mut example = Example::new(Format::Brief);
                example.model = MODELS[1];
                example.draft = "What if the file changes?".into();
                example.apply(Action::Ask);
                Box::new(example)
            },
        },
    ]
}

enum Format {
    Brief,
    Diagram,
    Article,
}

struct Turn {
    question: String,
    model: &'static str,
    answer: &'static str,
}

struct Example {
    format: Format,
    dismissed: bool,
    model: &'static str,
    turns: Vec<Turn>,
    draft: String,
}

#[derive(Clone, Copy)]
enum Action {
    Dismiss,
    Rephrase,
    Ask,
}

impl Example {
    fn new(format: Format) -> Self {
        Self {
            format,
            dismissed: false,
            model: MODELS[0],
            turns: Vec::new(),
            draft: String::new(),
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Dismiss => self.dismissed = true,
            Action::Rephrase => self.turns.push(Turn {
                question: "Explain it another way.".into(),
                model: self.model,
                answer: "Imagine a folder of solved problems. If you find this problem, photocopy the solution and leave the original in place. Otherwise, solve it and file a copy for next time.",
            }),
            Action::Ask => self.turns.push(Turn {
                question: std::mem::take(&mut self.draft),
                model: self.model,
                answer: "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match. Reverting the edit can reuse the original entry.",
            }),
        }
    }
}

impl StoryState for Example {
    fn ui(&mut self, ui: &mut Ui) {
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width().clamp(440.0, 820.0));
                Frame::new()
                    .fill(SURFACE)
                    .corner_radius(8)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.monospace("src / cache.rs");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if self.dismissed && ui.button("Restore annotation").clicked() {
                                    self.dismissed = false;
                                }
                                ui.label(RichText::new("Mock replies").small().color(MUTED));
                            });
                        });
                        ui.separator();
                        let start = if matches!(self.format, Format::Brief) {
                            43
                        } else {
                            42
                        };
                        for (number, code) in SOURCE {
                            let selected = !self.dismissed && (start..=43).contains(&number);
                            code_line(ui, number, code, selected.then_some(ACCENT));
                            if number == 43 && !self.dismissed {
                                ui.add_space(3.0);
                                if let Some(action) = self.annotation(ui, start) {
                                    self.apply(action);
                                }
                                ui.add_space(3.0);
                            }
                        }
                    });
            });
    }
}

const SOURCE: [(u8, &str); 8] = [
    (41, "fn load(&mut self, id: BlobId) -> Tree {"),
    (42, "    if let Some(tree) = self.cache.get(&id) {"),
    (43, "        return tree.clone();"),
    (44, "    }"),
    (45, "    let tree = parse(id);"),
    (46, "    self.cache.insert(id, tree.clone());"),
    (47, "    tree"),
    (48, "}"),
];

fn code_line(ui: &mut Ui, number: u8, code: &str, highlight: Option<Color32>) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), egui::Sense::hover());
    let painter = ui.painter();
    if let Some(color) = highlight {
        painter.rect_filled(row, 3, color.gamma_multiply(0.13));
        painter.vline(row.left(), row.y_range(), Stroke::new(3.0, color));
    }
    painter.text(
        row.left_center() + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        number.to_string(),
        FontId::monospace(12.0),
        highlight.unwrap_or(MUTED),
    );
    let mut line = egui::text::LayoutJob::default();
    for word in code.split_inclusive(' ') {
        let color = match word.trim() {
            "return" | "fn" | "let" | "if" => Color32::from_rgb(202, 163, 247),
            "BlobId)" | "Tree" => MINT,
            _ => INK,
        };
        line.append(
            word,
            0.0,
            egui::TextFormat::simple(FontId::monospace(13.0), color),
        );
    }
    let galley = painter.layout_job(line);
    let pos = row.left_center() + vec2(46.0, -galley.size().y * 0.5);
    painter.galley(pos, galley, INK);
}

impl Example {
    fn annotation(&mut self, ui: &mut Ui, start: u8) -> Option<Action> {
        let mut action = None;
        Frame::new()
            .outer_margin(egui::Margin {
                left: 36,
                ..Default::default()
            })
            .fill(Color32::from_rgb(33, 40, 53))
            .stroke(Stroke::new(1.0, Color32::from_rgb(66, 89, 124)))
            .corner_radius(8)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                ui.horizontal(|ui| {
                    let lines = if start == 43 {
                        "Line 43"
                    } else {
                        "Lines 42–43"
                    };
                    ui.colored_label(ACCENT, lines);
                    ui.label(RichText::new(format!("Explained by {}", MODELS[0])).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if kit::icon_button(ui, "x", "Dismiss annotation").clicked() {
                            action = Some(Action::Dismiss);
                        }
                    });
                });
                explanation(ui, &self.format);
                for turn in &self.turns {
                    ui.separator();
                    ui.colored_label(ACCENT, format!("You    {}", turn.question));
                    ui.colored_label(MINT, turn.model);
                    ui.label(turn.answer);
                }
                ui.separator();
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.draft)
                        .hint_text("Ask a follow-up, e.g. “What if the file changes?”")
                        .desired_width(f32::INFINITY)
                        .margin(8),
                );
                let enter =
                    edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("reply-model")
                        .selected_text(self.model)
                        .width(136.0)
                        .show_ui(ui, |ui| {
                            for model in MODELS {
                                ui.selectable_value(&mut self.model, model, model);
                            }
                        })
                        .response
                        .on_hover_text("Model for the next reply");
                    if ui.button("Explain another way").clicked() {
                        action = Some(Action::Rephrase);
                    }
                    let ready = !self.draft.trim().is_empty();
                    if ui
                        .add_enabled(
                            ready,
                            egui::Button::new("Ask").fill(Color32::from_rgb(49, 93, 164)),
                        )
                        .clicked()
                        || (ready && enter)
                    {
                        action = Some(Action::Ask);
                    }
                });
            });
        action
    }
}

fn explanation(ui: &mut Ui, format: &Format) {
    match format {
        Format::Brief => {
            ui.colored_label(INK, "Cloning gives the caller its own tree while keeping the cached tree available for the next lookup.");
        }
        Format::Article => {
            ui.label(
                RichText::new("Why clone a tree we already have?")
                    .size(19.0)
                    .color(INK),
            );
            ui.label("The cache owns each tree. A lookup only lends us a reference, but load promises to return an owned Tree. Cloning satisfies that promise without removing the entry.");
            ui.strong("The cost of a cache hit");
            ui.label("The early return skips parsing. It still pays for a clone, and the cost depends on how Tree stores its nodes. A shared handle can be cheap to clone. A deep copy grows with the tree.");
            ui.strong("What to check next");
            ui.label("Look at the Clone implementation before changing the return type. Returning a reference would tie the caller’s use of the tree to a borrow of the cache.");
        }
        Format::Diagram => {
            ui.label(
                RichText::new("Two paths through the cache")
                    .size(18.0)
                    .color(INK),
            );
            diagram(ui);
            ui.label(
                "A hit returns immediately on line 43. Only a miss reaches the parser on line 45.",
            );
        }
    }
}

fn diagram(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 116.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(area, 6, SURFACE);
    let lookup =
        egui::Rect::from_center_size(area.left_center() + vec2(65.0, 0.0), vec2(104.0, 34.0));
    let node = |rect: egui::Rect, color: Color32, label: &str| {
        painter.rect_filled(rect, 5, color.gamma_multiply(0.1));
        painter.rect_stroke(
            rect,
            5,
            Stroke::new(1.0, color.gamma_multiply(0.65)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(12.0),
            color,
        );
    };
    node(lookup, ACCENT, "cache.get");
    for (offset, color, branch, label) in [
        (-25.0, MINT, "Hit", "Return clone"),
        (
            25.0,
            Color32::from_rgb(246, 192, 122),
            "Miss",
            "Parse + store",
        ),
    ] {
        let target = egui::Rect::from_center_size(
            area.right_center() + vec2(-76.0, offset),
            vec2(126.0, 34.0),
        );
        let origin = lookup.right_center();
        let fork = origin + vec2(16.0, 0.0);
        let elbow = fork + vec2(0.0, offset);
        let end = target.left_center();
        let stroke = Stroke::new(1.5, color);
        painter.line_segment([origin, fork], Stroke::new(1.5, ACCENT));
        painter.line_segment([fork, elbow], stroke);
        painter.line_segment([elbow, end - vec2(12.0, 0.0)], stroke);
        painter.arrow(end - vec2(14.0, 0.0), vec2(14.0, 0.0), stroke);
        painter.text(
            elbow.lerp(end, 0.5) - vec2(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            branch,
            FontId::proportional(12.0),
            color,
        );
        node(target, color, label);
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Example, Format, MODELS};

    #[test]
    fn switching_models_keeps_earlier_attribution() {
        let mut example = Example::new(Format::Diagram);
        example.draft = "What if the file changes?".into();
        example.model = MODELS[1];
        example.apply(Action::Ask);
        example.model = MODELS[2];
        example.apply(Action::Rephrase);
        assert_eq!(example.turns[0].model, MODELS[1]);
        assert_eq!(example.turns[1].model, MODELS[2]);
        assert_eq!(example.turns[0].question, "What if the file changes?");
        assert!(example.draft.is_empty(), "sending should clear the field");
    }
}
