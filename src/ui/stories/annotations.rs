//! Inline agent explanations. All content, including replies, is local to Storybook.

use super::{Story, StoryState};
use crate::ui::kit;
use egui::{Align, Align2, Color32, FontId, Frame, Layout, RichText, Stroke, Ui, vec2};

mod diagrams;
mod review;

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
            name: "Ask agent",
            make: || Box::new(Example::new(Format::Input(Intent::Ask))),
        },
        Story {
            group: GROUP,
            name: "Review comment",
            make: || Box::new(Example::new(Format::Input(Intent::Comment))),
        },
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
            name: "Annotated added line",
            make: || Box::new(Example::new(Format::Diff(&[REVIEW]))),
        },
        Story {
            group: GROUP,
            name: "Annotated deleted line",
            make: || Box::new(Example::new(Format::Diff(&[DELETED]))),
        },
        Story {
            group: GROUP,
            name: "Both sides annotated",
            make: || Box::new(Example::new(Format::Diff(&[DELETED, REVIEW]))),
        },
        Story {
            group: GROUP,
            name: "Upstream comments",
            make: || Box::new(Example::new(Format::Upstream)),
        },
        Story {
            group: GROUP,
            name: "Pending review",
            make: || {
                let mut story = Example::new(Format::Upstream);
                story.review = review::Review::pending_example();
                Box::new(story)
            },
        },
        Story {
            group: GROUP,
            name: "Focused annotation",
            make: || {
                let mut story = Example::new(Format::Brief);
                story.conversations.entry(REVIEW).or_default().mode = Mode::Focus;
                Box::new(story)
            },
        },
        Story {
            group: GROUP,
            name: "Collapsed annotation",
            make: || {
                let mut story = Example::new(Format::Article);
                story.conversations.entry(REVIEW).or_default().collapsed = true;
                Box::new(story)
            },
        },
        Story {
            group: GROUP,
            name: "Mermaid source",
            make: || {
                let mut story = Example::new(Format::Sequence);
                story.diagrams = diagrams::Views::source_example();
                Box::new(story)
            },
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
            make: || Box::new(Example::follow_up()),
        },
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Ask,
    Comment,
}

enum Format {
    Input(Intent),
    Diff(&'static [Target]),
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
    view: View,
    diagrams: diagrams::Views,
    conversations: std::collections::HashMap<Target, Conversation>,
    review: review::Review,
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

const DELETED: Target = Target {
    side: Side::Deleted,
    line: 43,
};

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Agent,
    GitHub,
    GitLab,
}

#[derive(Default)]
struct View {
    split: bool,
    reveal: Option<(u8, Target)>,
    highlight_start: u8,
    highlighted: Option<Target>,
}

impl View {
    fn header(&mut self, ui: &mut Ui, source: Source, target: Target, start: u8) {
        let (icon, name, kind) = match source {
            Source::Agent => ("sparkle", "Agent", "Annotation"),
            Source::GitHub => ("github-logo", "GitHub", "Review"),
            Source::GitLab => ("gitlab-logo", "GitLab", "Review"),
        };
        ui.label(icon_label(ui, icon, name, ui.visuals().strong_text_color()));
        ui.label(kind);
        self.line_label(ui, target, start);
    }

    fn line_label(&mut self, ui: &mut Ui, target: Target, start: u8) {
        let number = target.line;
        let (label, color) = match (target.side, number) {
            (Side::Deleted, 42 | 43) => (format!("Deleted line {number}"), red(ui)),
            (Side::Added, 42 | 43) if start < number => {
                (format!("Added lines {start}–{number}"), green(ui))
            }
            (Side::Added, 42 | 43) => (format!("Added line {number}"), green(ui)),
            (Side::Deleted, _) => (format!("Original line {number}"), accent(ui)),
            (Side::Added, _) => (format!("Line {number}"), accent(ui)),
        };
        let label = RichText::new(label).color(color).strong();
        let hint = match target.side {
            Side::Deleted => "Show original line in Split",
            Side::Added if start < number => "Highlight added lines",
            Side::Added => "Highlight review line",
        };
        if ui.link(label).on_hover_text(hint).clicked() {
            self.reveal = Some((start, target));
        }
    }

    fn highlights(&self, target: Target) -> bool {
        self.highlighted.is_some_and(|end| {
            target.side == end.side && (self.highlight_start..=end.line).contains(&target.line)
        })
    }

