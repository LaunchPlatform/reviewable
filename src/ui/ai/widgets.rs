mod queue;
use super::{
    dock::ToolDockState,
    dock::{DetachedTools, DockTool},
};
use crate::symbols::TestVisibility;
use crate::ui::{
    DiffMode,
    inline_annotations::thread::{Collapsed, ReplyButton, collapse_button, green},
    kit::{self, AnnotationKind, HoverActions, accent, action_label},
    tool_dock::ToolDockEvent,
};
use egui::{Align, Frame, Layout, RichText, ScrollArea, Stroke, Ui, vec2};
pub(in crate::ui) use queue::{QueueAction, Row, queued};

// The tab bar and both inspection panes have different UI scopes.
fn visibility_id() -> egui::Id {
    egui::Id::unique("inspection-test-visibility")
}

pub(in crate::ui) fn test_visibility(ui: &Ui) -> TestVisibility {
    ui.data(|data| data.get_temp(visibility_id()))
        .unwrap_or_default()
}

pub(in crate::ui) fn test_filter(ui: &mut Ui) {
    let shown = test_visibility(ui) == TestVisibility::IncludeTests;
    let (color, status, next) = if shown {
        (accent(ui), "shown", TestVisibility::ProductionOnly)
    } else {
        (
            ui.visuals().strong_text_color(),
            "hidden",
            TestVisibility::IncludeTests,
        )
    };
    if kit::choice::toggle(ui, shown.into(), action_label(ui, "flask", "", color))
        .accessible_name("Show tests")
        .on_hover_text(format!(
            "Show tests in Call paths and References\nTests are currently {status}."
        ))
        .clicked()
    {
        ui.data_mut(|data| data.insert_temp(visibility_id(), next));
    }
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub(in crate::ui) enum ToolTab {
    #[default]
    CallPaths,
    References,
    Chat(usize),
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(in crate::ui) struct Chat<I, M> {
    pub(in crate::ui) title: String,
    pub(super) renamed: bool,
    #[serde(skip)]
    pub(super) title_changed: bool,
    pub(in crate::ui) open: bool,
    pub(in crate::ui) input: I,
    pub(in crate::ui) turns: Vec<M>,
}
impl<I: Default, M> Chat<I, M> {
    pub(super) fn rename(&mut self, title: &str) {
        if !title.trim().is_empty() {
            title.trim().clone_into(&mut self.title);
            self.renamed = true;
            self.title_changed = true;
        }
    }

    fn rename_menu(&mut self, response: &egui::Response, index: usize) {
        let id = response.id.with(("rename", index));
        if response.secondary_clicked() {
            response
                .ctx
                .data_mut(|d| d.insert_temp(id, self.title.clone()));
        }
        egui::Popup::context_menu(response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.label(action_label(
                    ui,
                    "pencil-simple",
                    "Rename chat",
                    ui.visuals().text_color(),
                ));
                let mut text = ui
                    .data(|d| d.get_temp::<String>(id))
                    .unwrap_or_else(|| self.title.clone());
                let field = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .char_limit(80)
                        .desired_width(205.),
                );
                if field.changed() {
                    ui.data_mut(|d| d.insert_temp(id, text.clone()));
                }
                let valid = !text.trim().is_empty();
                if ui.add_enabled(valid, kit::button("Rename")).clicked()
                    || valid && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    self.rename(&text);
                    ui.close();
                }
            });
    }

    pub(in crate::ui) fn new(title: String) -> Self {
        Self {
            title,
            renamed: false,
            title_changed: false,
            open: true,
            input: I::default(),
            turns: Vec::new(),
        }
    }
}

// Indices remain stable when tabs close so links can reopen the original chat.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(in crate::ui) struct ToolTabs<I, M> {
    pub(in crate::ui) chats: Vec<Chat<I, M>>,
    pub(in crate::ui) selected_tool_tab: ToolTab,
    /// Last inspection while a chat has focus. Inspection results are window-local.
    #[serde(skip)]
    pub(in crate::ui) inspection: ToolTab,
    pub(in crate::ui) active_chat_index: Option<usize>,
}
impl<I: Default, M> ToolTabs<I, M> {
    pub(in crate::ui) fn select(&mut self, tab: ToolTab) {
        if !matches!(self.selected_tool_tab, ToolTab::Chat(_)) {
            self.inspection = self.selected_tool_tab;
        }
        self.selected_tool_tab = tab;
        if let ToolTab::Chat(i) = tab {
            self.active_chat_index = Some(i);
            self.chats[i].open = true;
        }
    }

    pub(in crate::ui) fn tool(&self) -> DockTool {
        match self.selected_tool_tab {
            ToolTab::Chat(_) => DockTool::Ai,
            _ => DockTool::Inspection,
        }
    }

    pub(in crate::ui) fn tab(&self, tool: DockTool) -> Option<ToolTab> {
        match tool {
            DockTool::Ai => self.active_chat_index.map(ToolTab::Chat),
            DockTool::Inspection if self.tool() == DockTool::Ai => Some(self.inspection),
            DockTool::Inspection => Some(self.selected_tool_tab),
        }
    }

