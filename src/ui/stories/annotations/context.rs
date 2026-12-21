//! Context is a local interaction study. The story owns all chats and navigation.
use super::{
    Conversation, DiffMode, MODELS, Mode, REVIEW, SOURCE, Source, Story, StoryState, View, accent,
    card, code_line, collapse_button, green, kit,
};
use crate::ui::{call_path::CallPathView, fixtures};
use egui::{Align, Color32, Frame, Layout, RichText, ScrollArea, Stroke, Ui, vec2};

mod inspection;

pub(in crate::ui::stories) fn stories() -> Vec<Story> {
    let story = |name, make| Story {
        group: "Context",
        name,
        make,
    };
    vec![
        story("Reference filters", || {
            Box::new(Preview::new(Tab::References))
        }),
        story("Caller navigation", || Box::new(Preview::new(Tab::Paths))),
        story("Linked chat", || Box::new(Preview::new(Tab::Chat(0)))),
        story("Dismissed annotation", || {
            let mut preview = Preview::new(Tab::Chat(0));
            preview.inline.dismissed = true;
            Box::new(preview)
        }),
        story("Expanded chat", || {
            let mut preview = Preview::new(Tab::Chat(0));
            preview.layout = Pane::Expanded;
            Box::new(preview)
        }),
    ]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Paths,
    References,
    Chat(usize),
}
#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Docked,
    Expanded,
    Hidden,
}

const EXPLANATION: &str = "Cloning gives the caller its own tree while keeping the cached tree available for the next lookup.";
const ANSWER: &str =
    "The key is a blob ID. Editing the file changes its ID, so the old entry won’t match.";

struct Chat {
    title: String,
    open: bool,
    input: Conversation,
    messages: Vec<Message>,
}
struct Message {
    question: String,
    model: &'static str,
    inline: bool,
}
impl Chat {
    fn new(title: String) -> Self {
        Self {
            title,
            open: true,
            input: Conversation::default(),
            messages: Vec::new(),
        }
    }
}

// Indices remain stable when tabs close. History reopens the original session.
struct Sessions {
    chats: Vec<Chat>,
    selected: Tab,
    active: Option<usize>,
}
impl Sessions {
    fn select(&mut self, tab: Tab) {
        self.selected = tab;
        if let Tab::Chat(i) = tab {
            self.active = Some(i);
            self.chats[i].open = true;
        }
    }

    fn create(&mut self) -> usize {
        let i = self.chats.len();
        self.chats.push(Chat::new(format!("Chat {}", i + 1)));
        self.select(Tab::Chat(i));
        i
    }

    fn close(&mut self, i: usize) {
        self.chats[i].open = false;
        if self.active == Some(i) {
            self.active = self.chats.iter().rposition(|c| c.open);
        }
        if self.selected == Tab::Chat(i) {
            self.selected = self.active.map_or(Tab::References, Tab::Chat);
        }
    }

    fn submit(&mut self, message: Message) {
        let i = self.active.unwrap_or_else(|| self.create());
        self.chats[i].messages.push(message);
        self.select(Tab::Chat(i));
    }
}

struct Preview {
    sessions: Sessions,
    layout: Pane,
    inline: Conversation,
    view: View,
    inspection: inspection::Inspection,
    reveal_chat: bool,
    reveal_code: bool,
}
impl Preview {
    fn new(selected: Tab) -> Self {
        Self {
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
        }
    }

    fn panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_height(31.);
            ui.label(RichText::new("Context").strong().size(16.));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::icon_button(ui, "x", "Hide context").clicked() {
                    self.layout = Pane::Hidden;
                }
                let expanded = self.layout == Pane::Expanded;
                let (icon, hint) = if expanded {
                    ("corners-in", "Restore split view")
                } else {
                    ("corners-out", "Expand context")
                };
                if kit::icon_button(ui, icon, hint).clicked() {
                    self.layout = if expanded {
                        Pane::Docked
                    } else {
                        Pane::Expanded
                    };
                }
                ui.menu_button("History", |ui| {
                    for i in (0..self.sessions.chats.len()).rev() {
                        if ui.button(&self.sessions.chats[i].title).clicked() {
                            self.sessions.select(Tab::Chat(i));
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.separator();
        self.sessions.tabs(ui);
        ui.separator();
        ui.add_space(18.);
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
                    if input.agent_input(ui, "Ask a follow-up…", "Submit").1 {
                        let message = Message {
                            question: std::mem::take(&mut input.draft),
                            model: input.model,
                            inline: false,
                        };
                        self.sessions.submit(message);
                    }
                });
            ScrollArea::vertical()
                .id_salt("messages")
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 20.;
                    match i {
                        0 => {
                            bubble(ui, "Why clone the tree here?");
                            self.event(ui);
                        }
                        1 => {
                            bubble(ui, "When does the parser run?");
                            ui.label("A cache miss falls through to parse(id) on line 45.");
                        }
                        _ => {}
                    }
                    let chat = &self.sessions.chats[i];
                    if i >= 2 && chat.messages.is_empty() {
                        ui.weak("Ask here or use the inline reply.");
                    }
                    for message in &chat.messages {
                        bubble(ui, &message.question);
                        ui.horizontal(|ui| {
                            ui.strong(message.model);
                            if message.inline
                                && ui.link(RichText::new("cache.rs:43").underline()).clicked()
                            {
                                self.reveal_code = true;
                            }
                        });
                        ui.label(ANSWER);
                    }
                });
        });
        if self.reveal_code {
            self.layout = Pane::Docked;
            self.inspection.location = None;
            self.inline.collapsed = false;
            ui.ctx().request_repaint();
        }
    }

    fn event(&mut self, ui: &mut Ui) {
        let frame = card(ui)
            .inner_margin(14)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke);
        let response = frame
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(super::icon_label(
                        ui,
                        "sparkle",
                        "Agent annotated",
                        ui.visuals().strong_text_color(),
                    ));
                    if ui
                        .link(RichText::new("cache.rs:43").color(green(ui)).underline())
                        .clicked()
                    {
                        self.reveal_code = true;
                    }
                });
                ui.label(EXPLANATION);
                if self.inline.dismissed && ui.link("Restore in code").clicked() {
                    self.inline.dismissed = false;
                    self.reveal_code = true;
                }
            })
            .response;
        if std::mem::take(&mut self.reveal_chat) {
            response.scroll_to_me(Some(Align::Center));
        }
    }
}

