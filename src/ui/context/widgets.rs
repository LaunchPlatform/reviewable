use crate::ui::{
    DiffMode,
    context::panel::ContextEvent,
    kit,
    review::thread::{HoverActions, ReplyButton, accent, collapse_button, green, icon_label},
};
use egui::{Align, Frame, Layout, RichText, ScrollArea, Stroke, Ui, vec2};
#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize, serde::Serialize, Default)]
pub(in crate::ui) enum Tab {
    #[default]
    Paths,
    References,
    Chat(usize),
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(in crate::ui) struct Chat<I, M> {
    pub(in crate::ui) title: String,
    pub(in crate::ui) open: bool,
    pub(in crate::ui) input: I,
    pub(in crate::ui) messages: Vec<M>,
}
impl<I: Default, M> Chat<I, M> {
    pub(in crate::ui) fn new(title: String) -> Self {
        Self {
            title,
            open: true,
            input: I::default(),
            messages: Vec::new(),
        }
    }
}

// Indices remain stable when tabs close. History reopens the original session.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(in crate::ui) struct Sessions<I, M> {
    pub(in crate::ui) chats: Vec<Chat<I, M>>,
    pub(in crate::ui) selected: Tab,
    pub(in crate::ui) active: Option<usize>,
}
impl<I: Default, M> Sessions<I, M> {
    pub(in crate::ui) fn select(&mut self, tab: Tab) {
        self.selected = tab;
        if let Tab::Chat(i) = tab {
            self.active = Some(i);
            self.chats[i].open = true;
        }
    }

    pub(in crate::ui) fn create(&mut self) -> usize {
        let i = self.chats.len();
        self.chats.push(Chat::new(format!("Chat {}", i + 1)));
        self.select(Tab::Chat(i));
        i
    }

    pub(in crate::ui) fn close(&mut self, i: usize) {
        self.chats[i].open = false;
        if self.active == Some(i) {
            self.active = self.chats.iter().rposition(|c| c.open);
        }
        if self.selected == Tab::Chat(i) {
            self.selected = self.active.map_or(Tab::References, Tab::Chat);
        }
    }

    pub(in crate::ui) fn submit(&mut self, message: M) {
        let i = self.active.unwrap_or_else(|| self.create());
        self.chats[i].messages.push(message);
        self.select(Tab::Chat(i));
    }
}

pub(in crate::ui) fn bubble(ui: &mut Ui, question: &str) {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        Frame::new()
            .inner_margin(12)
            .corner_radius(10)
            .fill(ui.visuals().widgets.inactive.bg_fill)
            .show(ui, |ui| {
                ui.add(egui::Label::new(question).wrap());
            });
    });
}