    pub(in crate::ui) fn dock_event(&mut self, event: &ToolDockEvent) {
        match event {
            ToolDockEvent::Expand(DockTool::Ai)
            | ToolDockEvent::Show(DockTool::Ai)
            | ToolDockEvent::DockBack(DockTool::Ai)
            | ToolDockEvent::Stack(_) => {
                if let Some(i) = self.active_chat_index {
                    self.select(ToolTab::Chat(i));
                } else {
                    self.create();
                }
            }
            ToolDockEvent::Expand(DockTool::Inspection)
            | ToolDockEvent::Show(DockTool::Inspection)
            | ToolDockEvent::DockBack(DockTool::Inspection) => {
                if let ToolTab::Chat(_) = self.selected_tool_tab {
                    self.select(self.inspection);
                }
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn create(&mut self) -> usize {
        let i = self.chats.len();
        self.chats.push(Chat::new(format!("Chat {}", i + 1)));
        self.select(ToolTab::Chat(i));
        i
    }

    pub(in crate::ui) fn close(&mut self, i: usize) {
        self.chats[i].open = false;
        if self.active_chat_index == Some(i) {
            self.active_chat_index = self.chats.iter().rposition(|c| c.open);
        }
        if self.selected_tool_tab == ToolTab::Chat(i) {
            self.selected_tool_tab = self
                .active_chat_index
                .map_or(self.inspection, ToolTab::Chat);
        }
    }

    pub(in crate::ui) fn submit(&mut self, turn: M) {
        let i = self.active_chat_index.unwrap_or_else(|| self.create());
        self.chats[i].turns.push(turn);
        self.select(ToolTab::Chat(i));
    }
}

/// Keep measurements for the active, append-only chat outside persisted history.
#[derive(Default)]
pub(in crate::ui) struct Transcript {
    chat: usize,
    width: f32,
    turns: Rows,
    answers: Vec<Rows>,
    dragging: bool,
    at_bottom: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::ui) enum Reflow {
    Measure,
    Drag,
    Settle,
}

#[derive(Default)]
pub(in crate::ui) struct Rows {
    heights: Vec<f32>,
    above: usize,
}

impl Rows {
    /// Each row must occupy one scope (or `push_id`), so skipping it preserves later auto IDs.
    pub(in crate::ui) fn show<T>(
        &mut self,
        ui: &mut Ui,
        items: &[T],
        phase: Reflow,
        mut draw: impl FnMut(&mut Ui, usize, &T, Reflow) -> egui::Response,
    ) {
        self.heights.resize(items.len(), 0.);
        let above = std::mem::take(&mut self.above);
        let mut delta = 0.;
        for (index, (item, height)) in items.iter().zip(&mut self.heights).enumerate() {
            if phase == Reflow::Drag && *height > 0. {
                let rect = egui::Rect::from_min_size(
                    ui.next_widget_position(),
                    vec2(ui.available_width(), *height),
                );
                if !ui.is_rect_visible(rect) {
                    if rect.bottom() < ui.clip_rect().top() {
                        self.above = index + 1;
                    }
                    ui.advance_cursor_after_rect(rect);
                    continue;
                }
            }
            // Account for a skipped turn once, without also compensating for its paragraphs.
            let adjust = phase == Reflow::Settle && index < above;
            let child = if adjust { Reflow::Measure } else { phase };
            let measured = draw(ui, index, item, child).rect.height();
            if adjust {
                delta += *height - measured;
            }
            *height = measured;
        }
        if delta != 0. {
            ui.scroll_with_delta_animation(vec2(0., delta), egui::style::ScrollAnimation::none());
        }
    }
}

impl Transcript {
    pub(in crate::ui) fn scroll(&mut self, ui: &mut Ui, draw: impl FnOnce(&mut Ui, &mut Self)) {
        let area = ScrollArea::vertical()
            .id_salt("turns")
            .stick_to_bottom(true)
            .animated(!self.dragging)
            .show(ui, |ui| draw(ui, self));
        self.at_bottom =
            area.state.clamped_offset().y + area.inner_rect.height() >= area.content_size.y - 0.5;
    }

    pub(in crate::ui) fn show<M>(
        &mut self,
        ui: &mut Ui,
        chat: usize,
        turns: &[M],
        reveal: Option<u64>,
        mut turn: impl FnMut(&mut Ui, usize, &M, (&mut Rows, Reflow)) -> egui::Response,
    ) {
        let width = ui.available_width();
        let same_chat = self.chat == chat && reveal.is_none();
        let phase = if same_chat
            && ui.ctx().dragged_id().is_some()
            && (self.dragging || (width - self.width).abs() > f32::EPSILON)
        {
            Reflow::Drag
        } else if same_chat && self.dragging {
            // ScrollArea applies the corrected offset after measuring the content.
            ui.ctx()
                .request_discard("settle chat scroll position after resize");
            // An explicit scroll delta overrides egui's bottom tracking, including
            // growth in visible rows when the last drag position arrives on release.
            if self.at_bottom {
                Reflow::Measure
            } else {
                Reflow::Settle
            }
        } else {
            Reflow::Measure
        };
        self.dragging = phase == Reflow::Drag;
        self.chat = chat;
        self.width = width;
        self.answers.resize_with(turns.len(), Rows::default);
        self.turns
            .show(ui, turns, phase, |ui, index, message, child| {
                turn(ui, index, message, (&mut self.answers[index], child))
            });
    }
}

pub(in crate::ui) enum AnnotationJump {
    Source,
    Note,
}

pub(in crate::ui) struct ChatAnnotation<'a> {
    pub question: &'a str,
    pub source: &'a str,
    pub collapsible: bool,
}

impl ChatAnnotation<'_> {
    pub(in crate::ui) fn show(
        &self,
        ui: &mut Ui,
        content: impl FnOnce(&mut Ui, Option<Collapsed>),
    ) -> egui::InnerResponse<Option<AnnotationJump>> {
        let kind = AnnotationKind::Ai;
        kind.frame(ui).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            let mut jump = None;
            let actions = HoverActions::for_card(ui);
            let mut disclosure = None;
            let id = ui.make_persistent_id("annotation-answer");
            // Reserve the corner first so long filenames wrap clear of the toggle.
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), ui.spacing().interact_size.y),
                Layout::right_to_left(Align::Min),
                |ui| {
                    // Keep the same space while waiting for the first streamed text.
                    ui.scope(|ui| {
                        if !self.collapsible {
                            ui.set_invisible();
                        }
                        let state = actions.show(ui, |ui| answer_toggle(ui, id));
                        disclosure = self.collapsible.then_some(state);
                    });
                    ui.with_layout(
                        Layout::left_to_right(Align::Center).with_main_wrap(true),
                        |ui| {
                            if ui
                                .link(kind.marker(ui, "Asked in code"))
                                .on_hover_text("Show annotation in code")
                                .clicked()
                            {
                                jump = Some(AnnotationJump::Note);
                            }
                            let short = self
                                .source
                                .rsplit(['/', '\\'])
                                .next()
                                .unwrap_or(self.source);
                            if ui
                                .link(RichText::new(short).underline().color(kind.color(ui)))
                                .on_hover_text(self.source)
                                .clicked()
                            {
                                jump = Some(AnnotationJump::Source);
                            }
                        },
                    );
                },
            );
            user_question(ui, self.question);
            if !matches!(disclosure, Some(Collapsed(true))) {
                ui.add(egui::Separator::default().spacing(1.));
            }
            content(ui, disclosure);
            jump
        })
    }
}

