//! Inline agent explanations. All content, including replies, is local to Storybook.

use super::{Story, StoryState};
use crate::ui::kit;
use egui::{Align, Align2, Color32, FontId, Frame, Layout, RichText, Stroke, Ui, vec2};

mod diagrams;

fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(143, 195, 255)
    } else {
        Color32::from_rgb(22, 85, 164)
    }
}

fn green(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(113, 221, 185)
    } else {
        Color32::from_rgb(11, 110, 83)
    }
}

fn red(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 160, 156)
    } else {
        Color32::from_rgb(168, 50, 54)
    }
}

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
            name: "Mermaid sequence",
            make: || Box::new(Example::new(Format::Sequence)),
        },
        Story {
            group: GROUP,
            name: "Split review",
            make: || {
                let mut story = Example::new(Format::Brief);
                story.split = true;
                Box::new(story)
            },
        },
        Story {
            group: GROUP,
            name: "Upstream comments",
            make: || Box::new(Example::new(Format::Upstream)),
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
    Sequence,
    Upstream,
}

struct Turn {
    question: String,
    model: &'static str,
    answer: &'static str,
}

struct Example {
    format: Format,
    dismissed: bool,
    split: bool,
    show_source: bool,
    original: Thread,
    github: Thread,
    gitlab: Thread,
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
            split: false,
            show_source: false,
            original: Thread::default(),
            github: Thread::default(),
            gitlab: Thread::default(),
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

#[derive(Default)]
struct Thread {
    draft: String,
    replies: Vec<String>,
    resolved: bool,
}

impl Thread {
    fn show(&mut self, ui: &mut Ui, author: &str, anchor: &str, comment: &str) {
        ui.push_id(author, |ui| {
            card(ui).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(green(ui), RichText::new(author).strong());
                    ui.label(anchor);
                    if self.resolved {
                        ui.strong("Resolved");
                    }
                    if ui
                        .button(if self.resolved { "Reopen" } else { "Resolve" })
                        .clicked()
                    {
                        self.resolved = !self.resolved;
                    }
                });
                if self.resolved {
                    return;
                }
                ui.label(comment);
                for reply in &self.replies {
                    ui.separator();
                    ui.colored_label(accent(ui), "You · Local reply");
                    ui.label(reply);
                }
                if composer(ui, &mut self.draft, "Reply to reviewer…") {
                    self.replies.push(std::mem::take(&mut self.draft));
                }
            });
        });
    }
}

fn card(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().window_fill())
        .stroke(Stroke::new(1., accent(ui).gamma_multiply(0.55)))
        .corner_radius(5)
        .inner_margin(10)
}

fn composer(ui: &mut Ui, draft: &mut String, hint: &str) -> bool {
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(draft)
                .hint_text(hint)
                .margin(7)
                .desired_width((ui.available_width() - 86.).max(60.)),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !draft.trim().is_empty();
        let button = egui::Button::new(
            RichText::new("Submit")
                .strong()
                .color(ui.visuals().extreme_bg_color),
        )
        .min_size(vec2(78., 30.))
        .fill(accent(ui));
        let click = ui
            .add(button)
            .on_hover_text("Submit locally in Storybook")
            .clicked();
        if click && !ready {
            edit.request_focus();
        }
        ready && (click || enter)
    })
    .inner
}

impl StoryState for Example {
    fn ui(&mut self, ui: &mut Ui) {
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(370.));
                let normal = ui.visuals().text_color();
                let strong = ui.visuals().strong_text_color();
                ui.visuals_mut().weak_text_color = Some(normal);
                ui.visuals_mut().widgets.noninteractive.fg_stroke.color =
                    normal.lerp_to_gamma(strong, 0.45);
                ui.style_mut()
                    .text_styles
                    .insert(egui::TextStyle::Body, FontId::proportional(14.));
                ui.horizontal_wrapped(|ui| {
                    ui.monospace("src/cache.rs");
                    ui.separator();
                    ui.selectable_value(&mut self.split, false, "Unified");
                    ui.selectable_value(&mut self.split, true, "Split");
                    ui.label("Local preview");
                    if self.dismissed && ui.button("Restore annotation").clicked() {
                        self.dismissed = false;
                    }
                });
                ui.separator();
                if self.split {
                    ui.columns(2, |cols| {
                        cols[0].colored_label(red(&cols[0]), "Original");
                        cols[1].colored_label(green(&cols[1]), "Review");
                    });
                }
                let upstream = matches!(self.format, Format::Upstream);
                let start = if matches!(self.format, Format::Brief) {
                    43
                } else {
                    42
                };
                for (number, code) in SOURCE {
                    let active = !self.dismissed && (start..=43).contains(&number);
                    if self.split {
                        let before = match number {
                            42 => "    if let Some(t) = self.remove(&id) {",
                            43 => "        return t;",
                            _ => code,
                        };
                        let (removed, added) = (red(ui), green(ui));
                        ui.columns(2, |cols| {
                            code_line(
                                &mut cols[0],
                                number,
                                before,
                                (before != code).then_some(removed),
                            );
                            code_line(
                                &mut cols[1],
                                number,
                                code,
                                (before != code).then_some(added),
                            );
                        });
                    } else {
                        let highlight = if upstream {
                            matches!(number, 43 | 46)
                        } else {
                            active
                        };
                        code_line(ui, number, code, highlight.then(|| accent(ui)));
                    }
                    self.show_threads(ui, number, start);
                }
            });
    }
}

