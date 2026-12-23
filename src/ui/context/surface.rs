use super::live::Intent;
use super::{
    Context, Input, Location, Message, Note, RESERVED_MODEL_ID, Range, State, Status, Tab, widgets,
    with,
};
use crate::shell::{LineOrigin, ReviewDraft};
use crate::ui::{
    review::{self, thread},
    viewer::LineAttachment,
};
use egui::{Align, Frame, Key, Layout, Modifiers, RichText, ScrollArea, Ui};

pub(super) fn model(m: &Message) -> &str {
    if m.model < RESERVED_MODEL_ID {
        "Simulated reply · archived"
    } else if !m.display_name.is_empty() {
        &m.display_name
    } else if m.label.is_empty() {
        "Unavailable"
    } else {
        // Older history stored “name · model ID · endpoint” plus optional profile/side.
        // Work backwards from the endpoint so names can contain the separator.
        m.label
            .split_once(" · http://")
            .or_else(|| m.label.split_once(" · https://"))
            .and_then(|(prefix, _)| prefix.rsplit_once(" · "))
            .map_or(m.label.as_str(), |(name, _)| name)
    }
}
pub(in crate::ui) fn actions(
    ui: &mut Ui,
    models: &super::models::Registry,
    selected: &mut usize,
    ready: thread::Readiness,
) -> Option<Intent> {
    if !models.items.iter().any(super::models::Target::available) {
        manage(ui);
        return None;
    }
    let width = if models.find(*selected).is_some() {
        310.
    } else {
        238.
    };
    if ui.available_width() < width {
        return ui
            .vertical(|ui| {
                model_picker(ui, selected, models);
                ui.horizontal_wrapped(|ui| send_actions(ui, models.find(*selected), ready))
                    .inner
            })
            .inner;
    }
    model_picker(ui, selected, models);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        send_actions(ui, models.find(*selected), ready)
    })
    .inner
}

fn send_actions(
    ui: &mut Ui,
    target: Option<&super::models::Target>,
    ready: thread::Readiness,
) -> Option<Intent> {
    if target.is_some() {
        if thread::primary(ui, "paper-plane-tilt", "Send", ready) {
            return Some(Intent::Submit);
        }
        return ui
            .add_enabled(
                matches!(ready, thread::Readiness::Ready),
                egui::Button::new("Preview"),
            )
            .on_hover_text("Review this request or include the previous turn")
            .clicked()
            .then_some(Intent::Preview);
    }
    thread::primary(ui, "paper-plane-tilt", "Send", thread::Readiness::Empty);
    None
}

fn model_picker(ui: &mut Ui, selected: &mut usize, models: &super::models::Registry) {
    egui::ComboBox::from_id_salt("reply-model")
        .selected_text(models.label(*selected))
        .width(ui.available_width().min(136.))
        .truncate()
        .show_ui(ui, |ui| {
            for m in models.items.iter().filter(|m| m.available()) {
                ui.selectable_value(selected, m.id, m.description())
                    .on_hover_text(&m.root);
            }
            ui.separator();
            if manage(ui) {
                ui.close();
            }
        })
        .response
        .on_hover_text(models.find(*selected).map_or_else(
            || "Agent model".to_owned(),
            super::models::Target::description,
        ));
}
fn manage(ui: &mut Ui) -> bool {
    let manage = crate::ui::kit::menu_button(ui, "gear", "Manage AI models…");
    if manage.clicked() || manage.middle_clicked() {
        let target = if manage.middle_clicked() {
            crate::ui::command_panel::TabPlacement::NewTab
        } else {
            crate::ui::command_panel::pointer_placement(ui)
        };
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique("manage-ai"), Some(target)));
        return true;
    }
    false
}
fn input(
    ui: &mut Ui,
    models: &super::models::Registry,
    value: &mut Input,
    hint: &str,
    focus: Option<u64>,
) -> (Option<Intent>, bool, bool) {
    let old = value.model;
    let (edit, clicked) = thread::composer(
        ui,
        &mut value.draft,
        thread::InputMode::Agent(hint),
        |ui, ready| actions(ui, models, &mut value.model, ready),
    );
    if focus.is_some() {
        edit.request_focus();
    }
    let focused = ui.is_enabled() && ui.memory(|m| m.had_focus_last_frame(edit.id));
    let escape = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let shortcut = focused
        && !value.draft.trim().is_empty()
        && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    let submit = clicked
        .or_else(|| (shortcut && models.find(value.model).is_some()).then_some(Intent::Submit));
    (submit, escape, edit.changed() || old != value.model)
}
enum TurnAction {
    Retry(u64),
    Cite(u64, std::sync::Arc<crate::exploration::LineLink>),
}
fn inline_response(ui: &mut Ui, m: &Message, action: &mut Option<TurnAction>) -> bool {
    match m.status {
        Status::Pending => super::motion::pending_answer(ui),
        Status::Complete => return super::motion::reveal_answer(ui, |ui| response(ui, m, action)),
        Status::Cancelled | Status::Failed => response(ui, m, action),
    }
    false
}

