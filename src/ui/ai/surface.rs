use super::{
    ChatTurn, ComposerDraft, Context, LocalNote, Location, Range, RequestStatus, State, ToolTab,
    widgets, with,
};
use crate::diff::SourceSide;
use crate::shell::InlineDraft;
use crate::ui::{
    inline_annotations::{self, thread},
    kit::{self, AnnotationKind},
    viewer::LineAttachment,
};
use egui::{Align, Frame, Key, Layout, Modifiers, Ui};

impl ChatTurn {
    fn scope_label(&self) -> &'static str {
        match self.source_scope {
            Some(super::SourceScope::Side(SourceSide::Before)) => "Before",
            Some(super::SourceScope::Side(SourceSide::After)) => "After",
            Some(super::SourceScope::QuestionOnly) => "Question only",
            Some(super::SourceScope::VisiblePatchOnly) => "Visible patch only",
            None => "",
        }
    }

    fn attribution(&self, previous: Option<&Self>) -> &str {
        if previous.is_some_and(|m| {
            m.model == self.model && m.model_display_name == self.model_display_name
        }) {
            return self.scope_label();
        }
        &self.model_display_name
    }

    fn chat_scope(&self, ui: &mut Ui) {
        let scope = self.scope_label();
        if !scope.is_empty() {
            ui.weak(scope);
        }
    }
}

fn registry(ui: &Ui) -> std::sync::Arc<super::models::ModelRegistry> {
    ui.ctx()
        .data(|d| {
            d.get_temp::<std::sync::Arc<super::models::ModelRegistry>>(egui::Id::unique(
                "ai-registry",
            ))
        })
        .unwrap_or_default()
}

#[cfg(any(test, feature = "storybook"))]
pub(in crate::ui) fn model_actions(
    ui: &mut Ui,
    selected: &mut usize,
    ready: kit::Readiness,
    models: &super::models::ModelRegistry,
) -> bool {
    actions(ui, selected, ready, models, None)
}

fn actions(
    ui: &mut Ui,
    selected: &mut usize,
    ready: kit::Readiness,
    models: &super::models::ModelRegistry,
    selection: Option<&super::ModelSelection>,
) -> bool {
    let width = ui.available_width();
    if width < 238. {
        return ui
            .vertical(|ui| {
                model_picker(
                    ui,
                    selected,
                    models,
                    &models.registered_cli_models,
                    selection,
                );
                send_actions(ui, models.find(*selected).as_ref(), ready)
            })
            .inner;
    }
    let picker_width = (width - 84. - ui.spacing().item_spacing.x).min(244.);
    ui.allocate_ui(egui::vec2(picker_width, 26.), |ui| {
        model_picker(
            ui,
            selected,
            models,
            &models.registered_cli_models,
            selection,
        );
    });
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        send_actions(ui, models.find(*selected).as_ref(), ready)
    })
    .inner
}

pub(super) fn effort(
    ctx: &Context,
    id: usize,
    models: &super::models::ModelRegistry,
) -> Option<String> {
    effort_override(ctx, id, models).or_else(|| models.efforts.get(&id)?.default.clone())
}

pub(super) fn effort_override(
    ctx: &Context,
    id: usize,
    models: &super::models::ModelRegistry,
) -> Option<String> {
    let options = models.efforts.get(&id)?;
    ctx.data(|d| d.get_temp(egui::Id::unique(("ai-effort", id))))
        .filter(|level| options.levels.contains(level))
}

fn effort_picker(ui: &mut Ui, model: usize, models: &super::models::ModelRegistry) {
    let Some(options) = models.efforts.get(&model) else {
        return;
    };
    let mut selected = effort(ui.ctx(), model, models);
    let previous = selected.clone();
    ui.separator();
    ui.label("Reasoning effort");
    ui.horizontal_wrapped(|ui| {
        if options.default.is_none() && ui.selectable_value(&mut selected, None, "Auto").clicked() {
            ui.close();
        }
        for level in &options.levels {
            if ui
                .selectable_value(&mut selected, Some(level.clone()), level)
                .clicked()
            {
                ui.close();
            }
        }
    });
    if previous != selected {
        let id = egui::Id::unique(("ai-effort", model));
        ui.ctx().data_mut(|d| {
            if let Some(level) = selected.filter(|level| Some(level) != options.default.as_ref()) {
                d.insert_temp(id, level);
            } else {
                d.remove::<String>(id);
            }
        });
    }
}

fn send_actions(
    ui: &mut Ui,
    target: Option<&super::models::ModelProvider>,
    ready: kit::Readiness,
) -> bool {
    kit::primary(
        ui,
        "paper-plane-tilt",
        "Send",
        if target.is_some() {
            ready
        } else {
            kit::Readiness::Empty
        },
    )
}

