//! Context is a local interaction study. The story owns all chats and navigation.
use super::{
    AnnotationKind, Collapsed, Conversation, DiffMode, MODELS, Mode, REVIEW, SOURCE, Story,
    StoryState, View, accent, code_line, green,
};
use crate::ui::{call_path::CallPathView, fixtures};
use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Ui, vec2};

mod inspection;
use crate::ui::context::motion::Motion;
use crate::ui::context::widgets::{Chat, Sessions, Tab, Transcript, bubble};

pub(in crate::ui::stories) fn stories() -> Vec<Story> {
    let story = |name, make| Story {
        folder: "Integrations/Review",
        tags: &["navigation", "chat"],
        group: "Context",
        name,
        make,
    };
    vec![
        story("Reference filters", || {
            Box::new(Preview::new(Tab::References))
        }),
        story("Caller navigation", || Box::new(Preview::new(Tab::Paths))),
        story("Thinking", || Box::new(Thinking(2))),
        story("Linked chat", || Box::new(Preview::new(Tab::Chat(0)))),
        story("Dismissed annotation", || {
            let mut preview = Preview::new(Tab::Chat(0));
            preview.inline.dismissed = true;
            Box::new(preview)
        }),
        story("Long chat", || {
            let mut preview = Preview::new(Tab::Chat(0));
            for line in 1..=64 {
                preview.sessions.submit(Message {
                    question: format!("Would editing line {line} invalidate the cache?"),
                    model: MODELS[0],
                    inline: false,
                });
            }
            Box::new(preview)
        }),
        story("Expanded chat", || {
            let mut preview = Preview::new(Tab::Chat(0));
            preview.layout = Pane::Expanded;
            Box::new(preview)
        }),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Docked,
    Expanded,
    Hidden,
}

const THINKING: &str = "Check whether the cached tree is reused after this lookup.";

struct Thinking(usize);

fn activity(ui: &mut Ui, stage: usize) {
    use crate::ui::context::{Status, ToolCall, widgets::thinking};
    use std::sync::OnceLock;
    let calls = [
        OnceLock::from(ToolCall {
            name: "search_code",
            status: OnceLock::from("Result"),
        }),
        OnceLock::from(ToolCall {
            name: "read_source",
            status: if stage == 2 {
                OnceLock::new()
            } else {
                OnceLock::from("Result")
            },
        }),
    ];
    let details = if stage == 3 { THINKING } else { "" };
    thinking(
        ui,
        details,
        &calls[..stage.min(2)],
        if stage < 3 {
            Status::Pending
        } else {
            Status::Complete
        },
    );
}

impl StoryState for Thinking {
    fn ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["Waiting", "Searched", "Reading", "Answered"]
                .into_iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.0, i, label);
            }
        });
        ui.separator();
        activity(ui, self.0);
        if self.0 == 3 {
            ui.label(EXPLANATION);
        }
    }
}

const EXPLANATION: &str = "Cloning gives the caller its own tree while keeping the cached tree available for the next lookup.";
const ANSWER: &str =
    "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match.";

struct Message {
    question: String,
    model: &'static str,
    inline: bool,
}
struct Preview {
    transcript: Transcript,
    sessions: Sessions<Conversation, Message>,
    layout: Pane,
    inline: Conversation,
    view: View,
    inspection: inspection::Inspection,
    reveal_chat: bool,
    reveal_code: bool,
    restore: Option<(Motion, f32)>,
}
impl Preview {
    fn new(selected: Tab) -> Self {
        Self {
            transcript: Transcript::default(),
            sessions: Sessions {
                selected,
                active: Some(0),
                chats: vec![Chat::new("Cache lookup".into()), Chat::new("Parser".into())],
            },
            layout: Pane::Docked,
            inline: Conversation {
                mode: Mode::Editing,
                draft: "What if the file changes?".into(),
                ..Conversation::default()
            },
            view: View::default(),
            inspection: inspection::Inspection::new(),
            reveal_chat: false,
            reveal_code: false,
            restore: None,
        }
    }

