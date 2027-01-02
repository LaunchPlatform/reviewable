//! Inline AI explanations. All content, including replies, is local to Storybook.

use super::{Story, StoryState};
use crate::ui::DiffMode;
use crate::ui::kit::{
    self, AnnotationKind, HoverActions, Readiness, accent, action_label, primary,
};
use egui::{Align2, Color32, FontId, RichText, Stroke, Ui, vec2};

mod diagrams;
mod review;
pub(super) mod tool_dock;

use crate::ui::inline_annotations::thread::{
    self, Anchor, Collapsed, annotation_question, composer, green, red,
};

use crate::ui::ai::models::ModelRegistry;

const EXPLANATION_MODEL: &str = "Example Local";
const FOLLOW_UP_MODEL: &str = "Example Fast";
const ALTERNATE_MODEL: &str = "Example Large";
const QUESTION: &str = "Why clone the tree here?";
const GROUP: &str = "Code annotations";

struct Question {
    models: ModelRegistry,
    selected: usize,
    draft: String,
    sent: String,
}

impl StoryState for Question {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let (_, send) =
            annotation_question(ui, &mut self.draft, "Ask a question…", |ui, ready| {
                crate::ui::ai::model_actions(ui, &mut self.selected, ready, &self.models)
            });
        if send {
            self.sent = std::mem::take(&mut self.draft);
        }
        if !self.sent.is_empty() {
            ui.label(format!("Simulated request · {}", self.sent));
        }
    }
}

struct Identity;

impl StoryState for Identity {
    fn ui(&mut self, ui: &mut Ui) {
        for (kind, text) in [
            (
                AnnotationKind::Ai,
                "A cache hit returns the existing tree without parsing the file again.",
            ),
            (
                AnnotationKind::Review,
                "Can the caller reuse the tree after an edit?",
            ),
        ] {
            kind.show(ui, |ui| {
                kind.heading(ui, kind.label());
                ui.label(text);
            });
        }
    }
}

struct Suggestion;
impl StoryState for Suggestion {
    fn ui(&mut self, ui: &mut egui::Ui) {
        crate::ui::ai::annotations::example(ui, |ui| {
            let line = code_line(ui, 8, "let old = cache.take();", None);
            (line, at_code_start(ui))
        });
    }
}

pub(super) fn stories() -> Vec<Story> {
    [inline_examples(), diff_and_diagrams()].concat()
}

const MARKDOWN_REVIEW: &str = "```markdown
### Code Review

#### Overview
The `Markdown` struct stores the parsed review.

#### Suggestions
1. **Parsing**: Handle empty input.
2. **Rendering**: Keep inline code distinct from prose.