/// The chat copy is independent of the expanded annotation in the code view.
fn answer_toggle(ui: &mut Ui, id: egui::Id) -> Collapsed {
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or_default();
    let (icon, label) = if open {
        ("caret-down", "Collapse answer")
    } else {
        ("caret-right", "Expand answer")
    };
    if kit::icon_button(ui, icon, label).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
        ui.ctx().request_repaint();
    }
    Collapsed(!open)
}

/// Overlay the answer without adding a row or changing Markdown wrapping.
pub(in crate::ui) fn inline_copy(
    ui: &mut Ui,
    text: &str,
    body: Option<&crate::shell::markdown::Markdown>,
) {
    use crate::shell::markdown::Block;
    let mut rect = ui.min_rect();
    rect.max.x = ui.max_rect().right();
    let mut overlay = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("copy-answer")
            .max_rect(rect)
            .layout(Layout::right_to_left(Align::Max)),
    );
    // A short final code block has its own Copy code control at the right edge.
    if matches!(body.and_then(|b| b.0.last()), Some(Block::Line(cell)) if cell.code_block) {
        let spacing = ui.spacing();
        let width = (16. + 2. * spacing.button_padding.x).max(spacing.interact_size.x);
        overlay.add_space(6. + width + spacing.item_spacing.x);
    }
    HoverActions::for_rect(&overlay, rect).copy(&mut overlay, text, "Copy Markdown");
}

pub(in crate::ui) fn answer(
    ui: &mut Ui,
    disclosure: Option<Collapsed>,
    body: impl FnOnce(&mut Ui),
) {
    let Some(collapsed) = disclosure else {
        body(ui);
        return;
    };
    let id = ui.make_persistent_id("annotation-answer");
    ui.push_id("answer-placeholder", |ui| {
        Collapsed(!collapsed.0).show_body(ui, |ui| {
            if kit::icon_button(ui, "dots-three", "Show response").clicked() {
                ui.data_mut(|d| d.insert_temp(id, true));
                ui.ctx().request_repaint();
            }
        });
    });
    collapsed.show_body(ui, body);
}

// A pending decision must remain reachable when the tool history is hidden.
pub(super) fn approval(
    ui: &mut Ui,
    calls: &[std::sync::OnceLock<super::ToolCall>],
    status: super::RequestStatus,
) {
    if status == super::RequestStatus::Pending
        && let Some(call) = calls.iter().rev().find_map(std::sync::OnceLock::get)
        && call.status.get().is_none()
        && let Some(approval) = call.approval.get()
        && approval.decision.get().is_none()
    {
        ui.group(|ui| {
            ui.label(&approval.detail);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Deny").clicked() {
                    let _ = approval.decision.set(false);
                }
                if ui.button("Allow once").clicked() {
                    let _ = approval.decision.set(true);
                }
            });
        });
    }
}