pub(super) fn model_picker(
    ui: &mut Ui,
    selected: &mut usize,
    models: &super::models::ModelRegistry,
    cli_models: &[super::models::RegisteredCliModel],
    selection: Option<&super::ModelSelection>,
) {
    let name = if *selected == super::NO_MODEL && selection.is_none() {
        "Select model"
    } else {
        models.label(*selected)
    };
    let button = if models.efforts.contains_key(selected) {
        let level = effort(ui.ctx(), *selected, models).unwrap_or_else(|| "Auto".into());
        egui::Button::new((egui::RichText::new(name).strong(), level))
    } else {
        egui::Button::new(name)
    };
    let response = ui
        .add(kit::animated(
            button.truncate().min_size(egui::vec2(0., 26.)),
        ))
        .on_hover_text(
            models
                .find(*selected)
                .map_or_else(|| "AI model".to_owned(), |m| m.description()),
        );
    egui::Popup::menu(&response)
        .width(210.)
        .style(egui::style::StyleModifier::default())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .max_height(ui.spacing().combo_height)
                .show(ui, |ui| {
                    use super::models::ModelProvider;
                    for m in cli_models.iter().cloned().map(ModelProvider::Cli).chain(
                        models
                            .api_models
                            .iter()
                            .filter(|m| m.available())
                            .cloned()
                            .map(ModelProvider::Api),
                    ) {
                        if ui
                            .selectable_value(selected, m.id(), models.picker_label(&m))
                            .on_hover_text(m.description())
                            .clicked()
                            && !models.efforts.contains_key(selected)
                        {
                            ui.close();
                        }
                    }
                });
            effort_picker(ui, *selected, models);
            ui.separator();
            let manage = ui.add(kit::button("Manage AI models…"));
            if manage.clicked() || manage.middle_clicked() {
                let target = if manage.middle_clicked() {
                    crate::ui::command_panel::TabPlacement::NewTab
                } else {
                    crate::ui::command_panel::pointer_placement(ui)
                };
                ui.ctx()
                    .data_mut(|d| d.insert_temp(egui::Id::unique("manage-ai"), Some(target)));
                ui.close();
            }
        });
}

#[derive(Clone, Copy)]
enum Focus {
    Resume,
    AfterQuote,
}

#[derive(Clone, Copy)]
enum Destination {
    Chat,
    Annotation,
}

fn input(
    ui: &mut Ui,
    value: &mut ComposerDraft,
    models: &mut super::models::ModelRegistry,
    destination: Destination,
    focus: Option<Focus>,
) -> (bool, bool, bool) {
    let mut selected = models.resolve_registry_id(value.model.as_ref());
    let old = selected;
    let mut removed = false;
    let controls =
        |ui: &mut Ui, ready| actions(ui, &mut selected, ready, models, value.model.as_ref());
    let (edit, clicked) = match destination {
        Destination::Chat => thread::composer_with_header(
            ui,
            &mut value.text,
            thread::InputMode::Ai("Ask a follow-up…"),
            |ui| removed = super::quotes::pills(ui, &mut value.quotes),
            controls,
        ),
        Destination::Annotation => {
            thread::annotation_question(ui, &mut value.text, "Ask about this code…", controls)
        }
    };
    if focus.is_some() {
        edit.request_focus();
        if matches!(focus, Some(Focus::AfterQuote))
            && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id)
        {
            let end = egui::text::CCursor::new(value.text.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), edit.id);
        }
    }
    let focused = ui.is_enabled() && ui.memory(|m| m.had_focus_last_frame(edit.id));
    let escape = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let shortcut = matches!(destination, Destination::Chat)
        && thread::ask_shortcut(ui, &edit)
        && !value.text.trim().is_empty();
    if old != selected {
        models.remember(selected);
        value.model.clone_from(&models.last_selected);
    }
    let submit = (clicked || shortcut) && models.find(selected).is_some();
    (submit, escape, removed || edit.changed() || old != selected)
}
enum TurnAction {
    Queue(widgets::QueueAction),
    Quote(super::quotes::Quote),
    Source(u64, Option<crate::shell::Excerpt>),
    Pin(u64, usize),
    Replace(u64),
    Retry(u64),
    Cite(u64, std::sync::Arc<crate::exploration::LineLink>),
}
pub(in crate::ui) fn continue_ai_review(ui: &mut Ui) -> bool {
    ui.button("Continue AI review").on_hover_text("Send up to eight more parts of the same source to the same model. Provider charges may apply.").clicked()
}
fn response(
    ui: &mut Ui,
    disclosure: Option<thread::Collapsed>,
    m: &ChatTurn,
    action: &mut Option<TurnAction>,
    layout: Option<(&mut widgets::Rows, widgets::Reflow)>,
) {
    let calls = m.activity.as_ref().map_or(&[][..], |a| a.as_slice());
    widgets::approval(ui, calls, m.status);
    widgets::answer(ui, disclosure, |ui| {
        if layout.is_some() || m.status == RequestStatus::Pending {
            widgets::thinking(ui, &m.thinking, calls, m.status);
        }
        response_body(ui, m, action, layout);
    });
}