fn bubble(ui: &mut Ui, question: &str) {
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

impl Sessions {
    fn tabs(&mut self, ui: &mut Ui) {
        let narrow = ui.available_width() < 450.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = if narrow { 6. } else { 14. };
            for (tab, title) in [
                (Tab::Paths, if narrow { "Paths" } else { "Call paths" }),
                (Tab::References, if narrow { "Refs" } else { "References" }),
            ] {
                if self.tab_button(ui, title, tab).clicked() {
                    self.select(tab);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let created = kit::icon_button(ui, "plus", "New chat").clicked();
                if created {
                    self.create();
                }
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
                                    if created && self.active == Some(i) {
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
        let title = if selected {
            RichText::new(title).size(14.).strong()
        } else {
            RichText::new(title).size(14.)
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
impl StoryState for Preview {
    fn ui(&mut self, ui: &mut Ui) {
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
            v.panel_fill = Color32::from_rgb(17, 20, 25);
            v.window_fill = Color32::from_rgb(22, 26, 32);
            v.widgets.inactive.bg_fill = Color32::from_rgb(37, 51, 68);
            v.override_text_color = Some(Color32::from_rgb(220, 225, 233));
        }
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
            } else if ui.available_width() < 415. {
                ui.label("src/cache.rs");
                ui.horizontal(|ui| self.diff_buttons(ui));
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("src/cache.rs").size(16.));
                    self.diff_buttons(ui);
                });
            }
            if self.layout == Pane::Hidden && ui.button("Show context").clicked() {
                self.layout = Pane::Docked;
            }
        });
    }

    fn diff_buttons(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 6.;
            if ui
                .button(super::icon_label(ui, "sparkle", "Ask AI", accent(ui)))
                .clicked()
            {
                self.inline.dismissed = false;
                self.inline.collapsed = false;
                self.inline.mode = Mode::Editing;
                self.reveal_code = true;
            }
            for mode in [DiffMode::Split, DiffMode::Unified] {
                let split = mode == DiffMode::Split;
                let selected = self.view.split == split;
                let button = egui::Button::new(mode.button_label(ui))
                    .frame(selected)
                    .min_size(vec2(if split { 66. } else { 84. }, 30.));
                let response = ui.add(button);
                if response.clicked() {
                    self.view.split = split;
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
                            self.annotation(ui);
                            ui.add_space(8.);
                        }
                    }
                }
            });
    }

    fn annotation(&mut self, ui: &mut Ui) {
        let prev = self.inline.mode;
        let turns = self.inline.turns.len();
        let inset = if ui.available_width() > 550. { 36 } else { 0 };
        card(ui)
            .outer_margin(egui::Margin {
                left: inset,
                ..egui::Margin::ZERO
            })
            .stroke(Stroke::new(1., green(ui).gamma_multiply(0.5)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.;
                let width = ui.available_width();
                ui.horizontal_wrapped(|ui| {
                    if width < 405. {
                        self.view.line_label(ui, REVIEW, 43);
                    } else {
                        self.view.header(ui, Source::Agent, REVIEW, 43);
                    }
                    if self.view.reveal.take().is_some() {
                        self.reveal_code = true;
                    }
                    if ui.link(RichText::new(MODELS[0]).underline()).clicked() {
                        self.sessions.select(Tab::Chat(0));
                        self.layout = Pane::Docked;
                        self.reveal_chat = true;
                    }
                    if width < 600. {
                        ui.add_space(ui.available_rect_before_wrap().width().max(0.));
                    } else {
                        ui.add_space((ui.available_rect_before_wrap().width() - 205.).max(0.));
                    }
                    if !self.inline.collapsed {
                        if prev == Mode::Editing {
                            if ui.button("Close reply").clicked() {
                                self.inline.mode = Mode::Read;
                            }
                        } else if self.inline.reply_button(ui).clicked() {
                            self.inline.mode = Mode::Editing;
                        }
                    }
                    collapse_button(ui, &mut self.inline.collapsed);
                    if kit::icon_button(ui, "x", "Dismiss annotation").clicked() {
                        self.inline.dismissed = true;
                    }
                });
                if !self.inline.collapsed {
                    ui.separator();
                    ui.label(EXPLANATION);
                    ui.spacing_mut().item_spacing.y = 18.;
                    ui.add_space(9.);
                    self.inline.show(ui, REVIEW, prev);
                }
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
        preview.sessions.select(Tab::References);
        click(&mut preview, "Claude Sonnet 4");
        assert_eq!(preview.sessions.selected, Tab::Chat(0));
    }

    #[test]
    fn switching_diff_modes_preserves_the_inline_draft() {
        use super::super::tests::click;
        let mut preview = Preview::new(Tab::References);
        click(&mut preview, "Close reply");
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