pub(in crate::ui) fn thinking(
    ui: &mut Ui,
    details: &str,
    calls: &[std::sync::OnceLock<super::ToolCall>],
    status: super::RequestStatus,
) {
    let pending = status == super::RequestStatus::Pending;
    let calls = &calls[..calls.partition_point(|slot| slot.get().is_some())];
    if calls.is_empty() && details.is_empty() {
        if pending {
            pending_reply(ui);
        }
        return;
    }
    let title = match calls.last().and_then(std::sync::OnceLock::get) {
        None => "Thinking".into(),
        Some(last) if pending => format!("Thinking · {}", last.name),
        Some(_) if calls.len() == 1 => "Thinking · 1 tool call".into(),
        Some(_) => format!("Thinking · {} tool calls", calls.len()),
    };
    ui.horizontal_top(|ui| {
        if pending {
            ui.spinner();
        }
        // Each turn has its own UI scope. Keep it open as the latest tool changes.
        egui::CollapsingHeader::new(title)
            .id_salt("thinking")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                for call in calls.iter().filter_map(std::sync::OnceLock::get) {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(call.name);
                        match call.status.get().copied() {
                            Some("Rejected") => {
                                ui.colored_label(ui.visuals().error_fg_color, "Rejected")
                            }
                            Some("Result") => ui.weak("Done"),
                            Some(status) => ui.weak(status),
                            None if pending => ui.weak("Running…"),
                            None => ui.weak("Stopped"),
                        };
                    });
                }
                if !details.is_empty() {
                    ui.label(details);
                }
            });
    });
}

pub(in crate::ui) fn pending_reply(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.weak("Thinking…");
    });
}

pub(super) fn question_block<R>(
    ui: &mut Ui,
    question: &str,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let color = accent(ui);
    let block = Frame::new()
        .fill(color.gamma_multiply(0.075))
        // Reserve the copy target even while hidden so hovering never rewraps text.
        .inner_margin(egui::Margin {
            right: 32,
            ..egui::Margin::symmetric(10, 6)
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        });
    let rect = block.response.rect;
    ui.painter()
        .vline(rect.left() + 1., rect.y_range(), Stroke::new(2., color));
    let slot = egui::Align2::RIGHT_TOP.anchor_size(
        rect.right_top() - vec2(4., 0.),
        vec2(kit::COMPACT_SIZE, rect.height().min(34.)),
    );
    let mut controls = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(Layout::right_to_left(Align::Center)),
    );
    controls.spacing_mut().button_padding = vec2(3., 3.);
    HoverActions::for_rect(&controls, rect).copy(&mut controls, question, "Copy question");
    block.inner
}

pub(super) fn question_label(ui: &Ui, question: &str) -> egui::Label {
    egui::Label::new(RichText::new(question).size(14.).color(accent(ui)))
}

pub(in crate::ui) fn user_question(ui: &mut Ui, question: &str) {
    question_block(ui, question, |ui| {
        ui.add(question_label(ui, question).wrap())
    });
}

pub(in crate::ui) fn title_bar(
    ui: &mut Ui,
    state: ToolDockState,
    tool: DockTool,
) -> Option<ToolDockEvent> {
    ui.horizontal(|ui| {
        ui.set_height(31.);
        ui.spacing_mut().item_spacing.x = 4.;
        let actions = HoverActions::for_title_bar(ui);
        let draggable = !state.expanded && state.windows == DetachedTools::None;
        let start = ui.cursor().left();
        if draggable {
            // Keep the heading in place when the grip appears.
            ui.add_space(18.);
        }
        let title = ui
            .add(egui::Label::new(RichText::new(tool.name()).strong().size(16.)).selectable(false));
        if draggable {
            let mut rect = title.rect.expand2(vec2(3., 4.));
            rect.set_left(start);
            let grip = ui
                .interact(
                    rect,
                    ui.make_persistent_id("panel-grip"),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_text(if state.top.is_some() {
                    "Drag above or below to reorder"
                } else {
                    "Drag the other toolbar icon here to stack"
                });
            grip.dnd_set_drag_payload(tool);
            actions.show(ui, |ui| paint_grip(ui, &grip));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            panel_buttons(ui, state, tool, actions)
        })
        .inner
    })
    .inner
}

fn paint_grip(ui: &Ui, grip: &egui::Response) {
    let rect = grip.rect;
    let amount = kit::interaction(ui, grip.id, (grip.hovered() || grip.dragged()).into());
    let color = ui
        .visuals()
        .weak_text_color()
        .lerp_to_gamma(accent(ui), amount);
    for y in [-5., 0., 5.] {
        for x in [3., 8.] {
            ui.painter().circle_filled(
                egui::pos2(rect.left() + x, rect.center().y + y),
                1.45,
                color,
            );
        }
    }
}