    fn panel(&mut self, ui: &mut Ui) {
        use crate::ui::context::panel::ContextEvent;
        match self.sessions.header(
            ui,
            if self.layout == Pane::Expanded {
                crate::ui::context::panel::PanelExpansion::Expanded
            } else {
                crate::ui::context::panel::PanelExpansion::Normal
            },
        ) {
            Some(ContextEvent::Expand) => self.layout = Pane::Expanded,
            Some(ContextEvent::Restore) => self.layout = Pane::Docked,
            Some(ContextEvent::Hide) => self.layout = Pane::Hidden,
            _ => {}
        }
        match self.sessions.selected {
            Tab::Paths => self.inspection.paths(ui),
            Tab::References => self.inspection.references(ui),
            Tab::Chat(i) => {
                ui.horizontal_top(|ui| {
                    let width = ui.available_width().min(920.);
                    ui.add_space((ui.available_width() - width) * 0.5);
                    ui.allocate_ui_with_layout(
                        vec2(width, ui.available_height()),
                        Layout::top_down(Align::Min),
                        |ui| self.chat(ui, i),
                    );
                });
            }
        }
        if self.inspection.pending {
            self.layout = Pane::Docked;
            self.inspection.pending = false;
            ui.ctx().request_repaint();
        }
    }

    fn chat(&mut self, ui: &mut Ui, i: usize) {
        ui.push_id(("session", i), |ui| {
            egui::Panel::bottom("message")
                .resizable(false)
                .frame(Frame::NONE.inner_margin(6))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 20.;
                    let input = &mut self.sessions.chats[i].input;
                    if input.agent_input(ui, "Ask a follow-up…").1 {
                        let message = Message {
                            question: std::mem::take(&mut input.draft),
                            model: input.model,
                            inline: false,
                        };
                        self.sessions.submit(message);
                    }
                });
            let mut layout = std::mem::take(&mut self.transcript);
            layout.scroll(ui, |ui, transcript| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 20.;
                match i {
                    0 => {
                        self.reveal_code |=
                            bubble(ui, "Why clone the tree here?", Some("cache.rs:43"));
                        self.event(ui);
                    }
                    1 => {
                        bubble(ui, "When does the parser run?", None);
                        ui.label("A cache miss falls through to parse(id) on line 45.");
                    }
                    _ => {}
                }
                let chat = &self.sessions.chats[i];
                if i >= 2 && chat.messages.is_empty() {
                    ui.weak("Ask here or use the inline reply.");
                }
                transcript.show(ui, i, &chat.messages, None, |ui, index, message, _| {
                    ui.push_id(index, |ui| {
                        self.reveal_code |= bubble(
                            ui,
                            &message.question,
                            message.inline.then_some("cache.rs:43"),
                        );
                        ui.horizontal(|ui| {
                            ui.strong(message.model);
                            if message.inline
                                && ui.link(RichText::new("cache.rs:43").underline()).clicked()
                            {
                                self.reveal_code = true;
                            }
                        });
                        ui.label(ANSWER);
                    })
                    .response
                });
            });
            self.transcript = layout;
        });
        if self.reveal_code {
            self.layout = Pane::Docked;
            self.inspection.location = None;
            self.inline.collapsed = false;
            ui.ctx().request_repaint();
        }
    }

    fn event(&mut self, ui: &mut Ui) {
        let frame = AnnotationKind::Ai.frame(ui).inner_margin(12);
        let response = frame
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    AnnotationKind::Ai.heading(ui, "Agent annotated");
                    if ui
                        .link(
                            RichText::new("cache.rs:43")
                                .color(AnnotationKind::Ai.color(ui))
                                .underline(),
                        )
                        .clicked()
                    {
                        self.reveal_code = true;
                    }
                });
                activity(ui, 3);
                ui.label(EXPLANATION);
                if self.inline.dismissed && ui.link("Restore in code").clicked() {
                    self.inline.dismissed = false;
                    self.restore = Some((Motion::restore(), 0.));
                    self.reveal_code = true;
                }
            })
            .response;
        if std::mem::take(&mut self.reveal_chat) {
            response.scroll_to_me(Some(Align::Center));
        }
    }
}

