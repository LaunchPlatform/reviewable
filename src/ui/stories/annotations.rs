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
            name: "Cache walkthrough",
            make: || Box::new(Example::new(Format::Walkthrough)),
        },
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
                let conversation = example.conversations.entry(REVIEW).or_default();
                conversation.model = MODELS[1];
                conversation.draft = "What if the file changes?".into();
                conversation.apply(Action::Ask, REVIEW);
                Box::new(example)
            },
        },
    ]
}

enum Format {
    Walkthrough,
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
    diagrams: diagrams::Views,
    target: Target,
    conversations: std::collections::HashMap<Target, Conversation>,
    original: Thread,
    github: Thread,
    gitlab: Thread,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Side {
    Deleted,
    Added,
}

impl Side {
    fn color(self, ui: &Ui) -> Color32 {
        match self {
            Self::Deleted => red(ui),
            Self::Added => green(ui),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct Target {
    side: Side,
    line: u8,
}

const REVIEW: Target = Target {
    side: Side::Added,
    line: 43,
};

struct Conversation {
    model: &'static str,
    turns: Vec<Turn>,
    draft: String,
}

#[derive(Clone, Copy)]
enum Action {
    Rephrase,
    Ask,
}

impl Example {
    fn new(format: Format) -> Self {
        Self {
            format,
            dismissed: false,
            split: false,
            diagrams: diagrams::Views::default(),
            target: REVIEW,
            conversations: std::collections::HashMap::new(),
            original: Thread::default(),
            github: Thread::default(),
            gitlab: Thread::default(),
        }
    }
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            model: MODELS[0],
            turns: Vec::new(),
            draft: String::new(),
        }
    }
}

impl Conversation {
    fn apply(&mut self, action: Action, target: Target) {
        match action {
            Action::Rephrase => self.turns.push(Turn {
                question: "Explain it another way.".into(),
                model: self.model,
                answer: match target.side {
                    Side::Deleted => "It’s like taking the only copy of a book off a shelf. The next reader will find the shelf empty.",
                    Side::Added => "Imagine a folder of solved problems. If you find this problem, photocopy the solution and leave the original in place. Otherwise, solve it and file a copy for next time.",
                },
            }),
            Action::Ask => self.turns.push(Turn {
                question: std::mem::take(&mut self.draft),
                model: self.model,
                answer: match target.side {
                    Side::Deleted => "The original removes the entry even if the file stays the same. A second lookup has to parse it again.",
                    Side::Added => "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match. Reverting the edit can reuse the original entry.",
                },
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

fn icon_label(ui: &Ui, name: &str, label: &str, color: Color32) -> egui::WidgetText {
    if let Some((glyph, font)) = kit::phosphor_icon(name) {
        let mut job = kit::icon_label(ui, glyph, font, color, label);
        for section in &mut job.sections {
            section.format.color = color;
        }
        job.into()
    } else {
        RichText::new(label).color(color).into()
    }
}

impl Thread {
    fn show(&mut self, ui: &mut Ui, author: &str, anchor: &str, comment: &str) {
        ui.push_id(author, |ui| {
            card(ui).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                ui.horizontal(|ui| {
                    let logo = if author.starts_with("GitHub") {
                        "github-logo"
                    } else {
                        "gitlab-logo"
                    };
                    ui.label(icon_label(
                        ui,
                        logo,
                        author,
                        ui.visuals().strong_text_color(),
                    ));
                    ui.label(anchor);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (icon, label) = if self.resolved {
                            ("arrow-counter-clockwise", "Reopen")
                        } else {
                            ("check-circle", "Resolve")
                        };
                        if ui
                            .button(icon_label(
                                ui,
                                icon,
                                label,
                                ui.visuals().strong_text_color(),
                            ))
                            .clicked()
                        {
                            self.resolved = !self.resolved;
                        }
                        if self.resolved {
                            ui.colored_label(green(ui), "Resolved");
                        }
                    });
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
                .desired_width((ui.available_width() - 100.).max(60.)),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ready = !draft.trim().is_empty();
        let button = egui::Button::new(icon_label(
            ui,
            "paper-plane-tilt",
            "Submit",
            ui.visuals().extreme_bg_color,
        ))
        .min_size(vec2(92., 30.))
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
                    if self.split && !matches!(self.format, Format::Upstream) {
                        ui.label("Click a changed line to explain it");
                    } else {
                        ui.label("Local preview");
                    }
                    if self.dismissed && ui.button("Restore annotation").clicked() {
                        self.dismissed = false;
                    }
                });
                ui.separator();
                let upstream = matches!(self.format, Format::Upstream);
                if self.split {
                    ui.columns(2, |cols| {
                        cols[0].colored_label(red(&cols[0]), "− Original · Deleted");
                        cols[1].colored_label(green(&cols[1]), "+ Review · Added");
                    });
                }
                let start = if matches!(self.format, Format::Brief) {
                    43
                } else {
                    42
                };
                for (number, code) in SOURCE {
                    let active = !self.dismissed && (start..=43).contains(&number);
                    if self.split {
                        self.split_row(ui, number, code);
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
    fn split_row(&mut self, ui: &mut Ui, number: u8, code: &str) {
        let before = match number {
            42 => "    if let Some(t) = self.remove(&id) {",
            43 => "        return t;",
            _ => code,
        };
        let explainable = before != code && !matches!(self.format, Format::Upstream);
        ui.columns(2, |cols| {
            for (col, (side, text)) in cols
                .iter_mut()
                .zip([(Side::Deleted, before), (Side::Added, code)])
            {
                let target = Target { side, line: number };
                let color = side.color(col);
                let row = code_line(col, number, text, (before != code).then_some(color));
                if explainable {
                    let response = col
                        .interact(row, col.scope_id().with(target), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(match side {
                            Side::Deleted => "Explain deleted line",
                            Side::Added => "Explain added line",
                        });
                    if response.clicked() {
                        self.target = target;
                        self.dismissed = false;
                    }
                    if response.hovered() || (!self.dismissed && target == self.target) {
                        col.painter().rect_stroke(
                            row,
                            3,
                            Stroke::new(1.5, color),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        });
    }

    fn show_threads(&mut self, ui: &mut Ui, number: u8, start: u8) {
        let upstream = matches!(self.format, Format::Upstream);
        if upstream && self.split && number == 42 {
            self.original.show(ui, "GitHub · @mina", "Original · Line 42", "Does removing the entry mean every second lookup has to parse the same file again?");
        }
        let target = if self.split { self.target } else { REVIEW };
        if number == target.line && !self.dismissed {
            if upstream {
                self.github.show(
                    ui,
                    "GitHub · @lee",
                    "Review · Line 43",
                    "Is this a deep copy? Please check what Tree::clone costs on large files.",
                );
            } else {
                ui.push_id(target, |ui| self.annotation(ui, target, start));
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

fn code_line(ui: &mut Ui, number: u8, code: &str, highlight: Option<Color32>) -> egui::Rect {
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
    row
}

impl Example {
    fn annotation(&mut self, ui: &mut Ui, target: Target, start: u8) {
        let conversation = self.conversations.entry(target).or_default();
        let color = if self.split {
            target.side.color(ui)
        } else {
            accent(ui)
        };
        let frame = card(ui).stroke(Stroke::new(1., color.gamma_multiply(0.65)));
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.horizontal(|ui| {
                let anchor = if self.split {
                    let side = match target.side {
                        Side::Deleted => "− Deleted",
                        Side::Added => "+ Added",
                    };
                    format!("{side} · Line {}", target.line)
                } else if start == 43 {
                    "Line 43".into()
                } else {
                    "Lines 42–43".into()
                };
                ui.colored_label(color, RichText::new(anchor).strong());
                let model = icon_label(ui, "sparkle", MODELS[0], ui.visuals().text_color());
                ui.label(model).on_hover_text("Explanation model");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if kit::icon_button(ui, "x", "Dismiss annotation").clicked() {
                        self.dismissed = true;
                    }
                });
            });
            match (target.side, target.line) {
                (Side::Deleted, 42) => {
                    ui.label("remove takes the tree out of the cache. A second lookup for this ID will miss even if the file hasn’t changed.");
                }
                (Side::Deleted, _) => {
                    ui.label("The old lookup removed the tree, so this return moves it straight to the caller. There’s no tree left in the cache.");
                }
                (Side::Added, 42) => {
                    ui.label("get borrows the tree instead of removing it. The same cache entry can serve the next lookup.");
                }
                (Side::Added, _) => explanation(ui, &self.format, &mut self.diagrams),
            }
            conversation.show(ui, target);
        });
    }
}

impl Conversation {
    fn show(&mut self, ui: &mut Ui, target: Target) {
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(icon_label(
                        ui,
                        "arrows-clockwise",
                        "Explain another way",
                        ui.visuals().strong_text_color(),
                    ))
                    .clicked()
                {
                    self.apply(Action::Rephrase, target);
                }
            });
        });
        if composer(ui, &mut self.draft, "Ask a follow-up about this code…") {
            self.apply(Action::Ask, target);
        }
    }
}

fn explanation(ui: &mut Ui, format: &Format, views: &mut diagrams::Views) {
    match format {
        Format::Walkthrough => {
            ui.label(
                RichText::new("Why the second lookup is faster")
                    .size(19.)
                    .strong(),
            );
            ui.label("Line 42 looks up the file by its content ID. If the cache already holds a tree, line 43 returns a clone and skips the parser.");
            views.flow(ui);
            ui.label("On a miss, execution continues at line 45. The loader parses the file once, saves a clone on line 46 and returns the original tree.");
            views.sequence(ui);
            ui.label("The next request for the same ID takes the shorter path. A file edit produces a different ID and starts a fresh lookup.");
        }
        Format::Sequence => {
            ui.label("A miss on line 42 sends the loader to the parser. Follow the solid requests and dashed replies to see which copy stays in the cache.");
            views.sequence(ui);
            ui.label(
                "The caller gets the original tree. The cache keeps the clone for later requests.",
            );
        }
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
            ui.label("A lookup by content ID decides whether the loader needs to parse the file.");
            views.flow(ui);
            ui.label(
                "A hit returns immediately on line 43. Only a miss reaches the parser on line 45.",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Example, Format, MODELS, REVIEW};

    #[test]
    fn split_line_clicks_keep_drafts_on_their_own_side() {
        use super::{Side, StoryState, Target};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut story = Example::new(Format::Brief);
        story.split = true;
        let click = |story: &mut Example, text: &str| {
            let mut pos = egui::Pos2::ZERO;
            for step in 0..5 {
                let events = match step {
                    2 => vec![egui::Event::PointerMoved(pos)],
                    3 | 4 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: step == 3,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    _ => vec![],
                };
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(680., 740.),
                    )),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| story.ui(ui));
                out.textures_delta.clear();
                if step == 1 {
                    pos = out
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(t) if t.galley.text().trim() == text => {
                                Some(t.pos + t.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .expect("visible changed line");
                }
            }
        };
        story.conversations.entry(REVIEW).or_default().draft = "How expensive is clone?".into();
        click(&mut story, "return t;");
        let deleted = Target {
            side: Side::Deleted,
            line: 43,
        };
        assert_eq!(story.target, deleted);
        assert!(
            story.conversations[&deleted].draft.is_empty(),
            "original draft must be separate"
        );
        click(&mut story, "if let Some(t) = self.remove(&id) {");
        assert_eq!(
            story.target,
            Target {
                side: Side::Deleted,
                line: 42
            }
        );
        click(&mut story, "if let Some(t) = self.get(&id) {");
        assert_eq!(
            story.target,
            Target {
                side: Side::Added,
                line: 42
            }
        );
        click(&mut story, "return t.clone();");
        assert_eq!(story.target, REVIEW);
        assert_eq!(
            story.conversations[&REVIEW].draft,
            "How expensive is clone?"
        );
    }

    #[test]
    fn switching_models_keeps_earlier_attribution() {
        let mut example = super::Conversation {
            draft: "What if the file changes?".into(),
            model: MODELS[1],
            ..Default::default()
        };
        example.apply(Action::Ask, REVIEW);
        example.model = MODELS[2];
        example.apply(Action::Rephrase, REVIEW);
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