fn panel_buttons(
    ui: &mut Ui,
    state: ToolDockState,
    tool: DockTool,
    actions: HoverActions,
) -> Option<ToolDockEvent> {
    let button = |ui: &mut Ui, icon: &str, fallback: &str, tip: &str| {
        actions.show(ui, |ui| kit::compact_icon_button(ui, icon, fallback, tip))
    };
    if state.windows.contains(tool) {
        return button(ui, "arrow-square-in", "↙", "Dock back")
            .clicked()
            .then_some(ToolDockEvent::DockBack(tool));
    }
    let mut event = None;
    let hide = if tool == DockTool::Ai {
        "Hide AI"
    } else {
        "Hide Inspection"
    };
    if button(ui, "x", "×", hide).clicked() {
        event = Some(ToolDockEvent::Hide);
    }
    let (icon, hint, action) = if state.expanded {
        (
            "corners-in",
            "Restore workspace layout",
            ToolDockEvent::Restore,
        )
    } else {
        (
            "corners-out",
            if tool == DockTool::Ai {
                "Expand AI"
            } else {
                "Expand Inspection"
            },
            ToolDockEvent::Expand(tool),
        )
    };
    if button(ui, icon, "□", hint).clicked() {
        event = Some(action);
    }
    let pop = if tool == DockTool::Ai {
        "Detach AI"
    } else {
        "Detach Inspection"
    };
    if button(ui, "arrow-square-out", "↗", pop).clicked() {
        event = Some(ToolDockEvent::PopOut(tool));
    }
    event
}

impl<I: Default, M> ToolTabs<I, M> {
    pub(in crate::ui) fn header(
        &mut self,
        ui: &mut Ui,
        state: ToolDockState,
        tool: DockTool,
        queued: impl Fn(usize) -> bool,
    ) -> Option<ToolDockEvent> {
        if tool == DockTool::Ai && self.active_chat_index.is_none() {
            self.create();
        }
        let event = title_bar(ui, state, tool);
        ui.separator();
        self.tabs(ui, tool, queued);
        ui.separator();
        ui.add_space(5.);
        event
    }
    fn tabs(&mut self, ui: &mut Ui, tool: DockTool, queued: impl Fn(usize) -> bool) {
        let narrow = ui.available_width() < 245.;
        let icons_only = ui.available_width() < 165.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if narrow { 6. } else { 14. };
            if tool == DockTool::Inspection {
                for (tab, title, short) in [
                    (ToolTab::CallPaths, "Call paths", "Paths"),
                    (ToolTab::References, "References", "Refs"),
                ] {
                    let label = if icons_only {
                        ""
                    } else if narrow {
                        short
                    } else {
                        title
                    };
                    if self
                        .tab_button(ui, label, tab)
                        .on_hover_text(title)
                        .clicked()
                    {
                        self.select(tab);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), test_filter);
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let created = kit::icon_button(ui, "plus", "New chat").clicked();
                if created {
                    self.create();
                }
                let previous = ui.make_persistent_id("last-active-chat");
                let changed = ui.data_mut(|d| {
                    std::mem::replace(
                        d.get_temp_mut_or_default::<Option<usize>>(previous),
                        self.active_chat_index,
                    )
                }) != self.active_chat_index;
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    vec2(width, 36.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ScrollArea::horizontal()
                            .id_salt("chats")
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 6.;
                                for i in 0..self.chats.len() {
                                    if !self.chats[i].open {
                                        continue;
                                    }
                                    let r = self.tab_button(ui, &self.chats[i].title, ToolTab::Chat(i));
                                    self.chats[i].rename_menu(&r, i);
                                    if r.clicked() {
                                        self.select(ToolTab::Chat(i));
                                    }
                                    let close = ui
                                        .add_enabled(!queued(i),egui::Button::new("×").frame(false))
                                        .on_disabled_hover_text("Wait for queued questions or cancel them before closing this chat.")
                                        .on_hover_text("Close chat");
                                    if (created || changed) && self.active_chat_index == Some(i) {
                                        close.scroll_to_me(None);
                                    }
                                    if close.clicked() {
                                        self.close(i);
                                    }
                                    ui.add_space(8.);
                                }
                            });
                    },
                );
            });
        });
    }
    fn tab_button(&self, ui: &mut Ui, title: &str, tab: ToolTab) -> egui::Response {
        let selected =
            self.tab(DockTool::Inspection) == Some(tab) || self.tab(DockTool::Ai) == Some(tab);
        let active = matches!(tab,ToolTab::Chat(i) if self.active_chat_index==Some(i));
        let color = if selected {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().text_color()
        };
        let title: egui::WidgetText = match tab {
            ToolTab::CallPaths => action_label(ui, "path", title, color).into(),
            ToolTab::References => action_label(ui, "list-magnifying-glass", title, color).into(),
            ToolTab::Chat(_) => RichText::new(title).size(14.).color(color).into(),
        };
        let button = egui::Button::new(title)
            .frame(false)
            .min_size(vec2(0., 34.));
        if active {
            let (rect, _) = ui.allocate_exact_size(vec2(9., 10.), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 4., green(ui));
        }
        let response = ui.add(button);
        if selected {
            ui.painter().hline(
                response.rect.x_range(),
                response.rect.bottom(),
                Stroke::new(2., accent(ui)),
            );
        }
        response
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ToolbarEvent {
    Ask,
}

pub(in crate::ui) struct Title<'a> {
    pub path: &'a str,
    pub notice: &'a str,
    pub change: Option<&'a crate::git::ChangedFile>,
}