impl Example {
    fn show_threads(&mut self, ui: &mut Ui, number: u8, start: u8) {
        let upstream = matches!(self.format, Format::Upstream);
        if self.split && number == 42 {
            self.original.show(ui, "GitHub · @mina", "Original · Line 42", "Does removing the entry mean every second lookup has to parse the same file again?");
        }
        if number == 43 && !self.dismissed {
            if upstream {
                self.github.show(
                    ui,
                    "GitHub · @lee",
                    "Review · Line 43",
                    "Is this a deep copy? Please check what Tree::clone costs on large files.",
                );
            } else if let Some(action) = self.annotation(ui, start) {
                self.apply(action);
            }
        }
        if upstream && number == 46 {
            self.gitlab.show(
                ui,
                "GitLab · @sam",
                "Review · Line 46",
                "Could we share the parsed tree instead of cloning it again on insert?",
            );
        }
    }
}

const SOURCE: [(u8, &str); 8] = [
    (41, "fn load(&mut self, id: Id) -> Tree {"),
    (42, "    if let Some(t) = self.get(&id) {"),
    (43, "        return t.clone();"),
    (44, "    }"),
    (45, "    let tree = parse(id);"),
    (46, "    self.insert(id, tree.clone());"),
    (47, "    tree"),
    (48, "}"),
];

fn code_line(ui: &mut Ui, number: u8, code: &str, highlight: Option<Color32>) {
    let ink = ui.visuals().strong_text_color();
    let keyword = if ui.visuals().dark_mode {
        Color32::from_rgb(205, 167, 255)
    } else {
        Color32::from_rgb(123, 56, 155)
    };
    let mut line = egui::text::LayoutJob::default();
    line.wrap.max_width = ui.available_width() - 30.;
    for word in code.split_inclusive(' ') {
        let color = match word.trim() {
            "return" | "fn" | "let" | "if" => keyword,
            "Id)" | "Tree" => green(ui),
            _ => ink,
        };
        line.append(
            word,
            0.,
            egui::TextFormat::simple(FontId::monospace(13.), color),
        );
    }
    let galley = ui.painter().layout_job(line);
    let (row, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), galley.size().y.max(17.) + 4.),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    if let Some(color) = highlight {
        painter.rect_filled(row, 3, color.gamma_multiply(0.13));
        painter.vline(row.left(), row.y_range(), Stroke::new(3.0, color));
    }
    painter.text(
        row.left_center() + vec2(6.0, 0.0),
        Align2::LEFT_CENTER,
        number.to_string(),
        FontId::monospace(12.0),
        highlight.unwrap_or(ui.visuals().text_color()),
    );
    painter.galley(row.left_top() + vec2(28., 2.), galley, ink);
}

impl Example {
    fn annotation(&mut self, ui: &mut Ui, start: u8) -> Option<Action> {
        let mut action = None;
        card(ui).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.horizontal(|ui| {
                let lines = if start == 43 {
                    "Line 43"
                } else {
                    "Lines 42–43"
                };
                ui.colored_label(
                    accent(ui),
                    if self.split {
                        format!("Review · {lines}")
                    } else {
                        lines.into()
                    },
                );
                ui.label(format!("Explained by {}", MODELS[0]));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if kit::icon_button(ui, "x", "Dismiss annotation").clicked() {
                        action = Some(Action::Dismiss);
                    }
                });
            });
            explanation(ui, &self.format, &mut self.show_source);
            for turn in &self.turns {
                ui.separator();
                ui.colored_label(accent(ui), format!("You    {}", turn.question));
                ui.colored_label(green(ui), turn.model);
                ui.label(turn.answer);
            }
            ui.separator();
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
            });
            if composer(ui, &mut self.draft, "Ask a follow-up about this code…") {
                action = Some(Action::Ask);
            }
        });
        action
    }
}

fn explanation(ui: &mut Ui, format: &Format, source: &mut bool) {
    match format {
        Format::Sequence => diagrams::sequence(ui, source),
        Format::Upstream => {}
        Format::Brief => {
            ui.colored_label(ui.visuals().strong_text_color(), "Cloning gives the caller its own tree while keeping the cached tree available for the next lookup.");
        }
        Format::Article => {
            ui.label(
                RichText::new("Why clone a tree we already have?")
                    .size(19.0)
                    .strong(),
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
                    .strong(),
            );
            diagrams::flow(ui);
            ui.label(
                "A hit returns immediately on line 43. Only a miss reaches the parser on line 45.",
            );
        }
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

    #[test]
    fn article_uses_the_active_theme_and_full_width() {
        use super::StoryState;
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            ctx.set_visuals(visuals.clone());
            let mut example = Example::new(Format::Article);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 780.),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| example.ui(ui));
            out.textures_delta.clear();
            let body = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with("The cache owns") => {
                        Some(t.pos)
                    }
                    _ => None,
                })
                .expect("article paragraph");
            let card = out
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.rect.contains(body) && r.fill.is_opaque() => Some(r),
                    _ => None,
                })
                .expect("opaque article background");
            assert_eq!(
                card.fill,
                visuals.window_fill(),
                "article must match the widget theme"
            );
            assert!(
                card.rect.left() < 10. && card.rect.right() > 950.,
                "unexpected article gutters: {:?}",
                card.rect
            );
            out.drop_without_applying_deltas();
        }
    }
}