fn response(ui: &mut Ui, m: &Message, action: &mut Option<TurnAction>) {
    match m.status {
        Status::Pending => super::motion::chat_progress(ui, &m.partial),
        Status::Cancelled => {
            ui.weak("Cancelled");
        }
        Status::Failed => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                if m.error.is_empty() {
                    "Request failed. Check the model and try again."
                } else {
                    m.error.as_str()
                },
            );
        }
        Status::Complete => {
            if let Some(md) = &m.rendered
                && let Some(link) = md.show_answer(ui)
            {
                *action = Some(TurnAction::Cite(m.id, link));
            }
        }
    }
    if m.model > RESERVED_MODEL_ID && matches!(m.status, Status::Failed | Status::Cancelled) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Retry")
                .on_hover_text(
                    "Resend the question to the original model with the current matching source.",
                )
                .clicked()
            {
                *action = Some(TurnAction::Retry(m.id));
            }
            if ui.button("Copy question").clicked() {
                ui.ctx().copy_text(m.question.clone());
            }
        });
        if let Some(reason) = m.retry_notice {
            ui.weak(reason);
        }
    }
}
pub(in crate::ui) fn header(
    ui: &mut Ui,
    expanded: crate::ui::context::panel::PanelExpansion,
    request: Option<Tab>,
    events: &mut Vec<crate::ui::context::panel::ContextEvent>,
) -> Tab {
    with(&ui.ctx().clone(), |s| {
        let sessions = &mut s.book.sessions;
        if let Some(tab) = request {
            sessions.select(tab);
        }
        let snapshot = |sessions: &super::Sessions<Input, Message>| {
            (
                sessions.selected,
                sessions.chats.iter().filter(|c| c.open).count(),
            )
        };
        let prev = snapshot(sessions);
        let previous_len = sessions.chats.len();
        if let Some(event) = sessions.header(ui, expanded) {
            events.push(event);
        }
        for chat in &mut sessions.chats[previous_len..] {
            chat.input.model = s.book.models.default;
        }
        if prev != snapshot(sessions) {
            s.dirty = true;
        }
        let selected = sessions.selected;
        if let Tab::Chat(i) = selected {
            let width = ui.available_width().min(920.);
            ui.horizontal_top(|ui| {
                ui.add_space(
                    ((ui.available_width() - width) * 0.5 - ui.spacing().item_spacing.x).max(0.),
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(width, ui.available_height()),
                    Layout::top_down(Align::Min),
                    |ui| ui.push_id(("chat", i), |ui| s.chat(ui, i)),
                );
            });
        }
        selected
    })
}
impl State {
    fn apply_turn(&mut self, ctx: &Context, action: TurnAction) {
        match action {
            TurnAction::Retry(id) => self.retry(ctx, id),
            TurnAction::Cite(id, link) => {
                if let Some(dest) = self.citation_destination(id, &link) {
                    self.jump = Some(dest);
                }
            }
        }
    }
    fn citation_destination(
        &mut self,
        id: u64,
        link: &crate::exploration::LineLink,
    ) -> Option<Location> {
        let message = self.book.message(id)?;
        let thread = message.thread?;
        let model = message.model;
        if message.status != Status::Complete || self.book.models.find(model).is_none() {
            return None;
        }
        let note = self.book.notes.iter().find(|n| n.key == thread)?;
        let doc = self.document.as_ref()?;
        if !doc.matches(&note.location.document)
            || doc.before_path != note.location.document.before_path
        {
            return None;
        }
        let range = Range {
            base: link.side == reviewable_ai::explore::Side::Before,
            start: link.line,
            end: link.line,
        };
        let destination = Location {
            document: doc.clone(),
            lines: Some(range),
        };
        (destination.destination().address == link.address).then_some(destination)
    }
    fn chat(&mut self, ui: &mut Ui, i: usize) {
        let mut submit = None;
        egui::Panel::bottom("message")
            .resizable(false)
            .frame(Frame::NONE.inner_margin(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 16.;
                let value = &mut self.book.sessions.chats[i].input;
                let (send, _, changed) =
                    input(ui, &self.book.models, value, "Ask a follow-up…", None);
                self.dirty |= changed;
                if let Some(intent) = send {
                    submit = Some((std::mem::take(value), intent));
                }
            });
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("messages")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 18.;
                let chat = &self.book.sessions.chats[i];
                if chat.messages.is_empty() {
                    ui.weak("Ask a question or select code to attach it.");
                }
                for m in &chat.messages {
                    let r = ui
                        .push_id(m.id, |ui| {
                            widgets::bubble(ui, &m.question);
                            if let Some(key) = m.thread
                                && let Some(note) =
                                    self.book.notes.iter_mut().find(|n| n.key == key)
                            {
                                thread::card(ui)
                                    .inner_margin(12)
                                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 8.;
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(thread::icon_label(
                                                ui,
                                                "sparkle",
                                                "Agent annotated",
                                                ui.visuals().strong_text_color(),
                                            ));
                                            if ui
                                                .link(
                                                    RichText::new(note.location.label())
                                                        .underline()
                                                        .color(thread::green(ui)),
                                                )
                                                .clicked()
                                            {
                                                self.jump = Some(note.location.clone());
                                                if !note.dismissed {
                                                    self.reveal_code = Some(key);
                                                    note.collapsed = false;
                                                }
                                            }
                                        });
                                        ui.weak(model(m));
                                        response(ui, m, &mut action);
                                        if restore(ui, note, self.document.as_ref()) {
                                            self.entry =
                                                Some((key, super::motion::Entry::Restored));
                                            note.dismissed = false;
                                            note.collapsed = false;
                                            self.reveal_code = Some(key);
                                            self.jump = Some(note.location.clone());
                                            self.dirty = true;
                                        }
                                    });
                            } else {
                                ui.strong(model(m));
                                response(ui, m, &mut action);
                            }
                        })
                        .response;
                    if self.reveal_chat == Some(m.id) {
                        r.scroll_to_me(Some(Align::Center));
                        self.reveal_chat = None;
                    }
                }
            });
        if let Some(event) = action {
            self.apply_turn(ui.ctx(), event);
        }
        if let Some((input, intent)) = submit {
            self.send(ui.ctx(), None, input, intent);
        }
    }
    pub(super) fn whole(&mut self) {
        self.compose(None);
    }
    pub(super) fn compose(&mut self, lines: Option<Range>) {
        let Some(doc) = self.document.clone() else {
            return;
        };
        let location = Location {
            document: doc,
            lines,
        };
        let key = self
            .book
            .notes
            .iter()
            .find(|n| {
                n.location.lines == location.lines
                    && n.location.document.matches(&location.document)
                    && !n.dismissed
                    && !self.book.has_turns(n.key)
            })
            .map(|n| n.key);
        let key = key.unwrap_or_else(|| self.book.note(location));
        if let Some(n) = self.book.notes.iter_mut().find(|n| n.key == key) {
            n.editing = true;
            n.collapsed = false;
        }
        self.focus = Some(key);
        self.reveal_code = Some(key);
    }
    pub(super) fn attachments(&self, path: &str) -> Vec<LineAttachment> {
        let Some(doc) = &self.document else {
            return vec![];
        };
        self.book
            .notes
            .iter()
            .filter(|n| {
                !n.dismissed
                    && doc.view.path == path
                    && n.location.document.matches(doc)
                    && (n.editing || self.book.has_turns(n.key))
            })
            .map(|n| {
                let lines = n.location.lines.as_ref();
                let base = lines.is_some_and(|r| r.base);
                LineAttachment {
                    side: u8::from(!base),
                    end_line: lines.map_or(0, |r| r.end),
                    lines: if base {
                        LineOrigin::Base
                    } else {
                        LineOrigin::Review
                    },
                    order: u32::MAX - 1,
                    key: n.key,
                    collapsed: n.collapsed,
                    editing: n.editing,
                    measured_height_bits: None,
                    body_lines: 5,
                }
            })
            .collect()
    }
}
pub(in crate::ui) fn blocks(ctx: &Context, path: &str, code: &mut crate::ui::CodeState) {
    with(ctx, |s| {
        code.agent_blocks = s.attachments(path);
        super::motion::prepare(ctx, code, &mut s.entry);
        if let Some(key) = s.reveal_code
            && code.agent_blocks.iter().any(|b| b.key == key)
        {
            code.pending_minimap_scroll = Some(crate::ui::PendingMinimapScroll::Comment(key));
            s.highlight = Some((key, ctx.input(|i| i.time) + 1.8));
            s.reveal_code = None;
        }
    });
}
pub(in crate::ui) fn whole(ctx: &Context) {
    with(ctx, State::whole);
    ctx.request_repaint();
}
pub(in crate::ui) fn ask(ui: &mut Ui, draft: &mut ReviewDraft, shortcut: Option<()>) -> bool {
    with(&ui.ctx().clone(), |s| {
        let id = ui.make_persistent_id(("model", draft.editor));
        let mut selected = ui
            .data(|d| d.get_temp(id))
            .unwrap_or_else(|| s.book.model());
        let ready = !draft.question.trim().is_empty() && s.document.is_some();
        let send = actions(
            ui,
            &s.book.models,
            &mut selected,
            if ready {
                thread::Readiness::Ready
            } else {
                thread::Readiness::Empty
            },
        );
        ui.data_mut(|d| d.insert_temp(id, selected));
        if ready
            && s.book.models.find(selected).is_some()
            && let Some(intent) = send.or_else(|| shortcut.map(|()| Intent::Submit))
            && let Some(document) = s.document.clone().filter(|d| d.view.path == draft.path)
        {
            let lines = (draft.end_line != 0).then_some(Range {
                base: draft.lines.is_base(),
                start: draft.start_line,
                end: draft.end_line,
            });
            let key = s.book.note(Location { document, lines });
            s.entry = Some((key, super::motion::Entry::Submitted));
            if let Some(n) = s.book.notes.last_mut() {
                n.editing = false;
                n.input.model = selected;
            }
            s.send_with_excerpt(
                ui.ctx(),
                Some(key),
                Input {
                    draft: std::mem::take(&mut draft.question),
                    model: selected,
                },
                intent,
                draft.excerpt.take(),
            );
            true
        } else {
            false
        }
    })
}
fn paint_highlight(ui: &Ui, highlight: Option<(u64, f64)>, key: u64) {
    if let Some((target, until)) = highlight
        && target == key
        && ui.input(|i| i.time) < until
    {
        ui.painter()
            .rect_filled(ui.max_rect(), 5., thread::accent(ui));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
}
pub(in crate::ui) fn inline(ui: &mut Ui, key: u64, state: &review::ReviewUi<'_>) -> bool {
    with(&ui.ctx().clone(), |s| {
        let Some(n) = s.book.notes.iter_mut().find(|n| n.key == key) else {
            return false;
        };
        let prev = (n.dismissed, n.collapsed);
        let mut turns: Vec<_> = s
            .book
            .sessions
            .chats
            .iter()
            .enumerate()
            .flat_map(|(i, c)| {
                c.messages
                    .iter()
                    .filter(move |m| m.thread == Some(key))
                    .map(move |m| (i, m))
            })
            .collect();
        turns.sort_by_key(|(_, m)| m.id);
        let mut action = None;
        let mut open = None;
        let mut submit = None;
        widgets::style(ui);
        paint_highlight(ui, s.highlight, key);
        let mut reply_motion = false;
        let mut revealing = false;
        let animating = thread::Annotation::Agent
            .show(ui, |ui| {
                note_header(ui, n, state, &turns, &mut s.jump, &mut s.focus, &mut open);

                thread::Collapsed(n.collapsed).show_body(ui, |ui| {
                    for (idx, (i, m)) in turns.iter().enumerate() {
                        ui.separator();
                        if idx > 0 {
                            ui.colored_label(thread::accent(ui), format!("You   {}", m.question));
                        }
                        if idx > 0 && ui.link(RichText::new(model(m)).underline()).clicked() {
                            open = Some((*i, m.id));
                        }
                        ui.push_id(m.id, |ui| {
                            revealing |= inline_response(ui, m, &mut action);
                        });
                    }
                    reply_motion = thread::Collapsed(!n.editing).show_body(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 16.;
                        let focus = n.editing && !n.collapsed && s.focus == Some(key);
                        if focus {
                            s.focus = None;
                        }
                        let (send, escape, changed) = input(
                            ui,
                            &s.book.models,
                            &mut n.input,
                            "Ask about this code…",
                            focus.then_some(key),
                        );
                        s.dirty |= changed;
                        if let Some(intent) = send {
                            submit = Some((
                                Input {
                                    draft: std::mem::take(&mut n.input.draft),
                                    model: n.input.model,
                                },
                                intent,
                            ));
                        }
                        if submit.is_some() || escape {
                            n.editing = false;
                            ui.ctx().request_repaint();
                        }
                    });
                })
            })
            .inner;
        if turns.is_empty() && n.dismissed {
            n.dismissed = false;
            n.editing = false;
            n.collapsed = false;
        }
        if prev != (n.dismissed, n.collapsed) || open.is_some() {
            s.dirty = true;
        }
        if let Some((i, id)) = open {
            s.book.sessions.select(Tab::Chat(i));
            s.reveal_chat = Some(id);
            s.open = true;
        }
        if let Some(event) = action {
            s.apply_turn(ui.ctx(), event);
        }
        if let Some((input, intent)) = submit {
            s.send(ui.ctx(), Some(key), input, intent);
        }
        animating || reply_motion || revealing
    })
}