fn change_label(ui: &Ui, props: &Title<'_>) -> (egui::text::LayoutJob, String) {
    use crate::git::FileListMark;
    use crate::ui::inline_annotations::thread::red;
    let path = props.path;
    let mut suffix = egui::text::LayoutJob::default();
    let mut detail = path.to_owned();
    if let Some(file) = props.change {
        let mark = file.status.chars().next().unwrap_or('?');
        let (kind, tint) = match mark {
            'A' => ("Added", green(ui)),
            'D' => ("Deleted", red(ui)),
            'R' => ("Renamed", accent(ui)),
            'C' => ("Copied", accent(ui)),
            'M' => ("Modified", ui.visuals().warn_fg_color),
            'T' => ("Type changed", accent(ui)),
            'U' => ("Unmerged", red(ui)),
            _ => ("Changed", accent(ui)),
        };
        detail = format!("{kind} · {path}");
        if let Some(old) = &file.old_path {
            detail.push_str("\nFrom ");
            detail.push_str(old);
        }
        let mut add = |text: &str, color| {
            suffix.append(
                text,
                6.,
                egui::TextFormat::simple(egui::FontId::monospace(13.), color),
            );
        };
        add(&mark.to_string(), tint);
        match file.stat.list_mark() {
            Some(FileListMark::Counts { added, removed }) => {
                add(&added, green(ui));
                add(&removed, red(ui));
            }
            Some(FileListMark::Marker(label)) => add(label, ui.visuals().text_color()),
            None => {}
        }
    }
    (suffix, detail)
}

pub(in crate::ui) fn title(ui: &mut Ui, props: &Title<'_>) {
    use crate::ui::file_icons::{self, EntryKind};
    let path = props.path;
    let icon = file_icons::file_icon(path, EntryKind::File);
    let (glyph, color) = file_icons::icon_glyph_and_color(ui, icon);
    let family = egui::FontFamily::Name(file_icons::SETI_FAMILY.into());
    if ui.available_width() > 90. && ui.fonts(|f| f.definitions().families.contains_key(&family)) {
        ui.label(
            RichText::new(glyph.to_string())
                .font(egui::FontId::new(19., family))
                .color(color),
        );
    }
    let (mut suffix, mut detail) = change_label(ui, props);
    let available = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(16.),
                ui.visuals().text_color(),
            )
            .size()
            .x
    };
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let mut stats = ui.painter().layout_job(suffix.clone());
    if !suffix.text.is_empty() {
        detail.push('\n');
        detail.push_str(&suffix.text);
    }
    if !props.notice.is_empty() {
        detail.push('\n');
        detail.push_str(props.notice);
    }
    let previous = props
        .change
        .filter(|file| file.status.starts_with('R'))
        .and_then(|file| file.old_path.as_deref());
    let preferred = previous.map_or_else(
        || measure(filename),
        |old| measure(old) + measure(crate::ui::sidebar::RENAME_ARROW) + measure(path),
    );
    if preferred + stats.size().x + gap > available && suffix.sections.len() > 1 {
        suffix.sections.truncate(1);
        suffix
            .text
            .truncate(suffix.sections[0].byte_range.end.into());
        stats = ui.painter().layout_job(suffix);
    }
    let show_stats = props.change.is_some() && available >= stats.size().x + gap + 28.;
    let room = if show_stats {
        available - stats.size().x - gap
    } else {
        available
    };
    let rename = previous.map(|old| crate::ui::sidebar::rename_title(old, path, room, measure));
    let name = if let Some(title) = rename.as_deref() {
        title
    } else if measure(path) <= room {
        path
    } else {
        filename
    };
    if room > 10. {
        ui.allocate_ui_with_layout(
            vec2(room.min(measure(name) + 2.), 24.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(egui::Label::new(RichText::new(name).size(16.)).truncate())
                    .on_hover_text(&detail);
            },
        );
    }
    if show_stats {
        let (rect, response) = ui.allocate_exact_size(stats.size(), egui::Sense::hover());
        ui.painter()
            .galley(rect.min, stats, ui.visuals().text_color());
        response.on_hover_text(&detail);
    }
    if !props.notice.is_empty() && ui.available_width() > 75. {
        ui.add(egui::Label::new(RichText::new(props.notice).weak()).truncate())
            .on_hover_text(props.notice);
    }
}