impl<I: Default, M> Sessions<I, M> {
    pub(in crate::ui) fn header(
        &mut self,
        ui: &mut Ui,
        expansion: crate::ui::context::panel::PanelExpansion,
    ) -> Option<ContextEvent> {
        let mut event = None;
        ui.horizontal(|ui| {
            ui.set_height(31.);
            ui.label(RichText::new("Context").strong().size(16.));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::icon_button(ui, "x", "Hide context").clicked() {
                    event = Some(ContextEvent::Hide);
                }

                let (icon, hint) = if matches!(
                    expansion,
                    crate::ui::context::panel::PanelExpansion::Expanded
                ) {
                    ("corners-in", "Restore split view")
                } else {
                    ("corners-out", "Expand context")
                };
                if kit::icon_button(ui, icon, hint).clicked() {
                    event = Some(
                        if matches!(
                            expansion,
                            crate::ui::context::panel::PanelExpansion::Expanded
                        ) {
                            ContextEvent::Restore
                        } else {
                            ContextEvent::Expand
                        },
                    );
                }
                ui.menu_button("History", |ui| {
                    for i in (0..self.chats.len()).rev() {
                        if ui.button(&self.chats[i].title).clicked() {
                            self.select(Tab::Chat(i));
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.separator();
        self.tabs(ui);
        ui.separator();
        ui.add_space(18.);
        event
    }
    fn tabs(&mut self, ui: &mut Ui) {
        let narrow = ui.available_width() < 480.;
        let icons_only = ui.available_width() < 280.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if narrow { 6. } else { 14. };
            for (tab, title, short) in [
                (Tab::Paths, "Call paths", "Paths"),
                (Tab::References, "References", "Refs"),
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let created = kit::icon_button(ui, "plus", "New chat").clicked();
                if created {
                    self.create();
                }
                let previous = ui.make_persistent_id("last-active-chat");
                let changed = ui.data_mut(|d| {
                    std::mem::replace(
                        d.get_temp_mut_or_default::<Option<usize>>(previous),
                        self.active,
                    )
                }) != self.active;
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
                                    let r = self.tab_button(ui, &self.chats[i].title, Tab::Chat(i));
                                    if r.clicked() {
                                        self.select(Tab::Chat(i));
                                    }
                                    let close = ui
                                        .add(egui::Button::new("×").frame(false))
                                        .on_hover_text("Close chat");
                                    if (created || changed) && self.active == Some(i) {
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
    fn tab_button(&self, ui: &mut Ui, title: &str, tab: Tab) -> egui::Response {
        let selected = self.selected == tab;
        let active = matches!(tab,Tab::Chat(i) if self.active==Some(i));
        let color = if selected {
            ui.visuals().strong_text_color()
        } else {
            ui.visuals().text_color()
        };
        let title = match tab {
            Tab::Paths => icon_label(ui, "path", title, color),
            Tab::References => icon_label(ui, "list-magnifying-glass", title, color),
            Tab::Chat(_) => RichText::new(title).size(14.).color(color).into(),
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

pub(in crate::ui) fn toolbar(
    ui: &mut Ui,
    path: &str,
    notice: &str,
    mode: Option<&mut DiffMode>,
) -> bool {
    let narrow = ui.available_width() < 415.;
    let label = |ui: &mut Ui| {
        ui.add(egui::Label::new(RichText::new(path).size(16.)).truncate())
            .on_hover_text(path);
        if !notice.is_empty() {
            ui.weak(notice);
        }
    };
    if narrow {
        label(ui);
    }
    ui.horizontal(|ui| {
        ui.set_height(30.);
        if !narrow {
            let reserved = if mode.is_some() { 270. } else { 104. };
            let layout = if notice.is_empty() {
                Layout::left_to_right(Align::Center)
            } else {
                Layout::top_down(Align::Min)
            };
            ui.allocate_ui_with_layout(vec2(ui.available_width() - reserved, 30.), layout, label);
        }
        buttons(ui, mode)
    })
    .inner
}

fn buttons(ui: &mut Ui, mut mode: Option<&mut DiffMode>) -> bool {
    let mut ask = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.spacing_mut().button_padding.x = 6.;
        if ui
            .button(icon_label(ui, "sparkle", "Ask AI", accent(ui)))
            .clicked()
        {
            ask = true;
        }
        let Some(current) = mode.take() else {
            return;
        };
        for mode in [DiffMode::Split, DiffMode::Unified] {
            let split = mode == DiffMode::Split;
            let selected = *current == mode;
            let button = egui::Button::new(mode.button_label(ui))
                .frame(selected)
                .min_size(vec2(if split { 66. } else { 84. }, 30.));
            let response = ui.add(button);
            if response.clicked() {
                *current = mode;
            }
            if selected {
                ui.painter().hline(
                    response.rect.shrink(3.).x_range(),
                    response.rect.bottom() - 1.,
                    Stroke::new(2., accent(ui)),
                );
            }
        }
    });
    ask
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

pub(in crate::ui) fn agent_frame(ui: &Ui) -> Frame {
    crate::ui::review::thread::card(ui).stroke(Stroke::new(1., green(ui).gamma_multiply(0.5)))
}

/// Keep the controls together even when the model or line range wraps.
pub(in crate::ui) fn agent_actions(
    ui: &mut Ui,
    actions: HoverActions,
    collapsed: &mut bool,
    dismissed: &mut bool,
    label: ReplyButton,
) -> bool {
    agent_buttons(ui, actions, collapsed, dismissed, label).1
}

pub(in crate::ui) fn agent_buttons(
    ui: &mut Ui,
    actions: HoverActions,
    collapsed: &mut bool,
    dismissed: &mut bool,
    label: ReplyButton,
) -> (egui::Response, bool) {
    let buttons = |ui: &mut Ui, collapsed: &mut bool| {
        let reply = label.show(ui, actions);
        let dismiss = actions.dismiss(ui);
        actions.show(ui, |ui| collapse_button(ui, collapsed));
        (reply, dismiss)
    };

    // Measure without registering focusable controls. A right-to-left layout
    // would put Collapse first in the Tab order.
    let layout = Layout::left_to_right(Align::Center);
    let mut measure = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(ui.max_rect())
            .layout(layout)
            .sizing_pass()
            .invisible(),
    );
    let mut measuring_collapsed = *collapsed;
    buttons(&mut measure, &mut measuring_collapsed);
    let width = measure.min_size().x;
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
    let (reply, dismiss) = ui
        .allocate_ui_with_layout(measure.min_size(), layout, |ui| buttons(ui, collapsed))
        .inner;
    *dismissed |= dismiss;
    let activated = reply.clicked()
        || ui.memory(|m| m.had_focus_last_frame(reply.id))
            && ui.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
            });
    (reply, activated)
}
