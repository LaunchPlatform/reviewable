//! The tool dock story is a local interaction study. The story owns all chats and navigation.
use super::{
    AFTER_LINE, AnnotationKind, Collapsed, Conversation, DiffMode, EXPLANATION_MODEL, Mode, SOURCE,
    Story, StoryState, View, accent, code_line, green,
};
use crate::ui::{call_path::CallPathView, fixtures};
use egui::{Align, Color32, Frame, Layout, ScrollArea, Ui, vec2};

mod inspection;
use crate::ui::ai::widgets::{
    Chat, ChatAnnotation, ToolTab, ToolTabs, Transcript, answer, user_question,
};
use crate::ui::{
    ai::motion::Motion,
    tool_dock::{self as dock, DockTool, ToolDockEvent, ToolDockState},
};

pub(in crate::ui::stories) fn stories() -> Vec<Story> {
    let story = |name, make| Story {
        folder: "Integrations/Review",
        tags: &["navigation", "chat"],
        group: "Tool dock",
        name,
        make,
    };
    vec![
        story("Reference filters", || {
            Box::new(Preview::new(ToolTab::References))
        }),
        story("Caller navigation", || {
            Box::new(Preview::new(ToolTab::CallPaths))
        }),
        story("Thinking", || Box::new(Thinking(2))),
        story("Queued questions", || Box::new(Queue::sample())),
        story("Linked chat", || Box::new(Preview::new(ToolTab::Chat(0)))),
        Story {
            tags: &["navigation", "chat", "hover", "annotation"],
            ..story("Pop-out windows", || {
                let mut preview = Preview::new(ToolTab::Chat(0));
                preview.layout.top = Some(DockTool::Ai);
                preview.layout.top_tool_height_share = 0.43;
                Box::new(preview)
            })
        },
        story("Dismissed annotation", || {
            let mut preview = Preview::new(ToolTab::Chat(0));
            preview.inline.dismissed = true;
            Box::new(preview)
        }),
        story("Long chat", || {
            let mut preview = Preview::new(ToolTab::Chat(0));
            for line in 1..=64 {
                preview.tool_tabs.submit(ChatTurn {
                    question: format!("Would editing line {line} invalidate the cache?"),
                    inline: false,
                });
            }
            Box::new(preview)
        }),
        story("Expanded chat", || {
            let mut preview = Preview::new(ToolTab::Chat(0));
            preview.layout.expanded = true;
            Box::new(preview)
        }),
    ]
}

const THINKING: &str = "Check whether the cached tree is reused after this lookup.";

struct Thinking(usize);