#[cfg(any(test, feature = "storybook"))]
pub(in crate::ui) fn toolbar(
    ui: &mut Ui,
    props: &Title<'_>,
    mode: Option<&mut DiffMode>,
) -> Option<ToolbarEvent> {
    document_toolbar(
        ui,
        props,
        &mut crate::ui::tab_bar::HistoryControls::default(),
        mode,
        None,
    )
}

pub(in crate::ui) fn document_header(
    ui: &mut Ui,
    props: &Title<'_>,
    history: &mut crate::ui::tab_bar::HistoryControls<'_>,
    mode: Option<&mut DiffMode>,
    preview: Option<(&mut bool, &mut bool)>,
) -> Option<ToolbarEvent> {
    ui.scope(|ui| {
        style(ui);
        egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                document_toolbar(ui, props, history, mode, preview)
            })
            .inner
    })
    .inner
}

pub(in crate::ui) fn document_toolbar(
    ui: &mut Ui,
    props: &Title<'_>,
    history: &mut crate::ui::tab_bar::HistoryControls<'_>,
    mode: Option<&mut DiffMode>,
    preview: Option<(&mut bool, &mut bool)>,
) -> Option<ToolbarEvent> {
    history.narrow_preview(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(30.);
        let narrow = ui.available_width() < 410.;
        if narrow {
            ui.spacing_mut().item_spacing.x = 2.;
        }
        history.show(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = if narrow { 2. } else { 4. };
            ui.spacing_mut().button_padding.x = if narrow { 3. } else { 6. };
            ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
            history.show_modes(ui);
            // Reserve space for the filename when Markdown diffs have all four actions.
            let compact = preview.is_some() && mode.is_some() && ui.available_width() < 360.;
            let ask = if compact || ui.available_width() < 220. {
                ""
            } else {
                "Ask AI"
            };
            let clicked = ui
                .add(kit::button(AnnotationKind::Ai.marker(ui, ask)))
                .accessible_name("Ask AI")
                .on_hover_text("Ask AI")
                .clicked();
            if preview.is_some() || mode.is_some() {
                ui.separator();
            }
            match (mode, preview) {
                (Some(current), Some((active, linked))) => {
                    use crate::settings::MarkdownMode::*;
                    let selected = if *active {
                        if *linked { Linked } else { Preview }
                    } else if *current == DiffMode::Split {
                        Split
                    } else {
                        Unified
                    };
                    let room = ui.available_width();
                    for (view, icon) in [
                        (Split, "columns"),
                        (Unified, "rectangle"),
                        (Linked, "code"),
                        (Preview, "eye"),
                    ] {
                        let label = view.label();
                        let button = if room < 430. {
                            kit::choice::button(
                                ui,
                                (view == selected).into(),
                                kit::icon_control(icon, label, 16.),
                            )
                        } else if room < 540. {
                            kit::choice::button(ui, (view == selected).into(), label)
                        } else {
                            kit::choice::button(
                                ui,
                                (view == selected).into(),
                                mode_label(ui, icon, label),
                            )
                        };
                        if kit::describe(
                            ui.add(button.min_size(vec2(if narrow { 25. } else { 30. }, 30.))),
                            label,
                        )
                        .clicked()
                        {
                            crate::ui::pulls::file_preview::remember_mode(ui.ctx(), view);
                            *active = matches!(view, Linked | Preview);
                            *linked = view == Linked;
                            if view != Preview {
                                *current = if view == Split {
                                    DiffMode::Split
                                } else {
                                    DiffMode::Unified
                                };
                            }
                        }
                    }
                }
                (None, Some((active, _))) => {
                    let (icon, label) = if *active {
                        ("code", "Source")
                    } else {
                        ("eye", "Preview")
                    };
                    if ui
                        .add(
                            kit::choice::button(ui, false.into(), mode_label(ui, icon, label))
                                .min_size(vec2(0., 30.)),
                        )
                        .clicked()
                    {
                        *active = !*active;
                    }
                }
                (Some(current), None) => mode_buttons(ui, current),
                _ => {}
            }
            let room = ui.available_width();
            if room > 10. {
                ui.allocate_ui_with_layout(
                    vec2(room, 30.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                        title(ui, props);
                    },
                );
            }
            clicked.then_some(ToolbarEvent::Ask)
        })
        .inner
    })
    .inner
}