#### Additional notes
- Add a test for nested lists.
- Check narrow windows.
```";

fn inline_examples() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Review",
            tags: &["ai", "markdown"],
            group: GROUP,
            name: "Markdown review",
            make: || super::mermaid::ai_reply(MARKDOWN_REVIEW),
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "cli", "effort", "picker"],
            group: GROUP,
            name: "Model and effort",
            make: || {
                let mut models = ModelRegistry::default();
                let selected =
                    models.register_cli_model(reviewable_ai::CliProvider::Codex, "gpt-6.3-astra");
                let fast =
                    models.register_cli_model(reviewable_ai::CliProvider::Codex, "example-fast");
                models.efforts.insert(
                    fast,
                    reviewable_ai::connection::ReasoningEfforts {
                        levels: vec!["low".into(), "high".into()],
                        default: None,
                    },
                );
                models.efforts.insert(
                    selected,
                    reviewable_ai::connection::ReasoningEfforts {
                        levels: vec!["low".into(), "medium".into(), "high".into()],
                        default: Some("medium".into()),
                    },
                );
                Box::new(Question {
                    models,
                    selected,
                    draft: "Why does this return None?".into(),
                    sent: String::new(),
                })
            },
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "comments", "revision"],
            group: GROUP,
            name: "Ask AI question",
            make: || {
                let (models, selected) = ModelRegistry::example();
                Box::new(Question {
                    models,
                    selected,
                    draft: "Why does this return None?".into(),
                    sent: String::new(),
                })
            },
        },
        Story {
            folder: "Components/Review",
            tags: &["ai", "comments", "theme"],
            group: GROUP,
            name: "Annotation identity",
            make: || Box::new(Identity),
        },
        Story {
            group: GROUP,
            folder: "Components/Review",
            tags: &["ai", "comments"],
            name: "Proposed local note",
            make: || Box::new(Suggestion),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "AI annotation and review comment",
            make: || Box::new(Example::new(Format::Combined)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Focused annotation",
            make: || {
                let mut story = Example::new(Format::Brief);
                story.conversations.entry(AFTER_LINE).or_default().mode = Mode::Focus;
                Box::new(story)
            },
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Collapsed annotation",
            make: || {
                let mut story = Example::new(Format::Article);
                story.conversations.entry(AFTER_LINE).or_default().collapsed = true;
                Box::new(story)
            },
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Pending AI reply",
            make: || Box::new(Example::new(Format::Pending)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Single-line explanation",
            make: || Box::new(Example::new(Format::Brief)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Inline article",
            make: || Box::new(Example::new(Format::Article)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments"],
            group: GROUP,
            name: "Follow-up conversation",
            make: || Box::new(Example::follow_up()),
        },
    ]
}

fn diff_and_diagrams() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diff"],
            group: "Diff annotations",
            name: "Annotated added line",
            make: || Box::new(Example::new(Format::Diff(&[AFTER_LINE]))),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diff"],
            group: "Diff annotations",
            name: "Annotated deleted line",
            make: || Box::new(Example::new(Format::Diff(&[BEFORE_LINE]))),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diff"],
            group: "Diff annotations",
            name: "Both sides annotated",
            make: || Box::new(Example::new(Format::Diff(&[BEFORE_LINE, AFTER_LINE]))),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diff"],
            group: "Diff annotations",
            name: "Upstream comments",
            make: || Box::new(Example::new(Format::Upstream)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diff"],
            group: "Diff annotations",
            name: "Pending GitHub review",
            make: || Box::new(Example::pending_review()),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diagrams"],
            group: "Annotation diagrams",
            name: "Cache walkthrough",
            make: || Box::new(Example::new(Format::Walkthrough)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diagrams"],
            group: "Annotation diagrams",
            name: "Cache lookup diagram",
            make: || Box::new(Example::new(Format::Diagram)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diagrams"],
            group: "Annotation diagrams",
            name: "Mermaid sequence",
            make: || Box::new(Example::new(Format::Sequence)),
        },
        Story {
            folder: "Integrations/Review",
            tags: &["comments", "diagrams"],
            group: "Annotation diagrams",
            name: "Mermaid source",
            make: || {
                let mut story = Example::new(Format::Sequence);
                story.diagrams = diagrams::Views::source_example();
                Box::new(story)
            },
        },
    ]
}

enum Format {
    Diff(&'static [AnnotationLocation]),
    Walkthrough,
    Brief,
    Pending,
    Diagram,
    Article,
    Sequence,
    Upstream,
    Combined,
}

struct Turn {
    question: String,
    model: &'static str,
    answer: &'static str,
}

struct Example {
    format: Format,
    input: Option<crate::shell::InlineDraft>,
    focus_input: bool,
    view: View,
    diagrams: diagrams::Views,
    conversations: std::collections::HashMap<AnnotationLocation, Conversation>,
    review: review::ReviewExample,
}

use crate::diff::SourceSide;

fn side_color(side: SourceSide, ui: &Ui) -> Color32 {
    match side {
        SourceSide::Before => red(ui),
        SourceSide::After => green(ui),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct AnnotationLocation {
    side: SourceSide,
    line: u8,
}

const AFTER_LINE: AnnotationLocation = AnnotationLocation {
    side: SourceSide::After,
    line: 43,
};

const BEFORE_LINE: AnnotationLocation = AnnotationLocation {
    side: SourceSide::Before,
    line: 43,
};

#[derive(Clone, Copy, PartialEq)]
enum AnnotationSource {
    Ai,
    GitHub,
    GitLab,
}

#[derive(Default)]
struct View {
    split: bool,
    reveal: Option<(u8, AnnotationLocation)>,
    highlight_start: u8,
    highlighted: Option<AnnotationLocation>,
}

impl View {
    fn provider(ui: &mut Ui, source: AnnotationSource) {
        match source {
            AnnotationSource::Ai => thread::provider(ui, AnnotationKind::Ai, "Annotation by"),
            AnnotationSource::GitHub => thread::provider(ui, AnnotationKind::Review, "Review by"),
            AnnotationSource::GitLab => {
                AnnotationKind::Review.heading(ui, "GitLab");
                ui.label("Review by");
            }
        }
    }

    fn line_label(&mut self, ui: &mut Ui, target: AnnotationLocation, start: u8) {
        let number = target.line;
        let anchor = match (target.side, number) {
            (SourceSide::Before, 42 | 43) => Anchor::Deleted,
            (SourceSide::After, 42 | 43) => Anchor::Added,
            (SourceSide::Before, _) => Anchor::Before,
            (SourceSide::After, _) => Anchor::After,
        };
        if anchor.link(ui, u32::from(start), u32::from(number)) {
            self.reveal = Some((start, target));
        }
    }

    fn highlights(&self, target: AnnotationLocation) -> bool {
        self.highlighted.is_some_and(|end| {
            target.side == end.side && (self.highlight_start..=end.line).contains(&target.line)
        })
    }

    fn mark_row(
        &self,
        ui: &Ui,
        row: egui::Rect,
        target: AnnotationLocation,
        jump: Option<AnnotationLocation>,
    ) {
        if self.highlights(target) {
            if jump == self.highlighted && target.line == self.highlight_start {
                ui.scroll_to_rect(row, None);
            }
            ui.painter().rect_stroke(
                row,
                3,
                Stroke::new(2., side_color(target.side, ui)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Read,
    PointerFocus,
    Focus,
    Editing,
}

struct Conversation {
    created: jiff::Timestamp,
    mode: Mode,
    dismissed: bool,
    collapsed: bool,
    focus_reply: bool,
    model: &'static str,
    turns: Vec<Turn>,
    draft: String,
}

impl Example {
    fn pending_review() -> Self {
        Self {
            review: review::ReviewExample::pending_example(),
            ..Self::new(Format::Upstream)
        }
    }

    fn follow_up() -> Self {
        let mut example = Self::new(Format::Brief);
        let conversation = example.conversations.entry(AFTER_LINE).or_default();
        conversation.model = FOLLOW_UP_MODEL;
        conversation.draft = "What if the file changes?".into();
        conversation.ask(AFTER_LINE);
        example
    }

    fn new(format: Format) -> Self {
        Self {
            focus_input: false,
            input: None,
            format,
            view: View::default(),
            diagrams: diagrams::Views::default(),
            conversations: std::collections::HashMap::new(),
            review: review::ReviewExample::default(),
        }
    }
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            created: jiff::Timestamp::now() - std::time::Duration::from_secs(7200),
            mode: Mode::Read,
            dismissed: false,
            collapsed: false,
            focus_reply: false,
            model: EXPLANATION_MODEL,
            turns: Vec::new(),
            draft: String::new(),
        }
    }
}

impl Conversation {
    fn ask(&mut self, target: AnnotationLocation) {
        self.turns.push(Turn {
            question: std::mem::take(&mut self.draft),
            model: self.model,
            answer: match target.side {
                SourceSide::Before => "The Before version removes the entry even if the file stays the same. A second lookup has to parse it again.",
                SourceSide::After => "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match. Reverting the edit can reuse the original entry.",
            },
        });
    }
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
                self.toolbar(ui);
                let upstream = matches!(self.format, Format::Upstream);
                if upstream {
                    self.review.toolbar(ui, &mut self.view);
                }
                if self.view.split {
                    ui.columns(2, |cols| {
                        cols[0].colored_label(red(&cols[0]), "− Before");
                        cols[1].colored_label(green(&cols[1]), "+ After");
                    });
                }
                let targets: &[AnnotationLocation] = match self.format {
                    Format::Diff(targets) => targets,
                    Format::Upstream => &[],
                    _ => &[AFTER_LINE],
                };
                let start = match self.format {
                    Format::Pending | Format::Brief | Format::Diff(_) => 43,
                    _ => 42,
                };
                for (line, code) in SOURCE {
                    let added = AnnotationLocation {
                        side: SourceSide::After,
                        line,
                    };
                    if self.view.split {
                        self.split_row(ui, line, code, jump);
                    } else {
                        let active = if upstream {
                            matches!(line, 43 | 46)
                        } else {
                            targets.contains(&AFTER_LINE)
                                && (start..=43).contains(&line)
                                && !self
                                    .conversations
                                    .get(&AFTER_LINE)
                                    .is_some_and(|c| c.dismissed)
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
                        for side in [SourceSide::Before, SourceSide::After] {
                            self.review.show_line(
                                ui,
                                AnnotationLocation { side, line },
                                &mut self.view,
                            );
                        }
                    }
                    if matches!(self.format, Format::Combined) && added == AFTER_LINE {
                        self.review.show_line(ui, AFTER_LINE, &mut self.view);
                    }
                    for &target in targets {
                        if target.line == line {
                            ui.scope_builder(at_code_start(ui).id_salt(target), |ui| {
                                self.annotation(ui, target, start);
                            });
                        }
                    }
                }
                if let Some((start, target)) = self.view.reveal {
                    self.view.highlight_start = start;
                    self.view.split |= target.side == SourceSide::Before;
                    self.view.highlighted = Some(target);
                    ui.ctx().request_repaint();
                }
            });
    }
}

impl Example {
    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.monospace("src/cache.rs");
            ui.separator();
            for mode in [DiffMode::Unified, DiffMode::Split] {
                let split = mode == DiffMode::Split;
                let label = mode.button_label(ui);
                if crate::ui::kit::choice::toggle(ui, (self.view.split == split).into(), label)
                    .clicked()
                {
                    self.view.split = split;
                    if !split {
                        self.view.highlighted = None;
                    }
                }
            }
            ui.label("Local preview");
            if matches!(self.format, Format::Combined)
                && self.input.is_none()
                && ui.button("New annotation").clicked()
            {
                let mut draft = crate::shell::InlineDraft::from_lines(
                    "src/cache.rs",
                    42,
                    AFTER_LINE.line.into(),
                    crate::diff::SourceSide::After,
                );
                if !crate::ui::ai::has_available_model(ui.ctx()) {
                    crate::ui::ai::select_fixture_model(ui.ctx());
                }
                draft.mode = crate::ui::inline_annotations::initial_mode(ui.ctx());
                draft.delivery = crate::shell::Delivery::Ready;
                self.input = Some(draft);
                self.focus_input = true;
            }
        });
        ui.separator();
    }

    fn split_row(&mut self, ui: &mut Ui, number: u8, code: &str, jump: Option<AnnotationLocation>) {
        split_code_line(ui, number, code, |col, row, target| {
            if matches!(self.format, Format::Upstream) {
                self.review.line(col, row, target);
            }
            self.view.mark_row(col, row, target, jump);
        });
    }
}

fn split_code_line(
    ui: &mut Ui,
    number: u8,
    code: &str,
    mut inspect: impl FnMut(&mut Ui, egui::Rect, AnnotationLocation),
) {
    let before = match number {
        42 => "    if let Some(t) = self.remove(&id) {",
        43 => "        return t;",
        _ => code,
    };
    ui.columns(2, |cols| {
        for (col, (side, text)) in cols
            .iter_mut()
            .zip([(SourceSide::Before, before), (SourceSide::After, code)])
        {
            let target = AnnotationLocation { side, line: number };
            let color = side_color(side, col);
            let row = code_line(col, number, text, (before != code).then_some(color));
            inspect(col, row, target);
        }
    });
}

pub(super) const SOURCE: [(u8, &str); 8] = [
    (41, "fn load(&mut self, id: Id) -> Tree {"),
    (42, "    if let Some(t) = self.get(&id) {"),
    (43, "        return t.clone();"),
    (44, "    }"),
    (45, "    let tree = parse(id);"),
    (46, "    self.insert(id, tree.clone());"),
    (47, "    tree"),
    (48, "}"),
];

const CODE_START: f32 = 28.;

fn at_code_start(ui: &Ui) -> egui::UiBuilder {
    let mut rect = ui.available_rect_before_wrap();
    rect.min.x += thread::annotation_inset(CODE_START);
    egui::UiBuilder::new().max_rect(rect)
}

pub(super) fn code_line(
    ui: &mut Ui,
    number: u8,
    code: &str,
    highlight: Option<Color32>,
) -> egui::Rect {
    let ink = ui.visuals().strong_text_color();
    let keyword = if ui.visuals().dark_mode {
        Color32::from_rgb(205, 167, 255)
    } else {
        Color32::from_rgb(123, 56, 155)
    };
    let mut line = egui::text::LayoutJob::default();
    line.wrap.max_width = ui.available_width() - CODE_START - 2.;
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
    painter.galley(row.left_top() + vec2(CODE_START, 2.), galley, ink);
    row
}

impl Example {
    fn annotation(&mut self, ui: &mut Ui, target: AnnotationLocation, start: u8) {
        if let Some(draft) = &mut self.input {
            let action = crate::ui::inline_annotations::draft_kind(draft.mode).show(ui, |ui| {
                crate::ui::inline_annotations::composer(
                    ui,
                    draft,
                    &mut self.focus_input,
                    &mut None,
                    crate::ui::inline_annotations::RangeStatus::Inline,
                    crate::ui::inline_annotations::Posting::PendingOrImmediate,
                )
            });
            if action.inner.is_some() {
                self.input = None;
            }
        }
        let conversation = self.conversations.entry(target).or_default();
        if conversation.dismissed {
            return;
        }
        let mut reply = None;
        crate::ui::ai::widgets::style(ui);
        let block = AnnotationKind::Ai.show(ui, |ui| {
            let actions = HoverActions::for_card(ui);
            conversation.header(ui, actions, |ui| {
                ui.label(thread::model_label(ui, EXPLANATION_MODEL)).on_hover_text("Explanation model");
            });
            Collapsed(conversation.collapsed).show_body(ui, |ui| {
                let question = match target.side {
                    SourceSide::Before => "Why can the old lookup return the tree directly?",
                    SourceSide::After => QUESTION,
                };
                crate::ui::ai::widgets::user_question(ui, question);
                match target.side {
                    SourceSide::Before => thread::body_text(ui, "The old lookup removed the tree, so this return moves it straight to the caller. There’s no tree left in the cache."),
                    SourceSide::After => explanation(ui, &self.format, &mut self.diagrams),
                }
                conversation.show_turns(ui);
                reply = thread::ai_footer(ui, actions, Some(conversation.created), |ui| conversation.reply(ui, actions), |ui| self.view.line_label(ui, target, start));
                conversation.show_editor(ui, target);
            });
        });
        if let Some(button) = reply
            && conversation.mode != Mode::Editing
        {
            let clicked =
                block.response.contains_pointer() && ui.input(|i| i.pointer.primary_clicked());
            if clicked {
                button.request_focus();
                conversation.mode = Mode::PointerFocus;
            } else if conversation.mode == Mode::PointerFocus && !block.response.contains_pointer()
            {
                button.surrender_focus();
                conversation.mode = Mode::Read;
            } else if conversation.mode == Mode::Focus {
                button.request_focus();
                conversation.mode = Mode::Read;
            }
            if button.has_focus() {
                ui.painter().rect_stroke(
                    block.response.rect,
                    5,
                    Stroke::new(2., AnnotationKind::Ai.color(ui)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

impl Conversation {
    fn header(&mut self, ui: &mut Ui, actions: HoverActions, model: impl FnOnce(&mut Ui)) {
        ui.horizontal_wrapped(|ui| {
            ui.set_row_height(24.);
            View::provider(ui, AnnotationSource::Ai);
            model(ui);
            thread::header_tools(ui, |ui| {
                if crate::ui::ai::widgets::ai_actions(
                    ui,
                    actions,
                    &mut self.collapsed,
                    &mut self.dismissed,
                    &self.draft,
                ) {
                    self.mode = Mode::Editing;
                    self.focus_reply = true;
                }
            });
        });
    }

    fn reply(&mut self, ui: &mut Ui, actions: HoverActions) -> Option<egui::Response> {
        let label = thread::ReplyButton::for_thread(
            (self.mode == Mode::Editing).then_some(self.draft.as_str()),
            &self.draft,
        );
        let (button, activated) = crate::ui::ai::widgets::ai_reply(ui, actions, label);
        if activated {
            self.mode = if self.mode != Mode::Editing {
                self.focus_reply = true;
                Mode::Editing
            } else if button.clicked_by(egui::PointerButton::Primary) {
                Mode::Read
            } else {
                Mode::Focus
            };
        } else if self.mode != Mode::Editing && !self.collapsed {
            return Some(button);
        }
        None
    }

    fn ai_input(&mut self, ui: &mut Ui, hint: &str) -> (egui::Response, bool) {
        annotation_question(ui, &mut self.draft, hint, |ui, ready| {
            let mut models = ModelRegistry::default();
            let options = [EXPLANATION_MODEL, FOLLOW_UP_MODEL, ALTERNATE_MODEL].map(|name| {
                (
                    models.register_cli_model(reviewable_ai::CliProvider::Codex, name),
                    name,
                )
            });
            let mut selected = options
                .iter()
                .find(|(_, name)| *name == self.model)
                .map_or(0, |(id, _)| *id);
            let send = crate::ui::ai::model_actions(ui, &mut selected, ready, &models);
            if let Some((_, name)) = options.into_iter().find(|(id, _)| *id == selected) {
                self.model = name;
            }
            send
        })
    }

    fn show_turns(&self, ui: &mut Ui) {
        let mut prior_model = EXPLANATION_MODEL;
        for turn in &self.turns {
            ui.separator();
            crate::ui::ai::widgets::user_question(ui, &turn.question);
            if turn.model != prior_model {
                ui.colored_label(green(ui), turn.model);
            }
            prior_model = turn.model;
            thread::body_text(ui, turn.answer);
        }
    }

    fn show_editor(&mut self, ui: &mut Ui, target: AnnotationLocation) {
        Collapsed(self.mode != Mode::Editing).show_body(ui, |ui| {
            let (edit, send) = self.ai_input(ui, "Ask a follow-up about this code…");
            if std::mem::take(&mut self.focus_reply) {
                edit.request_focus();
                crate::ui::ai::widgets::reveal_reply(ui);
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
        });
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
            thread::body_text(
                ui,
                "The next request for the same ID takes the shorter path. A file edit produces a different ID and starts a fresh lookup.",
            );
        }
        Format::Sequence => {
            ui.label("A miss on line 42 sends the loader to the parser. Follow the solid requests and dashed replies to see which copy stays in the cache.");
            views.sequence(ui);
            thread::body_text(
                ui,
                "The caller gets the original tree. The cache keeps the clone for later requests.",
            );
        }
        Format::Pending => {
            crate::ui::ai::widgets::pending_reply(ui);
        }
        Format::Upstream => {}
        Format::Brief | Format::Combined | Format::Diff(_) => {
            thread::body_text(ui, RichText::new("Cloning gives the caller its own tree while keeping the cached tree available for the next lookup.").strong());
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
            thread::body_text(
                ui,
                "Look at the Clone implementation before changing the return type. Returning a reference would tie the caller’s use of the tree to a borrow of the cache.",
            );
        }
        Format::Diagram => {
            ui.label(
                RichText::new("Two paths through the cache")
                    .size(18.0)
                    .strong(),
            );
            ui.label("A lookup by content ID decides whether the loader needs to parse the file.");
            views.flow(ui);
            thread::body_text(
                ui,
                "A hit returns immediately on line 43. Only a miss reaches the parser on line 45.",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AFTER_LINE, ALTERNATE_MODEL, EXPLANATION_MODEL, Example, FOLLOW_UP_MODEL, Format};

    pub(super) fn icon(name: &str) -> String {
        crate::ui::kit::phosphor_icon(name).unwrap().0.to_string()
    }

    pub(super) fn click(story: &mut impl super::StoryState, text: &str) {
        click_after_hover(story, text, text);
    }

    pub(super) fn click_after_hover(story: &mut impl super::StoryState, hover: &str, text: &str) {
        click_in(&egui::Context::default(), story, hover, text);
    }

    #[test]
    fn review_and_ai_text_aligns_with_unindented_code() {
        use super::StoryState;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut story = Example::new(Format::Combined);
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(1400.);
            story.ui(ui);
        });
        let code = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("fn load") => Some(t.pos.x),
                _ => None,
            })
            .expect("first code column");
        let accents: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, stroke }
                    if (stroke.width - 2.).abs() < 0.1
                        && (points[0].x - points[1].x).abs() < 0.1
                        && points[0].distance(points[1]) > 40. =>
                {
                    Some(points[0].x)
                }
                _ => None,
            })
            .collect();
        let bodies: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t)
                    if t.galley.text().starts_with("Is this a deep copy")
                        || t.galley.text().starts_with("Cloning gives") =>
                {
                    Some(t.pos.x)
                }
                _ => None,
            })
            .collect();
        out.drop_without_applying_deltas();
        assert_eq!(bodies, [code, code]);
        assert_eq!(accents.len(), 2);
        assert!(accents.iter().all(|x| *x < code && *x > 0.));
    }

    #[test]
    fn pinned_ai_note_uses_the_reading_column() {
        use super::StoryState;
        let ctx = egui::Context::default();
        let mut story = super::Suggestion;
        click_in(&ctx, &mut story, "Show inline", "Show inline");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(1400.);
            story.ui(ui);
        });
        out.textures_delta.clear();
        let start = |label: &str| {
            out.shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with(label) => Some(t.pos.x),
                    _ => None,
                })
                .expect("code, pinned note and revision control")
        };
        let code = start("let old");
        assert_eq!(start("cache.take()"), code);
        assert!(start("Revise this note") >= code);
    }

    pub(super) fn click_in(
        ctx: &egui::Context,
        story: &mut impl super::StoryState,
        hover: &str,
        text: &str,
    ) {
        crate::ui::kit::install_fonts(ctx);
        let mut pos = egui::Pos2::ZERO;
        for step in 0..7 {
            let events = match step {
                2 | 4 => vec![egui::Event::PointerMoved(pos)],
                5 | 6 => vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: step == 5,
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
            if step == 1 && hover != text && hover != "Ask AI" {
                assert!(
                    !out.shapes.iter().any(|s| matches!(&s.shape,
                        egui::Shape::Text(t) if t.galley.text().trim().ends_with(text))),
                    "{text} should be hidden until hover"
                );
            }
            if step == 1 || step == 3 {
                let text = if step == 1 { hover } else { text };
                pos = out
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().trim().ends_with(text) => {
                            // Wrapped rows include the space occupied by preceding widgets.
                            Some(
                                t.pos
                                    + t.galley.rows[0]
                                        .rect_without_leading_space()
                                        .center()
                                        .to_vec2(),
                            )
                        }
                        _ => None,
                    })
                    .expect("visible control or code line");
            }
        }
    }

    #[test]
    fn annotation_and_editor_move_following_code_through_intermediate_positions() {
        use super::{Mode, StoryState};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut story = Example::new(Format::Brief);
        let mut position = |collapsed, mode| {
            let conversation = story.conversations.entry(AFTER_LINE).or_default();
            conversation.collapsed = collapsed;
            conversation.mode = mode;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| story.ui(ui));
            out.textures_delta.clear();
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "44" => Some(t.pos.y),
                    _ => None,
                })
                .expect("next code line")
        };
        let mut from = position(false, Mode::Read);
        for (collapsed, mode, grows) in [
            (true, Mode::Read, false),
            (false, Mode::Read, true),
            (false, Mode::Editing, true),
            (false, Mode::Read, false),
        ] {
            let mid = position(collapsed, mode);
            let mut end = mid;
            for _ in 0..20 {
                end = position(collapsed, mode);
            }
            assert!(
                if grows {
                    from < mid && mid < end
                } else {
                    from > mid && mid > end
                },
                "collapsed={collapsed}, mode={mode:?}: {from} -> {mid} -> {end}"
            );
            from = end;
        }
    }

    #[test]
    fn reply_is_opt_in_and_close_keeps_the_draft() {
        let mut story = Example::new(Format::Brief);
        click_after_hover(&mut story, EXPLANATION_MODEL, &icon("arrow-bend-up-left"));
        let chat = story.conversations.get_mut(&AFTER_LINE).unwrap();
        assert_eq!(chat.mode, super::Mode::Editing);
        chat.draft = "What changes?".into();
        click_after_hover(&mut story, EXPLANATION_MODEL, &icon("x-circle"));
        click_after_hover(&mut story, EXPLANATION_MODEL, &icon("arrow-bend-up-left"));
        assert_eq!(story.conversations[&AFTER_LINE].draft, "What changes?");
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
        assert_eq!(story.conversations[&AFTER_LINE].mode, Mode::Read);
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
        let click_card = |story: &mut Example| {
            for pressed in [true, false] {
                frame(
                    story,
                    vec![Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        };
        click_card(&mut story);
        frame(&mut story, vec![Event::PointerGone]);
        for _ in 0..15 {
            frame(&mut story, vec![]);
        }
        let idle = frame(&mut story, vec![]);
        assert!(!idle.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == icon("arrow-bend-up-left"))), "a pointer click must not pin Reply after leaving");
        frame(&mut story, vec![Event::PointerMoved(pos)]);
        click_card(&mut story);
        let focused = frame(&mut story, vec![]);
        assert!(focused.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.width >= 2. && r.rect.width() > 600.)));
        frame(&mut story, vec![key(Key::Tab)]);
        assert_eq!(story.conversations[&AFTER_LINE].mode, Mode::Editing);
        frame(&mut story, vec![Event::Text("Why?".into())]);
        frame(&mut story, vec![key(Key::Escape)]);
        frame(&mut story, vec![]);
        let chat = &story.conversations[&AFTER_LINE];
        assert_eq!(chat.mode, Mode::Read);
        assert_eq!(chat.draft, "Why?");
        assert!(chat.turns.is_empty());
    }

    #[test]
    fn collapse_keeps_draft_and_model() {
        let mut story = Example::new(Format::Brief);
        let chat = story.conversations.entry(AFTER_LINE).or_default();
        chat.draft = "First line\nSecond line".into();
        chat.model = ALTERNATE_MODEL;
        let icon = |name| super::kit::phosphor_icon(name).unwrap().0.to_string();
        click_after_hover(&mut story, EXPLANATION_MODEL, &icon("caret-down"));
        assert!(
            story.conversations[&AFTER_LINE].collapsed,
            "header collapses"
        );
        assert!(
            !story.conversations[&AFTER_LINE].dismissed,
            "collapse keeps the header"
        );
        click_after_hover(&mut story, EXPLANATION_MODEL, &icon("caret-right"));
        let chat = &story.conversations[&AFTER_LINE];
        assert!(!chat.collapsed, "header expands");
        assert_eq!(chat.draft, "First line\nSecond line");
        assert_eq!(chat.model, ALTERNATE_MODEL);
    }

    #[test]
    fn deleted_link_reveals_the_original_without_changing_threads() {
        use super::BEFORE_LINE;
        let mut story = Example::new(Format::Diff(&[BEFORE_LINE, AFTER_LINE]));
        story.conversations.entry(AFTER_LINE).or_default().draft = "How expensive is clone?".into();
        click_after_hover(&mut story, EXPLANATION_MODEL, "Deleted line 43");
        assert!(story.view.split, "deleted link opens split view");
        assert_eq!(story.view.highlighted, Some(BEFORE_LINE));
        assert!(
            story.conversations[&BEFORE_LINE].draft.is_empty(),
            "draft belongs to added side"
        );
        click(&mut story, "Unified");
        assert!(!story.view.split, "unified hides the original code");
        assert_eq!(
            story.conversations[&AFTER_LINE].draft,
            "How expensive is clone?"
        );
        click_after_hover(&mut story, EXPLANATION_MODEL, "Deleted line 43");
        assert_eq!(story.view.highlighted, Some(BEFORE_LINE));
    }

    #[test]
    fn added_links_highlight_the_after_side_in_the_current_view() {
        for format in [Format::Diff(&[AFTER_LINE]), Format::Upstream] {
            let byline = if matches!(format, Format::Upstream) {
                "@octocat"
            } else {
                EXPLANATION_MODEL
            };
            let mut story = Example::new(format);
            click_after_hover(&mut story, byline, "Added line 43");
            assert_eq!(story.view.highlighted, Some(AFTER_LINE));
            assert!(!story.view.split);
            click(&mut story, "Split");
            story.view.highlighted = None;
            click_after_hover(&mut story, byline, "Added line 43");
            assert_eq!(story.view.highlighted, Some(AFTER_LINE));
            assert!(story.view.split);
        }
    }

    #[test]
    fn added_range_highlights_only_the_linked_review_lines() {
        let mut story = Example::new(Format::Article);
        click_after_hover(&mut story, EXPLANATION_MODEL, "Added lines 42–43");
        for line in 41..=44 {
            assert_eq!(
                story
                    .view
                    .highlights(super::AnnotationLocation { line, ..AFTER_LINE }),
                (42..=43).contains(&line)
            );
        }
        assert!(!story.view.highlights(super::BEFORE_LINE));
    }

    #[test]
    fn source_clicks_leave_the_fixed_annotation_set_alone() {
        use super::BEFORE_LINE;
        for targets in [
            &[AFTER_LINE][..],
            &[BEFORE_LINE],
            &[BEFORE_LINE, AFTER_LINE],
        ] {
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
            model: FOLLOW_UP_MODEL,
            ..Default::default()
        };
        example.ask(AFTER_LINE);
        example.model = ALTERNATE_MODEL;
        example.draft = "What about reverting?".into();
        example.ask(AFTER_LINE);
        assert_eq!(example.turns[0].model, FOLLOW_UP_MODEL);
        assert_eq!(example.turns[1].model, ALTERNATE_MODEL);
        assert_eq!(example.turns[0].question, "What if the file changes?");
        assert!(example.draft.is_empty(), "sending should clear the field");
    }

    #[test]
    fn annotation_identity_follows_the_author_across_diff_sides() {
        use super::{BEFORE_LINE, StoryState};

        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            ctx.set_theme(theme);
            let markers = |format, icon: &str| {
                let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string();
                let mut story = Example::new(format);
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| story.ui(ui));
                out.textures_delta.clear();
                out.shapes
                    .iter()
                    .filter_map(|shape| {
                        let egui::Shape::Text(text) = &shape.shape else {
                            return None;
                        };
                        let label = text.galley.text();
                        assert!(!label.ends_with("AI") && !label.ends_with("GitHub"));
                        if label != glyph {
                            return None;
                        }
                        let border = out
                            .shapes
                            .iter()
                            .rev()
                            .find_map(|s| match &s.shape {
                                egui::Shape::LineSegment { points, stroke }
                                    if points[0].y <= text.pos.y
                                        && points[1].y >= text.pos.y
                                        && (points[0].x - points[1].x).abs() < 0.1 =>
                                {
                                    Some(stroke.color)
                                }
                                _ => None,
                            })
                            .expect("annotation card");
                        Some((
                            label.chars().next().unwrap(),
                            text.galley.job.sections[0].format.color,
                            border,
                        ))
                    })
                    .collect::<Vec<_>>()
            };
            let ai = markers(Format::Diff(&[BEFORE_LINE, AFTER_LINE]), "sparkle");
            let review = markers(Format::Combined, "github-logo");
            assert_eq!(ai.len(), 2);
            assert_eq!(review.len(), 1);
            assert_eq!(ai[0], ai[1], "the deleted side must keep its AI identity");
            assert_ne!(ai[0].0, review[0].0, "distinguish authors without color");
            assert_ne!(ai[0].1, review[0].1, "distinct header colors");
            assert_ne!(ai[0].2, review[0].2, "distinct gutter accents");
        }
    }

    #[test]
    fn article_keeps_its_left_edge_across_width_modes() {
        use super::StoryState;
        use crate::settings::AnnotationWidth::{Full, Reading};
        for (width, annotation_width, visuals, right) in [
            (960., Reading, egui::Visuals::light(), 815.0..820.0),
            (960., Full, egui::Visuals::dark(), 950.0..961.0),
            (520., Reading, egui::Visuals::dark(), 510.0..521.0),
        ] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            ctx.set_visuals(visuals.clone());
            let settings = crate::settings::UserSettings {
                annotation_width,
                ..Default::default()
            };
            crate::ui::appearance::install_code_metrics(
                &ctx,
                crate::ui::appearance::CodeMetrics::from_settings(&settings, &[]),
            );
            let mut example = Example::new(Format::Article);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 780.),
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
                    egui::Shape::Rect(r)
                        if r.rect.contains(body) && r.fill == visuals.faint_bg_color =>
                    {
                        Some(r)
                    }
                    _ => None,
                })
                .expect("article background");
            assert!(
                right.contains(&card.rect.right()),
                "unexpected article gutters: {:?}",
                card.rect
            );
            let actual = body.x - card.rect.left();
            assert!(
                (8.0..16.0).contains(&actual),
                "unexpected article inset {actual} at {width}"
            );
            out.drop_without_applying_deltas();
        }
    }
}