fn activity(ui: &mut Ui, stage: usize) {
    use crate::ui::ai::{RequestStatus, ToolCall, widgets::thinking};
    use std::sync::OnceLock;
    let calls = [
        OnceLock::from(ToolCall {
            approval: OnceLock::new(),
            name: "search_code",
            status: OnceLock::from("Result"),
        }),
        OnceLock::from(ToolCall {
            approval: OnceLock::new(),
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
            RequestStatus::Pending
        } else {
            RequestStatus::Complete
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

struct ChatTurn {
    question: String,
    inline: bool,
}
#[derive(Default)]
pub(in crate::ui::stories) struct AiAnnotationQueue {
    annotation: Option<(u64, u64)>,
    pending: Option<&'static str>,
}

impl AiAnnotationQueue {
    pub(in crate::ui::stories) fn thinking() -> Self {
        Self {
            annotation: None,
            pending: Some("What invalidates the cache?"),
        }
    }
}

impl StoryState for AiAnnotationQueue {
    fn ui(&mut self, ui: &mut Ui) {
        use crate::ui::{ai, inline_annotations};
        let (key, active) = *self.annotation.get_or_insert_with(|| {
            ai::ai_annotation_queue(
                ui.ctx(),
                EXPLANATION_MODEL,
                self.pending,
                &["Why clone the tree here?", "Can two lookups race?"],
            )
        });
        for (line, code) in SOURCE {
            code_line(ui, line, code, None);
            if line == 43 && ai::ai_annotation_queue_visible(ui.ctx(), key) {
                ai::inline(
                    ui,
                    key,
                    &inline_annotations::InlineAnnotationUi {
                        threads: &mut inline_annotations::Threads::default(),
                        mapped: None,
                        avatar: &|_| None,
                        comments: &[],
                        draft: &mut None,
                        edit_id: &mut None,
                        draft_scroll: &mut false,
                        draft_focus: &mut false,
                    },
                );
            }
        }
        if self.pending.is_some() && ui.button("Finish reply").clicked() {
            ai::finish_annotation_reply(ui.ctx(), active, ANSWER);
            self.pending = None;
        }
    }
}

struct Queue(Vec<(u64, String, Option<String>)>);
impl Queue {
    fn sample() -> Self {
        Self(vec![
            (1, "What invalidates the cache?".into(), None),
            (2, "Can two lookups race?".into(), None),
        ])
    }
}
impl StoryState for Queue {
    fn ui(&mut self, ui: &mut Ui) {
        use crate::ui::ai::widgets::{QueueAction, Row, queued};
        let rows = self.0.iter_mut().map(|(id, question, edit)| Row {
            id: *id,
            question,
            edit,
        });
        match queued(ui, rows) {
            Some(QueueAction::Cancel(id)) => self.0.retain(|r| r.0 != id),
            Some(event) => {
                for (id, question, edit) in &mut self.0 {
                    match event {
                        QueueAction::Edit(key) if key == *id => *edit = Some(question.clone()),
                        QueueAction::Save(key) if key == *id => {
                            *question = edit.take().unwrap_or_default();
                        }
                        QueueAction::Discard(key) if key == *id => *edit = None,
                        _ => {}
                    }
                }
            }
            None => {}
        }
    }
}

struct Preview {
    queue: Queue,
    transcript: Transcript,
    tool_tabs: ToolTabs<Conversation, ChatTurn>,
    layout: ToolDockState,
    inline: Conversation,
    view: View,
    inspection: inspection::Inspection,
    reveal_chat: bool,
    reveal_code: bool,
    restore: Option<(Motion, f32)>,
}
impl Preview {
    fn new(selected: ToolTab) -> Self {
        Self {
            queue: Queue::sample(),
            transcript: Transcript::default(),
            tool_tabs: ToolTabs {
                selected_tool_tab: selected,
                inspection: ToolTab::CallPaths,
                active_chat_index: Some(0),
                chats: vec![
                    Chat::new("Clone tree · Cache lookup".into()),
                    Chat::new("Parser".into()),
                ],
            },
            layout: ToolDockState::default(),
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
        if let Some(event) = dock::show(ui, self.layout, self.tool_tabs.tool(), |ui, tool| {
            self.pane(ui, tool)
        }) {
            self.tool_tabs.dock_event(&event);
            self.layout.on_event(&event);
        }
    }

    fn pane(&mut self, ui: &mut Ui, tool: DockTool) -> Option<ToolDockEvent> {
        let event = self.tool_tabs.header(ui, self.layout, tool, |i| {
            i == 0 && !self.queue.0.is_empty()
        });
        let Some(tab) = self.tool_tabs.tab(tool) else {
            return self.layout.top.map(|_| ToolDockEvent::Hide);
        };
        match tab {
            ToolTab::CallPaths => self.inspection.paths(ui),
            ToolTab::References => self.inspection.references(ui),
            ToolTab::Chat(i) => {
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
            self.layout.expanded = false;
            self.layout.reveal(DockTool::Inspection);
            self.inspection.pending = false;
            ui.ctx().request_repaint();
        }
        event
    }

    fn chat(&mut self, ui: &mut Ui, i: usize) {
        ui.push_id(("chat", i), |ui| {
            egui::Panel::bottom("chat-composer")
                .resizable(false)
                .frame(Frame::NONE.inner_margin(6))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 20.;
                    if i == 0 {
                        self.queue.ui(ui);
                    }
                    let input = &mut self.tool_tabs.chats[i].input;
                    if input.ai_input(ui, "Ask a follow-up…").1 {
                        let turn = ChatTurn {
                            question: std::mem::take(&mut input.draft),
                            inline: false,
                        };
                        self.tool_tabs.submit(turn);
                    }
                });
            let mut layout = std::mem::take(&mut self.transcript);
            layout.scroll(ui, |ui, transcript| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 20.;
                match i {
                    0 => self.event(ui),
                    1 => {
                        user_question(ui, "When does the parser run?");
                        ui.label("A cache miss falls through to parse(id) on line 45.");
                    }
                    _ => {}
                }
                let chat = &self.tool_tabs.chats[i];
                if i >= 2 && chat.turns.is_empty() {
                    ui.weak("Ask here or use the inline reply.");
                }
                transcript.show(ui, i, &chat.turns, None, |ui, index, turn, _| {
                    ui.push_id(index, |ui| {
                        if turn.inline {
                            let card = ChatAnnotation {
                                question: &turn.question,
                                source: "src/cache.rs:43",
                                collapsible: true,
                            };
                            self.reveal_code |= card
                                .show(ui, |ui, disclosure| {
                                    answer(ui, disclosure, |ui| {
                                        ui.label(ANSWER);
                                    });
                                })
                                .inner
                                .is_some();
                        } else {
                            user_question(ui, &turn.question);
                            ui.label(ANSWER);
                        }
                    })
                    .response
                });
            });
            self.transcript = layout;
        });
        if self.reveal_code {
            self.layout.expanded = false;
            self.layout.reveal(DockTool::Ai);
            self.inspection.location = None;
            self.inline.collapsed = false;
            ui.ctx().request_repaint();
        }
    }

    fn event(&mut self, ui: &mut Ui) {
        let card = ChatAnnotation {
            question: super::QUESTION,
            source: "src/cache.rs:43",
            collapsible: true,
        };
        let response = card.show(ui, |ui, disclosure| {
            answer(ui, disclosure, |ui| {
                activity(ui, 3);
                ui.label(EXPLANATION);
            });
            if self.inline.dismissed && ui.link("Restore in code").clicked() {
                self.inline.dismissed = false;
                self.restore = Some((Motion::restore(), 0.));
                self.reveal_code = true;
            }
        });
        self.reveal_code |= response.inner.is_some();
        if std::mem::take(&mut self.reveal_chat) {
            response.response.scroll_to_me(Some(Align::Center));
        }
    }
}

impl StoryState for Preview {
    fn ui(&mut self, ui: &mut Ui) {
        crate::ui::ai::widgets::style(ui);
        if self.layout.expanded {
            self.panel(ui);
            return;
        }
        let width = ui.available_width();
        let panel = egui::Panel::right("context").frame(Frame::NONE);
        if self.layout.open {
            panel
                .default_size((width * 0.44).max(350.))
                .size_range(320.0..=(width - 270.).max(320.))
        } else {
            panel.exact_size(dock::WIDTH).resizable(false)
        }
        .show(ui, |ui| self.panel(ui));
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
        });
    }

    fn diff_toolbar(&mut self, ui: &mut Ui) {
        let mut mode = if self.view.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        if crate::ui::ai::widgets::toolbar(
            ui,
            &crate::ui::ai::widgets::Title {
                path: "src/cache.rs",
                notice: "",
                change: None,
            },
            Some(&mut mode),
        ) == Some(crate::ui::ai::widgets::ToolbarEvent::Ask)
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
                        cols[0].colored_label(super::red(&cols[0]), "− Before");
                        cols[1].colored_label(green(&cols[1]), "+ After");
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
        let turns = self.inline.turns.len();
        AnnotationKind::Ai.show(ui, |ui| {
            let mut open_chat = false;
            let actions = super::HoverActions::for_card(ui);
            self.inline.header(ui, actions, |ui| {
                open_chat = ui
                    .link(super::thread::model_label(ui, EXPLANATION_MODEL))
                    .clicked();
            });
            if open_chat {
                self.tool_tabs.select(ToolTab::Chat(0));
                self.layout.expanded = false;
                self.layout.reveal(DockTool::Ai);
                self.reveal_chat = true;
            }
            Collapsed(self.inline.collapsed).show_body(ui, |ui| {
                user_question(ui, super::QUESTION);
                ui.scope(|ui| {
                    super::thread::body_text(ui, EXPLANATION);
                    crate::ui::ai::widgets::inline_copy(ui, EXPLANATION, None);
                });
                self.inline.show_turns(ui);
                super::thread::ai_footer(
                    ui,
                    actions,
                    Some(self.inline.created),
                    |ui| self.inline.reply(ui, actions),
                    |ui| {
                        self.view.line_label(ui, AFTER_LINE, 43);
                    },
                );
                ui.spacing_mut().item_spacing.y = 18.;
                ui.add_space(9.);
                self.inline.show_editor(ui, AFTER_LINE);
            });
            if self.view.reveal.take().is_some() {
                self.reveal_code = true;
            }
        });
        if let Some(turn) = self.inline.turns.get(turns) {
            self.tool_tabs.submit(ChatTurn {
                question: turn.question.clone(),
                inline: true,
            });
            self.layout.expanded = false;
            self.layout.reveal(DockTool::Ai);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatTurn, DockTool, Preview, ToolTab};

    #[test]
    fn test_filter_carries_from_paths_to_reference_groups_and_totals() {
        use super::super::tests::{click_in, icon};
        struct Panel(Preview);
        impl super::StoryState for Panel {
            fn ui(&mut self, ui: &mut egui::Ui) {
                self.0.pane(ui, DockTool::Inspection);
            }
        }
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut panel = Panel(Preview::new(ToolTab::CallPaths));
        let toggle = icon("flask");
        click_in(&ctx, &mut panel, &toggle, &toggle);
        click_in(&ctx, &mut panel, "References", "References");
        let labels = |panel: &mut Panel| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                panel.0.pane(ui, DockTool::Inspection);
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let all = labels(&mut panel);
        assert!(
            all.contains("src/other.rs") && all.contains("2 reads, 1 write"),
            "{all}"
        );
        click_in(&ctx, &mut panel, &toggle, &toggle);
        let filtered = labels(&mut panel);
        assert!(!filtered.contains("src/other.rs"), "{filtered}");
        assert!(filtered.contains("1 read, 1 write"), "{filtered}");
    }

    #[test]
    fn queue_icons_show_edit_before_delete_in_chat_and_code() {
        use super::super::tests::icon;
        use super::StoryState;

        let examples: [(Box<dyn StoryState>, &str); 2] = [
            (
                Box::new(super::Queue::sample()),
                "What invalidates the cache?",
            ),
            (
                Box::new(super::AiAnnotationQueue::default()),
                "Why clone the tree here?",
            ),
        ];
        for (mut story, question) in examples {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            ctx.global_style_mut(|style| style.animation_time = 0.);
            let mut frame = |events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(480.);
                        story.ui(ui);
                    },
                );
                out.textures_delta.clear();
                move |label: &str| {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                                Some(t.visual_bounding_rect().center())
                            }
                            _ => None,
                        })
                        .expect("visible label")
                }
            };
            let hover = frame(vec![])(question);
            let position = frame(vec![egui::Event::PointerMoved(hover)]);
            let edit = position(&icon("pencil-simple"));
            let delete = position(&icon("trash"));
            assert!(
                edit.x < delete.x,
                "{question}: edit {edit:?}, delete {delete:?}"
            );
        }
    }

    #[test]
    fn saving_an_inline_edit_then_deleting_the_last_question_removes_the_card() {
        use super::super::tests::{click_in, icon};
        use super::StoryState;
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut story = super::AiAnnotationQueue::default();
        let first = "Why clone the tree here?";
        let frame = |story: &mut super::AiAnnotationQueue, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| story.ui(ui));
            out.textures_delta.clear();
            out.shapes
        };
        click_in(&ctx, &mut story, first, &icon("pencil-simple"));
        click_in(&ctx, &mut story, first, first);
        frame(
            &mut story,
            vec![
                Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                },
                Event::Text("Is cloning necessary?".into()),
            ],
        );
        click_in(&ctx, &mut story, "Save", "Save");
        frame(&mut story, vec![Event::PointerGone]);
        click_in(&ctx, &mut story, "Is cloning necessary?", &icon("trash"));
        frame(&mut story, vec![Event::PointerGone]);
        click_in(&ctx, &mut story, "Can two lookups race?", &icon("trash"));
        let shapes = frame(&mut story, vec![Event::PointerGone]);
        assert!(
            !shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("Ask AI"))
            ),
            "empty annotation still visible"
        );
    }

    #[test]
    fn annotation_actions_target_the_hovered_queued_question() {
        use super::super::tests::{click_in, icon};
        use super::StoryState;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut story = super::AiAnnotationQueue::default();
        click_in(&ctx, &mut story, "Can two lookups race?", &icon("trash"));
        click_in(
            &ctx,
            &mut story,
            "Why clone the tree here?",
            &icon("pencil-simple"),
        );
        click_in(&ctx, &mut story, "Discard edit", "Discard edit");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| story.ui(ui));
        out.textures_delta.clear();
        let visible = |text: &str| {
            out.shapes.iter().any(|s| {
                matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text().ends_with(text))
            })
        };
        assert!(
            visible(super::EXPLANATION_MODEL),
            "missing AI annotation byline"
        );
        assert!(visible("Why clone the tree here?"));
        assert!(!visible("Can two lookups race?"));
    }

    #[test]
    fn linked_chat_divider_only_appears_with_the_answer() {
        use super::super::tests::{click_in, icon};
        struct Card(Preview);
        impl super::StoryState for Card {
            fn ui(&mut self, ui: &mut egui::Ui) {
                self.0.event(ui);
            }
        }
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut card = Card(Preview::new(ToolTab::Chat(0)));
        let has_divider = |card: &mut Card| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| card.0.event(ui));
            out.textures_delta.clear();
            out.shapes.iter().any(|s| {
                matches!(&s.shape,
                egui::Shape::LineSegment { points: [a, b], .. }
                    if (a.y - b.y).abs() < 0.1 && a.distance(*b) > 100.)
            })
        };
        assert!(!has_divider(&mut card));
        click_in(
            &ctx,
            &mut card,
            "Why clone the tree here?",
            &icon("caret-right"),
        );
        assert!(has_divider(&mut card));
    }

    #[test]
    fn following_a_source_link_does_not_restore_a_dismissed_note() {
        use super::super::tests::click;
        let mut preview = Preview::new(ToolTab::Chat(0));
        preview.inline.dismissed = true;
        preview.layout.expanded = true;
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
        preview.tool_tabs.select(ToolTab::References);
        click(&mut preview, super::EXPLANATION_MODEL);
        assert_eq!(preview.tool_tabs.selected_tool_tab, ToolTab::Chat(0));
    }

    #[test]
    fn switching_diff_modes_preserves_the_inline_draft() {
        use super::super::tests::click;
        let mut preview = Preview::new(ToolTab::References);
        super::super::tests::click_after_hover(
            &mut preview,
            super::EXPLANATION_MODEL,
            &super::super::tests::icon("x-circle"),
        );
        click(&mut preview, "Split");
        assert!(preview.view.split);
        click(&mut preview, "Ask AI");
        assert_eq!(preview.inline.mode, super::Mode::Editing);
        click(&mut preview, "Unified");
        assert!(!preview.view.split);
        assert_eq!(preview.inline.draft, "What if the file changes?");
        assert_eq!(preview.tool_tabs.selected_tool_tab, ToolTab::References);
    }

    fn reply() -> ChatTurn {
        ChatTurn {
            question: "Does this reparse?".into(),
            inline: true,
        }
    }

    #[test]
    fn inspecting_code_preserves_the_inline_destination() {
        let mut tool_tabs = Preview::new(ToolTab::References).tool_tabs;
        tool_tabs.select(ToolTab::Chat(1));
        tool_tabs.select(ToolTab::CallPaths);
        tool_tabs.select(ToolTab::References);
        tool_tabs.submit(reply());
        assert_eq!(tool_tabs.selected_tool_tab, ToolTab::Chat(1));
        assert_eq!(tool_tabs.chats[1].turns.len(), 1);
        assert!(tool_tabs.chats[0].turns.is_empty());
    }

    #[test]
    fn closed_chats_keep_drafts_but_do_not_receive_new_questions() {
        let mut tool_tabs = Preview::new(ToolTab::Chat(0)).tool_tabs;
        tool_tabs.chats[0].input.draft = "Unsent".into();
        tool_tabs.close(0);
        tool_tabs.submit(reply());
        assert_eq!(tool_tabs.selected_tool_tab, ToolTab::Chat(1));
        tool_tabs.close(1);
        tool_tabs.submit(reply());
        assert_eq!(tool_tabs.selected_tool_tab, ToolTab::Chat(2));
        tool_tabs.select(ToolTab::Chat(0));
        assert_eq!(tool_tabs.chats[0].input.draft, "Unsent");
        assert!(tool_tabs.chats[0].turns.is_empty());
    }
}