pub(in crate::ui) fn mode_label(ui: &Ui, icon: &str, label: &'static str) -> egui::Atoms<'static> {
    let mut atoms = egui::Atoms::new(label);
    if let Some((glyph, font)) = kit::phosphor_icon(icon)
        && ui.fonts(|fonts| fonts.definitions().families.contains_key(&font.family))
    {
        // Text atoms would include the private-use glyph in the accessible name.
        atoms.push_left(egui::Atom::paint(
            egui::Vec2::splat(font.size),
            move |ui, args| {
                ui.painter().text(
                    args.rect.center(),
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    font.clone(),
                    args.fallback_text_color,
                );
            },
        ));
    }
    atoms
}

fn mode_buttons(ui: &mut Ui, current: &mut DiffMode) {
    let room = ui.available_width();
    for mode in [DiffMode::Split, DiffMode::Unified] {
        let split = mode == DiffMode::Split;
        let selected = (*current == mode).into();
        let label = if split { "Split" } else { "Unified" };
        let button = if room < 170. {
            let icon = if split { "columns" } else { "rectangle" };
            kit::choice::button(ui, selected, kit::icon_control(icon, label, 16.))
                .min_size(vec2(30., 30.))
        } else if room < 255. {
            kit::choice::button(ui, selected, label).min_size(vec2(0., 30.))
        } else {
            kit::choice::button(ui, selected, mode.button_label(ui))
                .min_size(vec2(if split { 66. } else { 84. }, 30.))
        };
        let response = kit::describe(ui.add(button), label);
        if response.clicked() {
            *current = mode;
        }
    }
}

pub(in crate::ui) fn style(ui: &mut Ui) {
    ui.spacing_mut().button_padding = vec2(8., 5.);
    ui.spacing_mut().item_spacing.y = 5.;
    ui.style_mut()
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.));
    ui.style_mut()
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.));
    if ui.visuals().dark_mode {
        let v = ui.visuals_mut();
        v.panel_fill = egui::Color32::from_rgb(17, 20, 25);
        v.window_fill = egui::Color32::from_rgb(22, 26, 32);
        v.widgets.inactive.bg_fill = egui::Color32::from_rgb(37, 51, 68);
        v.override_text_color = Some(egui::Color32::from_rgb(220, 225, 233));
    }
}

pub(in crate::ui) fn ai_actions(
    ui: &mut Ui,
    actions: HoverActions,
    collapsed: &mut bool,
    dismissed: &mut bool,
    draft: &str,
) -> bool {
    actions.show(ui, |ui| collapse_button(ui, collapsed));
    *dismissed |= actions.discard(ui, "Dismiss annotation");
    // A hidden editor can only be opened or resumed from the header.
    if *collapsed && ai_reply(ui, actions, ReplyButton::for_thread(None, draft)).1 {
        *collapsed = false;
        return true;
    }
    false
}

pub(in crate::ui) fn reveal_reply(ui: &Ui) {
    // A short scroll can finish before the expanding card creates enough
    // scrollable space at the end of the document.
    let duration = ui.style().animation_time.max(crate::ui::JUMP_SECS);
    ui.scroll_to_rect_animation(
        ui.min_rect(),
        None,
        egui::style::ScrollAnimation::duration(duration),
    );
}

pub(in crate::ui) fn ai_reply(
    ui: &mut Ui,
    actions: HoverActions,
    label: ReplyButton,
) -> (egui::Response, bool) {
    let reply = label.show(ui, actions);
    let activated = reply.clicked()
        || ui.memory(|m| m.had_focus_last_frame(reply.id))
            && ui.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
            });
    (reply, activated)
}

#[test]
fn title_buttons_work_from_the_keyboard_without_hover() {
    use egui::{Event, Key};
    let ctx = egui::Context::default();
    kit::install_fonts(&ctx);
    let mut state = ToolDockState::default();
    state.pop_out(DockTool::Ai);
    let frame = |events| {
        let mut event = None;
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                event = title_bar(ui, state, DockTool::Ai);
            },
        )
        .drop_without_applying_deltas();
        event
    };
    let key = |key| {
        [true, false]
            .map(|pressed| Event::Key {
                key,
                pressed,
                physical_key: None,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .to_vec()
    };
    frame(vec![]);
    frame(key(Key::Tab));
    frame(vec![Event::PointerGone]);
    assert_eq!(
        frame(key(Key::Enter)),
        Some(ToolDockEvent::DockBack(DockTool::Ai))
    );
}

#[test]
fn dock_icon_finishes_fading_between_window_repaints() {
    let ctx = egui::Context::default();
    kit::install_fonts(&ctx);
    let mut state = ToolDockState::default();
    state.pop_out(DockTool::Ai);
    let glyph = kit::phosphor_icon("arrow-square-in").unwrap().0;
    let mut time = 0.;
    let mut frame = |pos| {
        time += 1. / 60.;
        let mut input = egui::RawInput {
            time: Some(time),
            viewport_id: DockTool::Ai.viewport(),
            events: vec![egui::Event::PointerMoved(pos)],
            ..Default::default()
        };
        input
            .viewports
            .insert(input.viewport_id, egui::ViewportInfo::default());
        let output = ctx.run_ui(input, |ui| {
            title_bar(ui, state, DockTool::Ai);
        });
        let opacity = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains(glyph) => {
                    Some(t.fallback_color.a())
                }
                _ => None,
            })
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        opacity
    };
    let outside = egui::pos2(100., 100.);
    let inside = egui::pos2(100., 15.);
    assert_eq!(frame(outside), 0);
    let first = frame(inside);
    assert!(first > 0 && first < 255);
    for _ in 0..12 {
        frame(inside);
    }
    assert_eq!(frame(inside), 255, "adjacent window reset the fade");
    let leaving = frame(outside);
    assert!(leaving > 0 && leaving < 255);
    for _ in 0..12 {
        frame(outside);
    }
    assert_eq!(frame(outside), 0);
}