fn restore(ui: &mut Ui, note: &Note, current: Option<&super::Document>) -> bool {
    if note.dismissed {
        let doc = &note.location.document;
        if current.is_some_and(|d| d.matches(doc)) {
            if ui.link("Restore in code").clicked() {
                return true;
            }
        } else if current.is_some_and(|d| {
            d.repo == doc.repo && d.view.path == doc.view.path && d.view.kind == doc.view.kind
        }) {
            ui.weak("Outdated · Source changed");
        } else {
            ui.weak("Open the source to restore this annotation.");
        }
    }
    false
}
fn note_header(
    ui: &mut Ui,
    n: &mut Note,
    state: &review::ReviewUi<'_>,
    turns: &[(usize, &Message)],
    jump: &mut Option<Location>,
    focus: &mut Option<u64>,
    open: &mut Option<(usize, u64)>,
) {
    let actions = thread::HoverActions::for_card(ui);
    ui.horizontal_wrapped(|ui| {
        ui.set_row_height(24.);
        if let Some((i, m)) = turns.first() {
            thread::provider(ui, "sparkle", "Agent", "Annotation by");
            if ui
                .link(
                    RichText::new(model(m))
                        .underline()
                        .color(ui.visuals().text_color()),
                )
                .clicked()
            {
                *open = Some((*i, m.id));
            }
        } else {
            ui.label(thread::icon_label(
                ui,
                "sparkle",
                "Ask AI",
                thread::accent(ui),
            ));
        }
        thread::header_tools(ui, |ui| {
            let label = if n.editing && turns.is_empty() {
                thread::ReplyButton::CloseDraft
            } else if n.editing {
                thread::ReplyButton::Close
            } else if n.input.draft.is_empty() {
                thread::ReplyButton::Reply
            } else {
                thread::ReplyButton::Resume
            };
            if widgets::agent_actions(ui, actions, &mut n.collapsed, &mut n.dismissed, label) {
                n.editing = !n.editing;
                n.collapsed = false;
                if n.editing {
                    *focus = Some(n.key);
                }
            }
            actions.show(ui, |ui| {
                if let Some(r) = &n.location.lines {
                    let origin = if r.base {
                        LineOrigin::Base
                    } else {
                        LineOrigin::Review
                    };
                    if review::saved::anchor(state, origin, r.end).link(ui, r.start, r.end) {
                        *jump = Some(n.location.clone());
                    }
                } else {
                    ui.strong("Whole file");
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_chat_renders_streaming_text_and_inline_height_is_stable() {
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut book = super::super::Book::default();
        let id = book.submit(None, Input::default());
        let m = book.message(id).unwrap();
        let partial = format!("First line\n{}\nLast line", "long response ".repeat(20));
        let mut height = None;
        for (time, text) in [(0., ""), (0.5, "First line"), (1., partial.as_str())] {
            m.partial = text.to_owned();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..egui::RawInput::default()
                },
                |ui| {
                    ui.set_width(265.);
                    let row = ui.push_id("inline", |ui| inline_response(ui, m, &mut None));
                    assert_eq!(
                        height.get_or_insert(row.response.rect.height()),
                        &row.response.rect.height()
                    );
                    ui.push_id("chat", |ui| response(ui, m, &mut None));
                },
            );
            output.textures_delta.clear();
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect();
            assert!(!labels.contains(&"Cancel"));
            if !text.is_empty() {
                assert!(labels.iter().any(|t| t.contains("Thinking")));
                assert_eq!(
                    labels.iter().filter(|t| t.contains("First line")).count(),
                    1
                );
                assert!(labels.contains(&text));
            }
        }
    }
}