    fn mark_row(&self, ui: &Ui, row: egui::Rect, target: Target, jump: Option<Target>) {
        if self.highlights(target) {
            if jump == self.highlighted && target.line == self.highlight_start {
                ui.scroll_to_rect(row, None);
            }
            ui.painter().rect_stroke(
                row,
                3,
                Stroke::new(2., target.side.color(ui)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Read,
    Focus,
    Editing,
}

struct Conversation {
    mode: Mode,
    dismissed: bool,
    collapsed: bool,
    model: &'static str,
    turns: Vec<Turn>,
    draft: String,
}

impl Example {
    fn follow_up() -> Self {
        let mut example = Self::new(Format::Brief);
        let conversation = example.conversations.entry(REVIEW).or_default();
        conversation.model = MODELS[1];
        conversation.draft = "What if the file changes?".into();
        conversation.ask(REVIEW);
        example
    }

    fn new(format: Format) -> Self {
        Self {
            format,
            view: View::default(),
            diagrams: diagrams::Views::default(),
            conversations: std::collections::HashMap::new(),
            review: review::Review::default(),
        }
    }
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            mode: Mode::Read,
            dismissed: false,
            collapsed: false,
            model: MODELS[0],
            turns: Vec::new(),
            draft: String::new(),
        }
    }
}

impl Conversation {
    fn ask(&mut self, target: Target) {
        self.turns.push(Turn {
            question: std::mem::take(&mut self.draft),
            model: self.model,
            answer: match target.side {
                Side::Deleted => "The original removes the entry even if the file stays the same. A second lookup has to parse it again.",
                Side::Added => "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match. Reverting the edit can reuse the original entry.",
            },
        });
    }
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

fn card(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().window_fill())
        .stroke(Stroke::new(1., accent(ui).gamma_multiply(0.55)))
        .corner_radius(5)
        .inner_margin(10)
}

fn collapse_button(ui: &mut Ui, collapsed: &mut bool) {
    let (icon, tip) = if *collapsed {
        ("caret-right", "Expand thread")
    } else {
        ("caret-down", "Collapse thread")
    };
    if kit::icon_button(ui, icon, tip).clicked() {
        *collapsed = !*collapsed;
    }
}

#[derive(Clone, Copy)]
enum Readiness {
    Empty,
    Ready,
}

fn primary(ui: &mut Ui, icon: &str, label: &str, ready: Readiness) -> bool {
    let button = egui::Button::new(icon_label(ui, icon, label, ui.visuals().extreme_bg_color))
        .min_size(vec2(84., 26.))
        .fill(accent(ui));
    ui.add_enabled(matches!(ready, Readiness::Ready), button)
        .clicked()
}

// Keep the model and actions inside the same border as the editable text.
fn composer<R>(
    ui: &mut Ui,
    draft: &mut String,
    hint: &str,
    actions: impl FnOnce(&mut Ui, Readiness) -> R,
) -> (egui::Response, R) {
    Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            let edit = ui.add(
                egui::TextEdit::multiline(draft)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );
            let ready = if draft.trim().is_empty() {
                Readiness::Empty
            } else {
                Readiness::Ready
            };
            (edit, ui.horizontal(|ui| actions(ui, ready)).inner)
        })
        .inner
}

impl StoryState for Example {
    fn ui(&mut self, ui: &mut Ui) {
        let jump = self.view.reveal.take().map(|(_, target)| target);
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
                    if ui
                        .selectable_value(&mut self.view.split, false, "Unified")
                        .clicked()
                    {
                        self.view.highlighted = None;
                    }
                    ui.selectable_value(&mut self.view.split, true, "Split");
                    ui.label("Local preview");
                });
                ui.separator();
                let upstream = matches!(self.format, Format::Upstream);
                if upstream {
                    self.review.toolbar(ui, &mut self.view);
                }
                if self.view.split {
                    ui.columns(2, |cols| {
                        cols[0].colored_label(red(&cols[0]), "− Original");
                        cols[1].colored_label(green(&cols[1]), "+ Review");
                    });
                }
                let targets: &[Target] = match self.format {
                    Format::Diff(targets) => targets,
                    Format::Upstream => &[],
                    _ => &[REVIEW],
                };
                let start = match self.format {
                    Format::Brief | Format::Diff(_) => 43,
                    _ => 42,
                };
                for (line, code) in SOURCE {
                    let added = Target {
                        side: Side::Added,
                        line,
                    };
                    if self.view.split {
                        self.split_row(ui, line, code, jump);
                    } else {
                        let active = if upstream {
                            matches!(line, 43 | 46)
                        } else {
                            targets.contains(&REVIEW)
                                && (start..=43).contains(&line)
                                && !self.conversations.get(&REVIEW).is_some_and(|c| c.dismissed)
                        };
                        let color = if line == 46 { accent(ui) } else { green(ui) };
                        let row = code_line(ui, line, code, active.then_some(color));
                        self.view.mark_row(ui, row, added, jump);
                        if upstream {
                            self.review.line(ui, row, added);
                        }
                    }
                    // The two revisions share a row in this fixture. Keep both threads
                    // anchored there even when the original source is hidden.
                    if upstream {
                        for side in [Side::Deleted, Side::Added] {
                            self.review
                                .show_line(ui, Target { side, line }, &mut self.view);
                        }
                    }
                    for &target in targets {
                        if target.line == line {
                            ui.push_id(target, |ui| self.annotation(ui, target, start));
                        }
                    }
                }
                if let Some((start, target)) = self.view.reveal {
                    self.view.highlight_start = start;
                    self.view.split |= target.side == Side::Deleted;
                    self.view.highlighted = Some(target);
                    ui.ctx().request_repaint();
                }
            });
    }
}