impl StoryState for Preview {
    fn ui(&mut self, ui: &mut Ui) {
        crate::ui::context::widgets::style(ui);
        let frame = Frame::new()
            .inner_margin(egui::Margin::symmetric(16, 7))
            .fill(ui.visuals().panel_fill);
        match self.layout {
            Pane::Expanded => {
                frame.show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    self.panel(ui);
                });
                return;
            }
            Pane::Docked => {
                let width = ui.available_width();
                egui::Panel::right("context")
                    .default_size((width * 0.44).max(350.))
                    .size_range(320.0..=(width - 270.).max(320.))
                    .frame(frame)
                    .show(ui, |ui| self.panel(ui));
            }
            Pane::Hidden => {}
        }
        let fill = if ui.visuals().dark_mode {
            Color32::from_rgb(12, 14, 17)
        } else {
            ui.visuals().extreme_bg_color
        };
        Frame::new().fill(fill).inner_margin(12).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.editor(ui);
        });
    }
}

impl Preview {
    fn toolbar(&mut self, ui: &mut Ui) {
        let frame = Frame::new()
            .fill(ui.visuals().panel_fill)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((file, _)) = &self.inspection.location {
                let back = ui
                    .horizontal(|ui| {
                        let back = ui.button("Back").clicked();
                        ui.monospace(file);
                        back
                    })
                    .inner;
                if back {
                    self.inspection.location = None;
                }
            } else {
                self.diff_toolbar(ui);
            }
            if self.layout == Pane::Hidden && ui.button("Show context").clicked() {
                self.layout = Pane::Docked;
            }
        });
    }

    fn diff_toolbar(&mut self, ui: &mut Ui) {
        let mut mode = if self.view.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        if crate::ui::context::widgets::toolbar(
            ui,
            &crate::ui::context::widgets::Title {
                path: "src/cache.rs",
                notice: "",
                change: None,
            },
            Some(&mut mode),
        ) == Some(crate::ui::context::widgets::ToolbarEvent::Ask)
        {
            self.inline.dismissed = false;
            self.inline.collapsed = false;
            self.inline.mode = Mode::Editing;
            self.reveal_code = true;
        }
        self.view.split = mode == DiffMode::Split;
    }
    fn editor(&mut self, ui: &mut Ui) {
        self.toolbar(ui);
        ui.add_space(16.);
        ScrollArea::both()
            .id_salt("source")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(280.));
                if self.inspection.source(ui) {
                    return;
                }
                if self.view.split {
                    ui.set_width(ui.available_width().max(640.));
                    ui.columns(2, |cols| {
                        cols[0].colored_label(super::red(&cols[0]), "− Original");
                        cols[1].colored_label(green(&cols[1]), "+ Review");
                    });
                }
                for (n, code) in SOURCE {
                    let highlight = match n {
                        42 => Some(green(ui)),
                        43 => Some(accent(ui)),
                        _ => None,
                    };
                    let rect = if self.view.split {
                        ui.scope(|ui| super::split_code_line(ui, n, code, |_, _, _| {}))
                            .response
                            .rect
                    } else {
                        code_line(ui, n, code, highlight)
                    };
                    if n == 43 {
                        if std::mem::take(&mut self.reveal_code) {
                            ui.scroll_to_rect(rect, Some(Align::Center));
                        }
                        if !self.inline.dismissed {
                            ui.add_space(4.);
                            ui.scope_builder(super::at_code_start(ui), |ui| {
                                self.animated_annotation(ui);
                            });
                            ui.add_space(8.);
                        }
                    }
                }
            });
    }

    fn animated_annotation(&mut self, ui: &mut Ui) {
        let Some((mut motion, target)) = self.restore.take() else {
            self.annotation(ui);
            return;
        };
        let now = ui.input(|i| i.time);
        motion.begin(now);
        let (height, alpha) = motion.frame(now, target);
        let mut child = ui.new_child(egui::UiBuilder::new());
        let mut clip = child.clip_rect();
        clip.max.y = clip.bottom().min(child.cursor().top() + height);
        child.set_clip_rect(clip);
        child.multiply_opacity(alpha);
        self.annotation(&mut child);
        let measured = child.min_rect().height();
        ui.allocate_space(vec2(ui.available_width(), height));
        if (height - measured).abs() >= 0.25 {
            self.restore = Some((motion, measured));
            ui.ctx().request_repaint();
        }
    }

    fn annotation(&mut self, ui: &mut Ui) {
        let prev = self.inline.mode;
        let turns = self.inline.turns.len();
        AnnotationKind::Ai.show(ui, |ui| {
            let mut open_chat = false;
            self.inline.header(ui, &mut self.view, REVIEW, 43, |ui| {
                open_chat = ui.link(RichText::new(MODELS[0]).underline()).clicked();
            });
            if self.view.reveal.take().is_some() {
                self.reveal_code = true;
            }
            if open_chat {
                self.sessions.select(Tab::Chat(0));
                self.layout = Pane::Docked;
                self.reveal_chat = true;
            }
            Collapsed(self.inline.collapsed).show_body(ui, |ui| {
                ui.separator();
                activity(ui, 3);
                ui.label(EXPLANATION);
                ui.spacing_mut().item_spacing.y = 18.;
                ui.add_space(9.);
                self.inline.show(ui, REVIEW, prev);
            });
        });
        if let Some(turn) = self.inline.turns.get(turns) {
            self.sessions.submit(Message {
                question: turn.question.clone(),
                model: turn.model,
                inline: true,
            });
            self.layout = Pane::Docked;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Message, Preview, Tab};

    #[test]
    fn following_a_source_link_does_not_restore_a_dismissed_note() {
        use super::super::tests::click;
        let mut preview = Preview::new(Tab::Chat(0));
        preview.inline.dismissed = true;
        preview.layout = super::Pane::Expanded;
        preview.inspection.location = Some(("src/nav.rs".into(), 44));
        click(&mut preview, "cache.rs:43");
        assert!(preview.inspection.location.is_none());
        assert!(preview.inline.dismissed);
        click(&mut preview, "Restore in code");
        assert!(!preview.inline.dismissed);
        // Each click creates a new egui clock. Advance through the reveal
        // before looking for a link inside the initially clipped card.
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        assert!(preview.restore.is_some());
        for time in [0.1, 0.5, 0.6] {
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(680., 740.),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| super::StoryState::ui(&mut preview, ui))
                .drop_without_applying_deltas();
        }
        assert!(preview.restore.is_none(), "card failed to finish expanding");
        preview.sessions.select(Tab::References);
        click(&mut preview, "Claude Sonnet 4");
        assert_eq!(preview.sessions.selected, Tab::Chat(0));
    }

    #[test]
    fn switching_diff_modes_preserves_the_inline_draft() {
        use super::super::tests::click;
        let mut preview = Preview::new(Tab::References);
        super::super::tests::click_after_hover(
            &mut preview,
            super::MODELS[0],
            &super::super::tests::icon("x-circle"),
        );
        click(&mut preview, "Split");
        assert!(preview.view.split);
        click(&mut preview, "Ask AI");
        assert_eq!(preview.inline.mode, super::Mode::Editing);
        click(&mut preview, "Unified");
        assert!(!preview.view.split);
        assert_eq!(preview.inline.draft, "What if the file changes?");
        assert_eq!(preview.sessions.selected, Tab::References);
    }

    fn reply() -> Message {
        Message {
            question: "Does this reparse?".into(),
            model: "GPT-5",
            inline: true,
        }
    }

    #[test]
    fn inspecting_code_preserves_the_inline_destination() {
        let mut sessions = Preview::new(Tab::References).sessions;
        sessions.select(Tab::Chat(1));
        sessions.select(Tab::Paths);
        sessions.select(Tab::References);
        sessions.submit(reply());
        assert_eq!(sessions.selected, Tab::Chat(1));
        assert_eq!(sessions.chats[1].messages.len(), 1);
        assert!(sessions.chats[0].messages.is_empty());
    }

    #[test]
    fn closed_chats_keep_drafts_but_do_not_receive_new_questions() {
        let mut sessions = Preview::new(Tab::Chat(0)).sessions;
        sessions.chats[0].input.draft = "Unsent".into();
        sessions.close(0);
        sessions.submit(reply());
        assert_eq!(sessions.selected, Tab::Chat(1));
        sessions.close(1);
        sessions.submit(reply());
        assert_eq!(sessions.selected, Tab::Chat(2));
        sessions.select(Tab::Chat(0));
        assert_eq!(sessions.chats[0].input.draft, "Unsent");
        assert!(sessions.chats[0].messages.is_empty());
    }
}