fn response_body(
    ui: &mut Ui,
    m: &ChatTurn,
    action: &mut Option<TurnAction>,
    layout: Option<(&mut widgets::Rows, widgets::Reflow)>,
) {
    match m.status {
        RequestStatus::Queued => {
            ui.weak("Queued");
        }
        RequestStatus::Pending => {
            if let Some(body) = &m.streaming {
                let _ = body.show_answer(ui, layout);
            }
        }
        RequestStatus::Cancelled => {
            ui.weak("Cancelled");
        }
        RequestStatus::Failed => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                if m.error.is_empty() {
                    "Request failed. Try another question."
                } else {
                    m.error.as_str()
                },
            );
        }
        RequestStatus::Complete => {
            if !m.thinking.is_empty() && m.answer.trim().is_empty() {
                ui.weak("No final answer received.");
            }
            let inline = layout.is_none();
            if let Some(md) = &m.rendered
                && let Some(link) = md.show_answer(ui, layout)
            {
                *action = Some(TurnAction::Cite(m.id, link));
            }
            if !m.answer.is_empty() {
                if inline {
                    widgets::inline_copy(ui, &m.answer, m.rendered.as_deref());
                } else {
                    kit::HoverActions::for_card(ui).copy(ui, &m.answer, "Copy Markdown");
                }
            }
            for (index, p) in m.proposals.iter().enumerate() {
                if ui.push_id(index, |ui| p.card(ui)).inner {
                    *action = Some(TurnAction::Pin(m.id, index));
                }
            }
            if let Some(r) = &m.revision
                && r.card(ui)
            {
                *action = Some(TurnAction::Replace(m.id));
            }
            if m.next.is_some() {
                if continue_ai_review(ui) {
                    *action = Some(TurnAction::Retry(m.id));
                }
                if let Some(reason) = m.retry_notice {
                    ui.weak(reason);
                }
            }
            if let Some(reason) = m.annotation_notice {
                ui.weak(reason);
            }
        }
    }
    if matches!(m.status, RequestStatus::Failed | RequestStatus::Cancelled) {
        let (label, hint) = if m.revision.is_some() {
            (
                "Retry revision",
                "Resend the question, note text and code to the original model.",
            )
        } else {
            (
                "Retry",
                "Resend the question and matching code to the original model.",
            )
        };
        if ui.add(kit::button(label)).on_hover_text(hint).clicked() {
            *action = Some(TurnAction::Retry(m.id));
        }
        if let Some(reason) = m.retry_notice {
            ui.weak(reason);
        }
    }
}
pub(in crate::ui) fn header(
    ui: &mut Ui,
    layout: crate::ui::tool_dock::ToolDockState,
    tool: Option<super::dock::DockTool>,
    events: &mut Vec<crate::ui::tool_dock::ToolDockEvent>,
) -> ToolTab {
    with(&ui.ctx().clone(), |s| {
        let tool_tabs = &mut s.chat_and_notes.tool_tabs;
        let tool = tool.unwrap_or_else(|| tool_tabs.tool());
        let snapshot = |tool_tabs: &super::ToolTabs<ComposerDraft, ChatTurn>| {
            (
                tool_tabs.selected_tool_tab,
                tool_tabs.chats.iter().filter(|c| c.open).count(),
            )
        };
        let prev = snapshot(tool_tabs);
        let previous_len = tool_tabs.chats.len();
        if let Some(event) = tool_tabs.header(ui, layout, tool, |i| s.live.queued(i)) {
            events.push(event);
        }
        for chat in &mut tool_tabs.chats[previous_len..] {
            chat.input.model = s.chat_and_notes.models.new_chat_model();
        }
        for chat in &mut tool_tabs.chats {
            s.dirty |= std::mem::take(&mut chat.title_changed);
        }
        if prev != snapshot(tool_tabs) {
            s.dirty = true;
        }
        let Some(selected) = tool_tabs.tab(tool) else {
            return tool_tabs.selected_tool_tab;
        };
        if let ToolTab::Chat(i) = selected {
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
            TurnAction::Queue(event) => {
                self.queue_action(event);
                ctx.request_repaint();
            }
            TurnAction::Quote(quote) => self.visit_quote(quote),
            TurnAction::Source(key, excerpt) => {
                let Some(note) = self.chat_and_notes.notes.iter().find(|n| n.key == key) else {
                    return;
                };
                self.jump = Some(note.location.clone());
                self.reveal_code = None;
                self.source_flash = note.location.lines.clone().map(|lines| {
                    let flash = super::SourceFlash {
                        github: false,
                        lines,
                        excerpt,
                        until: None,
                    };
                    (note.location.document.clone(), flash)
                });
            }
            TurnAction::Replace(id) => self.replace_annotation(id),
            TurnAction::Pin(id, index) => self.pin(id, index),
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
        let turn = self.chat_and_notes.turn(id)?;
        let note_key = turn.note_key?;
        let model = turn.model;
        if turn.status != RequestStatus::Complete
            || self.chat_and_notes.models.find(model).is_none()
        {
            return None;
        }
        let note = self
            .chat_and_notes
            .notes
            .iter()
            .find(|n| n.key == note_key)?;
        let doc = self.document.as_ref()?;
        if !doc.matches(&note.location.document)
            || doc.before_path != note.location.document.before_path
        {
            return None;
        }
        let range = Range {
            source_side: doc.view.comparison_side(
                if link.side == reviewable_ai::explore::Side::Before {
                    SourceSide::Before
                } else {
                    SourceSide::After
                },
            ),
            start: link.line,
            end: link.line,
        };
        let destination = Location {
            document: doc.clone(),
            lines: Some(range),
        };
        (destination.destination().address == link.address).then_some(destination)
    }
    pub(super) fn queue_action(&mut self, action: widgets::QueueAction) {
        use widgets::QueueAction::{Cancel, Discard, Edit, Save};
        let (Edit(id) | Save(id) | Discard(id) | Cancel(id)) = action;
        let Some(m) = self
            .chat_and_notes
            .turn(id)
            .filter(|m| m.status == RequestStatus::Queued)
        else {
            return;
        };
        match action {
            Edit(_) => m.edit = Some(m.question.to_string()),
            Discard(_) => m.edit = None,
            Save(_) => {
                if let Some(text) = m.edit.take() {
                    m.question = text.into();
                    self.dirty = true;
                }
            }
            Cancel(_) => self.cancel_queued(id),
        }
    }
    fn chat(&mut self, ui: &mut Ui, i: usize) {
        let visible = self.chat_and_notes.tool_tabs.chats[i]
            .turns
            .partition_point(|m| m.status != RequestStatus::Queued);
        let mut submit = None;
        egui::Panel::bottom("chat-composer")
            .resizable(false)
            .frame(Frame::NONE.inner_margin(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 16.;
                let rows = self.chat_and_notes.tool_tabs.chats[i].turns[visible..]
                    .iter_mut()
                    .map(|m| widgets::Row {
                        id: m.id,
                        question: &m.question,
                        edit: &mut m.edit,
                    });
                if let Some(event) = widgets::queued(ui, rows) {
                    self.queue_action(event);
                    ui.ctx().request_repaint();
                }
                let value = &mut self.chat_and_notes.tool_tabs.chats[i].input;
                let focus = (self.focus_chat.take() == Some(i)).then_some(Focus::AfterQuote);
                let (send, _, changed) = input(
                    ui,
                    value,
                    &mut self.chat_and_notes.models,
                    Destination::Chat,
                    focus,
                );
                self.dirty |= changed;
                if send {
                    submit = Some(std::mem::take(value));
                }
            });
        let mut action = None;
        self.transcript.scroll(ui, |ui, transcript| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 18.;
            let chat = &self.chat_and_notes.tool_tabs.chats[i];
            if chat.turns.is_empty() {
                ui.weak("Ask a question or select code to attach it.");
            }
            transcript.show(
                ui,
                i,
                &chat.turns[..visible],
                self.reveal_chat,
                |ui, _, m, layout| {
                    let r = ui
                        .push_id(m.id, |ui| {
                            if let Some(key) = m.note_key
                                && let Some(note) =
                                    self.chat_and_notes.notes.iter_mut().find(|n| n.key == key)
                            {
                                let card = widgets::ChatAnnotation {
                                    question: &m.question,
                                    source: &note.location.source_label(m.excerpt),
                                    collapsible: m.status == RequestStatus::Complete
                                        || m.streaming.is_some(),
                                };
                                let jump = card
                                    .show(ui, |ui, disclosure| {
                                        m.chat_scope(ui);
                                        response(ui, disclosure, m, &mut action, Some(layout));
                                        if restore(ui, note, self.document.as_ref()) {
                                            self.entry =
                                                Some((key, super::motion::Entry::Restored));
                                            note.dismissed = false;
                                            note.collapsed = false;
                                            self.reveal_code = Some(key);
                                            self.jump = Some(note.location.clone());
                                            self.dirty = true;
                                        }
                                    })
                                    .inner;
                                match jump {
                                    Some(widgets::AnnotationJump::Source) => {
                                        action = Some(TurnAction::Source(key, m.excerpt));
                                    }
                                    Some(widgets::AnnotationJump::Note) => {
                                        self.jump = Some(note.location.clone());
                                        if !note.dismissed {
                                            self.reveal_code = Some(key);
                                            note.collapsed = false;
                                        }
                                    }
                                    None => {}
                                }
                            } else {
                                if let Some(quote) = super::quotes::sent(ui, m) {
                                    action = Some(TurnAction::Quote(quote));
                                }
                                m.chat_scope(ui);
                                response(ui, None, m, &mut action, Some(layout));
                            }
                        })
                        .response;
                    if self.reveal_chat == Some(m.id) {
                        r.scroll_to_me(Some(Align::Center));
                        self.reveal_chat = None;
                    }
                    r
                },
            );
        });
        if let Some(event) = action {
            self.apply_turn(ui.ctx(), event);
        }
        if let Some(input) = submit {
            self.send(ui.ctx(), None, input);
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
            .chat_and_notes
            .notes
            .iter()
            .find(|n| {
                n.location.lines == location.lines
                    && n.location.document.matches(&location.document)
                    && !n.dismissed
                    && n.annotation.is_none()
                    && !self.chat_and_notes.has_turns(n.key)
            })
            .map(|n| n.key);
        let key = key.unwrap_or_else(|| self.chat_and_notes.note(location));
        if let Some(n) = self.chat_and_notes.notes.iter_mut().find(|n| n.key == key) {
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
        self.chat_and_notes
            .notes
            .iter()
            .filter(|n| {
                !n.dismissed
                    && doc.view.path == path
                    && n.location.document.matches(doc)
                    && (n.editing || n.annotation.is_some() || self.chat_and_notes.has_turns(n.key))
            })
            .map(|n| {
                let lines = n.location.lines.as_ref();
                LineAttachment {
                    end_line: lines.map_or(0, |r| r.end),
                    source_side: lines
                        .and_then(|r| r.source_side)
                        .unwrap_or(SourceSide::After),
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
        code.ai_annotations = s.attachments(path);
        code.source_flash = None;
        if let Some((doc, flash)) = &mut s.source_flash
            && doc.view.path == path
            && s.document.as_ref().is_some_and(|d| doc.matches(d))
        {
            // Opening another file or revision may take longer than the flash.
            let now = ctx.input(|i| i.time);
            let remaining = *flash.until.get_or_insert(now + 2.) - now;
            if remaining <= 0. {
                s.source_flash = None;
            } else {
                code.source_flash = Some(flash.clone());
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining));
            }
        }
        super::motion::prepare(ctx, code, &mut s.entry);
        if let Some(key) = s.reveal_code
            && code.ai_annotations.iter().any(|b| b.key == key)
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
pub(in crate::ui) fn ask(ui: &mut Ui, draft: &mut InlineDraft, shortcut: Option<()>) -> bool {
    with(&ui.ctx().clone(), |s| {
        let id = ui.make_persistent_id(("model", draft.editor));
        let mut model = ui
            .data(|d| d.get_temp(id))
            .or_else(|| s.chat_and_notes.annotation_model());
        let mut selected = s.chat_and_notes.models.resolve_registry_id(model.as_ref());
        let old = selected;
        let ready = !draft.body.trim().is_empty() && s.document.is_some();
        let send = actions(
            ui,
            &mut selected,
            if ready {
                kit::Readiness::Ready
            } else {
                kit::Readiness::Empty
            },
            &registry(ui),
            model.as_ref(),
        );
        if old != selected {
            s.chat_and_notes.models.remember(selected);
            model.clone_from(&s.chat_and_notes.models.last_selected);
            s.dirty = true;
        }
        if let Some(selection) = &model {
            ui.data_mut(|d| d.insert_temp(id, selection.clone()));
        }
        if ready
            && (send || shortcut.is_some())
            && s.chat_and_notes.models.find(selected).is_some()
            && let Some(document) = s.document.clone().filter(|d| d.view.path == draft.path)
        {
            let lines = (draft.end_line != 0).then_some(Range {
                source_side: document.view.comparison_side(draft.source_side),
                start: draft.start_line,
                end: draft.end_line,
            });
            let key = s.chat_and_notes.note(Location { document, lines });
            s.entry = Some((key, super::motion::Entry::Submitted));
            if let Some(n) = s.chat_and_notes.notes.last_mut() {
                n.editing = false;
                n.input.model.clone_from(&model);
            }
            s.send_with_excerpt(
                ui.ctx(),
                Some(key),
                ComposerDraft {
                    quotes: vec![],
                    text: std::mem::take(&mut draft.body),
                    model,
                },
                draft.excerpt.take(),
                super::Intent::Question,
            );
            true
        } else {
            false
        }
    })
}
fn paint_highlight(ui: &Ui, rect: egui::Rect, highlight: Option<(u64, f64)>, key: u64) {
    if let Some((target, until)) = highlight
        && target == key
        && ui.input(|i| i.time) < until
    {
        ui.painter().rect_stroke(
            rect,
            0.,
            egui::Stroke::new(2., AnnotationKind::Ai.color(ui)),
            egui::StrokeKind::Inside,
        );
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
}
pub(in crate::ui) fn inline(
    ui: &mut Ui,
    key: u64,
    state: &inline_annotations::InlineAnnotationUi<'_>,
) -> bool {
    with(&ui.ctx().clone(), |s| {
        let Some(n) = s.chat_and_notes.notes.iter_mut().find(|n| n.key == key) else {
            return false;
        };
        let prev = (n.dismissed, n.collapsed);
        let mut turns: Vec<_> = s
            .chat_and_notes
            .tool_tabs
            .chats
            .iter_mut()
            .enumerate()
            .flat_map(|(i, c)| {
                c.turns
                    .iter_mut()
                    .filter(move |m| m.note_key == Some(key))
                    .map(move |m| (i, m))
            })
            .collect();
        turns.sort_by_key(|(_, m)| m.id);
        let mut action = None;
        let mut open = None;
        let mut submit = None;
        widgets::style(ui);
        let mut reply_motion = false;
        let block = AnnotationKind::Ai.show(ui, |ui| {
            let actions = kit::HoverActions::for_card(ui);
            note_header(ui, n, actions, &turns, &mut s.focus, &mut open);

            thread::Collapsed(n.collapsed).show_body(ui, |ui| {
                s.dirty |= n.show_annotation(ui);
                let mut previous = None;
                for (i, m) in &mut turns {
                    let follow_up = n.annotation.is_some() || previous.is_some();
                    if follow_up {
                        ui.separator();
                    }
                    if m.status != RequestStatus::Queued {
                        widgets::user_question(ui, &m.question);
                    }
                    if follow_up {
                        let label = m.attribution(previous);
                        if !label.is_empty() && ui.link(label).clicked() {
                            open = Some((*i, m.id));
                        }
                    }
                    ui.push_id(m.id, |ui| {
                        if m.status == RequestStatus::Queued {
                            let row = widgets::Row {
                                id: m.id,
                                question: &m.question,
                                edit: &mut m.edit,
                            };
                            if let Some(event) = row.inline(ui) {
                                action = Some(TurnAction::Queue(event));
                            }
                        } else {
                            response(ui, None, m, &mut action, None);
                        }
                    });
                    previous = Some(&**m);
                }
                let toggle = thread::ai_footer(
                    ui,
                    actions,
                    n.created,
                    |ui| !n.collapsed && note_reply(ui, actions, n, &turns),
                    |ui| {
                        if let Some(r) = &n.location.lines {
                            let anchor = r.source_side.map_or(thread::Anchor::File, |side| {
                                inline_annotations::saved::anchor(state, side, r.end)
                            });
                            if anchor.link(ui, r.start, r.end) {
                                s.jump = Some(n.location.clone());
                            }
                        } else {
                            ui.strong("Whole file");
                        }
                    },
                );
                if toggle {
                    toggle_reply(n, &mut s.focus);
                }
                reply_motion = thread::Collapsed(!n.editing).show_body(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 16.;
                    let focus = n.editing && !n.collapsed && s.focus == Some(key);
                    if focus {
                        s.focus = None;
                    }
                    n.revision_option(ui);
                    let (send, escape, changed) = input(
                        ui,
                        &mut n.input,
                        &mut s.chat_and_notes.models,
                        Destination::Annotation,
                        focus.then_some(Focus::Resume),
                    );
                    if focus {
                        widgets::reveal_reply(ui);
                    }
                    s.dirty |= changed;
                    if send {
                        submit = Some(ComposerDraft {
                            quotes: vec![],
                            text: std::mem::take(&mut n.input.text),
                            model: n.input.model.clone(),
                        });
                    }
                    if escape {
                        n.revision_target = None;
                    }
                    if submit.is_some() || escape {
                        n.editing = false;
                        ui.ctx().request_repaint();
                    }
                });
            })
        });
        paint_highlight(ui, block.response.rect, s.highlight, key);
        if n.annotation.is_none() && turns.is_empty() && n.dismissed {
            n.dismissed = false;
            n.editing = false;
            n.collapsed = false;
        }
        if prev != (n.dismissed, n.collapsed) || open.is_some() {
            s.dirty = true;
        }
        if let Some((i, id)) = open {
            s.chat_and_notes.tool_tabs.select(ToolTab::Chat(i));
            s.reveal_chat = Some(id);
            s.open = true;
        }
        if let Some(event) = action {
            s.apply_turn(ui.ctx(), event);
        }
        if let Some(input) = submit {
            s.send(ui.ctx(), Some(key), input);
        }
        block.inner || reply_motion
    })
}

fn restore(ui: &mut Ui, note: &LocalNote, current: Option<&super::Document>) -> bool {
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
    n: &mut LocalNote,
    actions: kit::HoverActions,
    turns: &[(usize, &mut ChatTurn)],
    focus: &mut Option<u64>,
    open: &mut Option<(usize, u64)>,
) {
    ui.horizontal_wrapped(|ui| {
        const INDICATOR_SIZE: f32 = 16.;
        ui.set_row_height(24.);
        let right = ui.max_rect().right();
        if n.collapsed {
            // Wrap the byline early so the spinner fits beside its last word.
            ui.set_max_width(
                (ui.available_width() - ui.spacing().item_spacing.x - INDICATOR_SIZE).max(0.),
            );
        }
        if n.annotation.is_some() {
            AnnotationKind::Ai.heading(ui, "Local note");
        } else if let Some((i, m)) = turns.first() {
            thread::provider(ui, AnnotationKind::Ai, "Annotation by");
            if ui
                .link(thread::model_label(ui, &m.model_display_name))
                .clicked()
            {
                *open = Some((*i, m.id));
            }
        } else {
            AnnotationKind::Ai.heading(ui, "Ask AI");
        }
        if n.collapsed {
            ui.expand_to_include_x(right);
            if turns
                .iter()
                .any(|(_, m)| m.status == RequestStatus::Pending)
            {
                ui.add(
                    egui::Spinner::new()
                        .size(INDICATOR_SIZE)
                        .color(AnnotationKind::Ai.color(ui)),
                )
                .accessible_name("Thinking")
                .on_hover_text("Thinking…");
            } else if let Some(id) = n.unread_reply
                && turns.iter().any(|(_, turn)| turn.id == id)
            {
                let (rect, response) =
                    ui.allocate_exact_size(egui::Vec2::splat(INDICATOR_SIZE), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 4., AnnotationKind::Ai.color(ui));
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Status, true, "New reply")
                });
                response.on_hover_text("New reply");
            } else {
                ui.allocate_space(egui::Vec2::splat(INDICATOR_SIZE));
            }
        }
        thread::header_tools(ui, |ui| {
            if widgets::ai_actions(
                ui,
                actions,
                &mut n.collapsed,
                &mut n.dismissed,
                &n.input.text,
            ) {
                n.editing = true;
                *focus = Some(n.key);
            }
        });
        if !n.collapsed {
            n.unread_reply = None;
        }
    });
}

fn note_reply(
    ui: &mut Ui,
    actions: kit::HoverActions,
    n: &LocalNote,
    turns: &[(usize, &mut ChatTurn)],
) -> bool {
    let label = if n.editing && n.annotation.is_none() && turns.is_empty() {
        thread::ReplyButton::CloseDraft
    } else {
        thread::ReplyButton::for_thread(n.editing.then_some(n.input.text.as_str()), &n.input.text)
    };
    widgets::ai_reply(ui, actions, label).1
}

fn toggle_reply(n: &mut LocalNote, focus: &mut Option<u64>) {
    n.editing = !n.editing;
    n.revision_target = None;
    n.collapsed = false;
    if n.editing {
        *focus = Some(n.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_header_tracks_pending_replies_even_with_a_queued_follow_up() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        kit::install_fonts(&ctx);
        let mut state = State::default();
        let chat = &mut state.chat_and_notes;
        let key = chat.note(Location {
            document: super::super::tests::document(),
            lines: None,
        });
        for status in [
            RequestStatus::Complete,
            RequestStatus::Pending,
            RequestStatus::Queued,
        ] {
            let id = chat.submit(Some(key), ComposerDraft::default());
            chat.turn(id).unwrap().status = status;
        }
        chat.notes[0].editing = false;
        let turns = &mut chat.tool_tabs.chats[0].turns;
        turns[0].model_display_name = "Example Local".into();
        let reply = turns[1].id;
        let header = |width, state: &mut State| {
            let chat = &mut state.chat_and_notes;
            let note = &mut chat.notes[0];
            let turns: Vec<_> = chat.tool_tabs.chats[0]
                .turns
                .iter_mut()
                .map(|m| (0, m))
                .collect();
            let mut height = 0.;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                widgets::style(ui);
                note_header(
                    ui,
                    note,
                    kit::HoverActions::for_card(ui),
                    &turns,
                    &mut None,
                    &mut None,
                );
                height = ui.min_rect().height();
            });
            out.textures_delta.clear();
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let indicators: Vec<_> = nodes
                .iter()
                .filter(|(_, node)| node.role() == egui::Role::ProgressIndicator)
                .map(|(_, node)| node.bounds().unwrap())
                .collect();
            if let [spinner] = indicators.as_slice() {
                let model = out
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == "Example Local" => Some(
                            t.galley
                                .rows
                                .last()
                                .unwrap()
                                .rect()
                                .translate(t.pos.to_vec2()),
                        ),
                        _ => None,
                    })
                    .unwrap();
                let gap = spinner.x0 - f64::from(model.right());
                assert!(
                    (0.0..=12.0).contains(&gap)
                        && (spinner.y0..=spinner.y1).contains(&f64::from(model.center().y)),
                    "model {model:?}, spinner {spinner:?}"
                );
            }
            let dot = out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) => Some(circle.center),
                _ => None,
            });
            (indicators, dot, height)
        };
        let answer = || {
            Some((
                "Ready".into(),
                std::sync::Arc::new(super::super::Markdown::parse("Ready")),
            ))
        };
        assert_eq!(header(780., &mut state).0.len(), 0);
        state.complete(reply, answer());
        state.chat_and_notes.notes[0].collapsed = true;
        assert!(header(780., &mut state).1.is_none());
        for width in [780., 222., 126.] {
            state.chat_and_notes.turn(reply).unwrap().status = RequestStatus::Pending;
            let (spinners, dot, height) = header(width, &mut state);
            assert_eq!(spinners.len(), 1);
            assert!(dot.is_none());
            state.complete(reply, answer());
            let (idle, dot, done_height) = header(width, &mut state);
            assert_eq!(idle.len(), 0);
            assert_eq!(height, done_height);
            let spinner = spinners[0];
            let dot = dot.expect("reply finished while collapsed");
            assert!(
                (f64::from(dot.x) - f64::midpoint(spinner.x0, spinner.x1)).abs() < 1.
                    && (f64::from(dot.y) - f64::midpoint(spinner.y0, spinner.y1)).abs() < 1.
            );
            assert_eq!(header(width, &mut state).1, Some(dot));
            state.chat_and_notes.notes[0].collapsed = false;
            header(width, &mut state);
            state.chat_and_notes.notes[0].collapsed = true;
            assert!(header(width, &mut state).1.is_none());
        }
    }

    #[test]
    fn source_scope_cannot_consume_a_model_name_suffix() {
        let mut state = State::default();
        let id = state.chat_and_notes.submit(None, ComposerDraft::default());
        let turn = state.chat_and_notes.turn(id).unwrap();
        turn.model_display_name = "Local · Reviewed side".into();
        turn.source_scope = Some(super::super::SourceScope::Side(SourceSide::Before));
        let bytes = serde_json::to_vec(turn).unwrap();
        let restored: ChatTurn = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.attribution(None), "Local · Reviewed side");
        assert_eq!(restored.attribution(Some(turn)), "Before");
    }

    #[test]
    fn inline_draft_waits_for_reconnect_then_keeps_its_own_model() {
        let ctx = Context::default();
        kit::install_fonts(&ctx);
        let show = |draft: &mut InlineDraft, expected: &str| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ask(ui, draft, None);
            });
            output.textures_delta.clear();
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == expected)), "missing {expected}");
        };
        let update = |name: &str| {
            with(&ctx, |s| {
                let model = s
                    .chat_and_notes
                    .models
                    .register_cli_model(reviewable_ai::CliProvider::Codex, name);
                s.chat_and_notes.models.remember(model);
                ctx.data_mut(|d| {
                    d.insert_temp(
                        egui::Id::unique("ai-registry"),
                        std::sync::Arc::new(s.chat_and_notes.models.clone()),
                    )
                });
            });
        };
        let mut draft = InlineDraft::from_lines("f", 1, 1, SourceSide::After);
        show(&mut draft, "Select model");
        update("large");
        show(&mut draft, "Large");
        draft.body = "Explain this".into();
        update("fast");
        show(&mut draft, "Large");
        let mut fresh = InlineDraft::from_lines("f", 2, 2, SourceSide::After);
        show(&mut fresh, "Fast");
    }

    #[test]
    fn both_ai_composers_send_on_enter_and_insert_newlines_with_shift() {
        for (destination, configured) in [
            (Destination::Chat, false),
            (Destination::Annotation, false),
            (Destination::Chat, true),
            (Destination::Annotation, true),
        ] {
            for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND] {
                let ctx = Context::default();
                kit::install_fonts(&ctx);
                let (mut registry, model) = super::super::models::ModelRegistry::example();
                let mut value = ComposerDraft {
                    model: configured
                        .then_some(super::super::ModelSelection::Api { config_id: model }),
                    text: "question".into(),
                    quotes: vec![],
                };
                let mut sent = false;
                for first in [true, false] {
                    let mut raw = egui::RawInput::default();
                    if !first {
                        raw.events.push(egui::Event::Key {
                            key: Key::Enter,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers,
                        });
                    }
                    ctx.run_ui(raw, |ui| {
                        sent |= input(
                            ui,
                            &mut value,
                            &mut registry,
                            destination,
                            first.then_some(Focus::AfterQuote),
                        )
                        .0;
                    })
                    .drop_without_applying_deltas();
                }
                assert_eq!(sent, configured && !modifiers.shift, "{modifiers:?}");
                assert_eq!(
                    value.text,
                    if modifiers.shift {
                        "question\n"
                    } else {
                        "question"
                    }
                );
            }
        }
    }
}