impl Example {
    fn split_row(&mut self, ui: &mut Ui, number: u8, code: &str, jump: Option<Target>) {
        let before = match number {
            42 => "    if let Some(t) = self.remove(&id) {",
            43 => "        return t;",
            _ => code,
        };
        ui.columns(2, |cols| {
            for (col, (side, text)) in cols
                .iter_mut()
                .zip([(Side::Deleted, before), (Side::Added, code)])
            {
                let target = Target { side, line: number };
                let color = side.color(col);
                let row = code_line(col, number, text, (before != code).then_some(color));
                if matches!(self.format, Format::Upstream) {
                    self.review.line(col, row, target);
                }
                self.view.mark_row(col, row, target, jump);
            }
        });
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
        let Format::Input(intent) = &mut self.format else {
            self.existing_annotation(ui, target, start);
            return;
        };
        card(ui).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    intent,
                    Intent::Ask,
                    icon_label(ui, "sparkle", "Ask agent", ui.visuals().strong_text_color()),
                );
                ui.selectable_value(
                    intent,
                    Intent::Comment,
                    icon_label(
                        ui,
                        "chat-circle",
                        "Review comment",
                        ui.visuals().strong_text_color(),
                    ),
                );
                ui.separator();
                self.view.line_label(ui, target, start);
            });
            // Preview the initial input only. Neither action sends anything.
            match intent {
                Intent::Ask => {
                    self.conversations.entry(target).or_default().agent_input(
                        ui,
                        "Ask about the selected lines…",
                        "Ask",
                    );
                }
                Intent::Comment => self.review.comment_input(ui, target),
            }
        });
    }

    fn existing_annotation(&mut self, ui: &mut Ui, target: Target, start: u8) {
        let conversation = self.conversations.entry(target).or_default();
        if conversation.dismissed {
            return;
        }
        let color = target.side.color(ui);
        let frame = card(ui).stroke(Stroke::new(1., color.gamma_multiply(0.65)));
        let previous = conversation.mode;
        let mut reply = None;
        let block = frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.horizontal(|ui| {
                self.view.header(ui, Source::Agent, target, start);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if kit::icon_button(ui, "x", "Dismiss annotation").clicked() {
                        conversation.dismissed = true;
                    }
                    collapse_button(ui, &mut conversation.collapsed);
                    if conversation.collapsed || conversation.dismissed {
                        conversation.mode = Mode::Read;
                    } else if previous == Mode::Editing {
                        if ui.button("Close reply").on_hover_text("Keep draft and return to reading (Esc)").clicked() {
                            conversation.mode = Mode::Focus;
                        }
                    } else {
                        let button = conversation.reply_button(ui);
                        if button.clicked() || (ui.memory(|m| m.had_focus_last_frame(button.id))
                            && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))) {
                            conversation.mode = Mode::Editing;
                        }
                        if button.has_focus() && ui.available_width() > 155. {
                            ui.small("Tab");
                        }
                        reply = Some(button);
                    }
                    if ui.available_width() > 115. {
                        ui.label(MODELS[0]).on_hover_text("Explanation model");
                    } else {
                        ui.label("…").on_hover_text(MODELS[0]);
                    }
                });
            });
            if conversation.collapsed { return; }
            match target.side {
                Side::Deleted => {
                    ui.label("The old lookup removed the tree, so this return moves it straight to the caller. There’s no tree left in the cache.");
                }
                Side::Added => explanation(ui, &self.format, &mut self.diagrams),
            }
            conversation.show(ui, target, previous);
        });
        if let Some(button) = reply
            && conversation.mode != Mode::Editing
        {
            let clicked =
                block.response.contains_pointer() && ui.input(|i| i.pointer.primary_clicked());
            if conversation.mode == Mode::Focus || clicked {
                button.request_focus();
                conversation.mode = Mode::Read;
            }
            if button.has_focus() {
                ui.painter().rect_stroke(
                    block.response.rect,
                    5,
                    Stroke::new(2., accent(ui)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

impl Conversation {
    fn agent_input(&mut self, ui: &mut Ui, hint: &str, submit: &str) -> (egui::Response, bool) {
        composer(ui, &mut self.draft, hint, |ui, ready| {
            egui::ComboBox::from_id_salt("reply-model")
                .selected_text(self.model)
                .width(136.0)
                .show_ui(ui, |ui| {
                    for model in MODELS {
                        ui.selectable_value(&mut self.model, model, model);
                    }
                })
                .response
                .on_hover_text("Agent model");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                primary(ui, "paper-plane-tilt", submit, ready)
            })
            .inner
        })
    }

    fn reply_button(&self, ui: &mut Ui) -> egui::Response {
        let label = if self.draft.is_empty() {
            "Reply"
        } else {
            "Resume draft"
        };
        let button = if ui.available_width() > 195. {
            ui.button(icon_label(ui, "chat-circle", label, accent(ui)))
        } else {
            kit::icon_button(ui, "chat-circle", label)
        };
        button.on_hover_text("Ask a follow-up (Tab when focused)")
    }

    fn show(&mut self, ui: &mut Ui, target: Target, previous: Mode) {
        for turn in &self.turns {
            ui.separator();
            ui.colored_label(accent(ui), format!("You    {}", turn.question));
            ui.colored_label(green(ui), turn.model);
            ui.label(turn.answer);
        }
        if self.mode != Mode::Editing {
            return;
        }
        let (edit, send) = self.agent_input(ui, "Ask a follow-up about this code…", "Submit");
        if previous != Mode::Editing {
            edit.request_focus();
            edit.scroll_to_me(None);
        }
        let escape = ui.memory(|m| m.had_focus_last_frame(edit.id))
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if send {
            self.ask(target);
        }
        if send || escape {
            self.mode = Mode::Focus;
            ui.ctx().request_repaint();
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
        Format::Input(_) | Format::Upstream => {}
        Format::Brief | Format::Diff(_) => {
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
    use super::{Example, Format, MODELS, REVIEW};

    pub(super) fn click(story: &mut Example, text: &str) {
        use super::StoryState;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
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
                        egui::Shape::Text(t) if t.galley.text().trim().ends_with(text) => {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .expect("visible control or code line");
            }
        }
    }

    #[test]
    fn reply_is_opt_in_and_close_keeps_the_draft() {
        let mut story = Example::new(Format::Brief);
        click(&mut story, "Reply");
        let chat = story.conversations.get_mut(&REVIEW).unwrap();
        assert_eq!(chat.mode, super::Mode::Editing);
        chat.draft = "What changes?".into();
        click(&mut story, "Close reply");
        click(&mut story, "Resume draft");
        assert_eq!(story.conversations[&REVIEW].draft, "What changes?");
    }

    #[test]
    fn focused_annotation_accepts_tab_and_escape_without_sending() {
        use super::{Mode, StoryState};
        use egui::{Event, Key};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut story = Example::new(Format::Brief);
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |story: &mut Example, events| {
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
            out.shapes
        };
        let initial = frame(&mut story, vec![]);
        assert_eq!(story.conversations[&REVIEW].mode, Mode::Read);
        let pos = initial
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Cloning gives") => {
                    Some(t.pos + egui::vec2(8., 5.))
                }
                _ => None,
            })
            .unwrap();
        frame(&mut story, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut story,
                vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        let focused = frame(&mut story, vec![]);
        assert!(focused.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.width >= 2. && r.rect.width() > 600.)));
        frame(&mut story, vec![key(Key::Tab)]);
        assert_eq!(story.conversations[&REVIEW].mode, Mode::Editing);
        frame(&mut story, vec![Event::Text("Why?".into())]);
        frame(&mut story, vec![key(Key::Escape)]);
        frame(&mut story, vec![]);
        let chat = &story.conversations[&REVIEW];
        assert_eq!(chat.mode, Mode::Read);
        assert_eq!(chat.draft, "Why?");
        assert!(chat.turns.is_empty());
    }

    #[test]
    fn collapse_keeps_draft_and_model() {
        let mut story = Example::new(Format::Brief);
        let chat = story.conversations.entry(REVIEW).or_default();
        chat.draft = "First line\nSecond line".into();
        chat.model = MODELS[2];
        let icon = |name| super::kit::phosphor_icon(name).unwrap().0.to_string();
        click(&mut story, &icon("caret-down"));
        assert!(story.conversations[&REVIEW].collapsed, "header collapses");
        assert!(
            !story.conversations[&REVIEW].dismissed,
            "collapse keeps the header"
        );
        click(&mut story, &icon("caret-right"));
        let chat = &story.conversations[&REVIEW];
        assert!(!chat.collapsed, "header expands");
        assert_eq!(chat.draft, "First line\nSecond line");
        assert_eq!(chat.model, MODELS[2]);
    }

    #[test]
    fn deleted_link_reveals_the_original_without_changing_threads() {
        use super::DELETED;
        let mut story = Example::new(Format::Diff(&[DELETED, REVIEW]));
        story.conversations.entry(REVIEW).or_default().draft = "How expensive is clone?".into();
        click(&mut story, "Deleted line 43");
        assert!(story.view.split, "deleted link opens split view");
        assert_eq!(story.view.highlighted, Some(DELETED));
        assert!(
            story.conversations[&DELETED].draft.is_empty(),
            "draft belongs to added side"
        );
        click(&mut story, "Unified");
        assert!(!story.view.split, "unified hides the original code");
        assert_eq!(
            story.conversations[&REVIEW].draft,
            "How expensive is clone?"
        );
        click(&mut story, "Deleted line 43");
        assert_eq!(story.view.highlighted, Some(DELETED));
    }

    #[test]
    fn added_links_highlight_the_review_side_in_the_current_view() {
        for format in [Format::Diff(&[REVIEW]), Format::Upstream] {
            let mut story = Example::new(format);
            click(&mut story, "Added line 43");
            assert_eq!(story.view.highlighted, Some(REVIEW));
            assert!(!story.view.split);
            click(&mut story, "Split");
            story.view.highlighted = None;
            click(&mut story, "Added line 43");
            assert_eq!(story.view.highlighted, Some(REVIEW));
            assert!(story.view.split);
        }
    }

    #[test]
    fn added_range_highlights_only_the_linked_review_lines() {
        let mut story = Example::new(Format::Article);
        click(&mut story, "Added lines 42–43");
        for line in 41..=44 {
            assert_eq!(
                story.view.highlights(super::Target { line, ..REVIEW }),
                (42..=43).contains(&line)
            );
        }
        assert!(!story.view.highlights(super::DELETED));
    }

    #[test]
    fn source_clicks_leave_the_fixed_annotation_set_alone() {
        use super::DELETED;
        for targets in [&[REVIEW][..], &[DELETED], &[DELETED, REVIEW]] {
            let mut story = Example::new(Format::Diff(targets));
            click(&mut story, "Split");
            click(&mut story, "return t;");
            click(&mut story, "return t.clone();");
            click(&mut story, "Unified");
            assert_eq!(story.conversations.len(), targets.len());
            for target in targets {
                assert!(
                    story.conversations.contains_key(target),
                    "missing {target:?}"
                );
            }
        }
    }

    #[test]
    fn switching_models_keeps_earlier_attribution() {
        let mut example = super::Conversation {
            draft: "What if the file changes?".into(),
            model: MODELS[1],
            ..Default::default()
        };
        example.ask(REVIEW);
        example.model = MODELS[2];
        example.draft = "What about reverting?".into();
        example.ask(REVIEW);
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
