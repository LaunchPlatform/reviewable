//! Shared line annotation frame and conversation layout for PRs and Storybook.
use crate::ui::kit;
use egui::{Align, Color32, Frame, Layout, RichText, Stroke, Ui};

pub(in crate::ui) fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(143, 195, 255)
    } else {
        Color32::from_rgb(22, 85, 164)
    }
}

pub(in crate::ui) fn icon_label(
    ui: &Ui,
    name: &str,
    label: &str,
    color: Color32,
) -> egui::WidgetText {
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

pub(in crate::ui) fn card(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().window_fill())
        .stroke(Stroke::new(1., accent(ui).gamma_multiply(0.55)))
        .corner_radius(5)
        .inner_margin(10)
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ReplyRow {
    Button,
    Editor,
}

pub(in crate::ui) enum ReplyTransition {
    Stable,
    Animating,
    Opened,
}

/// Reveal the live editor so it can accept keystrokes from the first frame.
pub(in crate::ui) fn reply_row(
    ui: &mut Ui,
    mode: ReplyRow,
    contents: impl FnOnce(&mut Ui),
) -> ReplyTransition {
    let open = matches!(mode, ReplyRow::Editor);
    let id = ui.scope_id().with("reply-row");
    let progress =
        ui.ctx()
            .animate_bool_with_easing(id, open, egui::emath::easing::quadratic_in_out);
    let compact = ui.spacing().interact_size.y;
    let (expanded, previous) = ui
        .data(|data| data.get_temp::<(f32, f32)>(id))
        .unwrap_or((compact, progress));
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt("reply-row"));
    if progress < 1. && open {
        let mut clip = row.max_rect();
        clip.set_height(egui::lerp(compact..=expanded, progress));
        row.shrink_clip_rect(clip);
        row.multiply_opacity(progress);
    } else if !open && progress > 0. {
        row.multiply_opacity(1. - progress);
    }
    contents(&mut row);
    let mut rect = row.min_rect();
    let expanded = if open { rect.height() } else { expanded };
    let animating = (open && progress < 1.) || (!open && progress > 0.);
    if animating {
        rect.set_height(egui::lerp(compact..=expanded, progress));
    }
    ui.advance_cursor_after_rect(rect);
    ui.data_mut(|data| data.insert_temp(id, (expanded, progress)));
    if animating {
        ReplyTransition::Animating
    } else if open && previous < 1. {
        ReplyTransition::Opened
    } else {
        ReplyTransition::Stable
    }
}

pub(in crate::ui) fn reply_button(ui: &mut Ui, label: &str) -> egui::Response {
    if ui.available_width() > 195. {
        ui.button(icon_label(ui, "chat-circle", label, accent(ui)))
    } else {
        kit::icon_button(ui, "chat-circle", label)
    }
}

pub(in crate::ui) fn collapse_button(ui: &mut Ui, collapsed: &mut bool) {
    let (icon, tip) = if *collapsed {
        ("caret-right", "Expand thread")
    } else {
        ("caret-down", "Collapse thread")
    };
    if kit::icon_button(ui, icon, tip).clicked() {
        *collapsed = !*collapsed;
    }
}

/// The caller owns the open state. egui remembers the measured body height.
pub(in crate::ui) struct Collapsed(pub bool);

impl Collapsed {
    /// Returns whether the document should reuse this intermediate height.
    pub(in crate::ui) fn show_body(self, ui: &mut Ui, body: impl FnOnce(&mut Ui)) -> bool {
        let id = ui.scope_id().with("annotation-body");
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, !self.0);
        state.set_open(!self.0);
        let progress = state.openness(ui.ctx());
        state.show_body_unindented(ui, body);
        progress > 0. && progress < 1.
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct HoverActions(f32);

impl HoverActions {
    pub(in crate::ui) fn for_rect(ui: &Ui, rect: egui::Rect) -> Self {
        let id = ui.scope_id().with("annotation-actions");
        Self(ui.ctx().animate_bool(id, ui.rect_contains_pointer(rect)))
    }

    pub(in crate::ui) fn for_card(ui: &Ui) -> Self {
        Self::for_rect(ui, ui.response().rect)
    }

    // Preserve layout, tab order and the parent card's own opacity.
    pub(in crate::ui) fn show<R>(self, ui: &mut Ui, button: impl FnOnce(&mut Ui) -> R) -> R {
        if ui.memory(|m| m.has_focus(ui.next_auto_id())) {
            return button(ui);
        }
        let previous = ui.opacity();
        ui.multiply_opacity(self.0);
        let result = button(ui);
        ui.set_opacity(previous);
        result
    }

    pub(in crate::ui) fn dismiss(self, ui: &mut Ui) -> bool {
        self.show(ui, |ui| kit::icon_button(ui, "x", "Dismiss annotation"))
            .clicked()
    }
}

pub(in crate::ui) struct ThreadResponse {
    pub toggle: bool,
    pub animating: bool,
}

pub(in crate::ui) enum Part {
    Header(egui::Rect),
    Body,
    Replies,
}

pub(in crate::ui) enum Action {
    Hidden,
    Available,
    Busy,
}

pub(in crate::ui) struct Controls {
    pub collapsed: bool,
    pub resolved: bool,
    pub action: Action,
    pub show_replies: bool,
}

pub(in crate::ui) fn annotation<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    card(ui)
        .outer_margin(egui::Margin::symmetric(4, 2))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            content(ui)
        })
        .inner
}

/// The caller owns the resolution state until its provider confirms the change.
pub(in crate::ui) fn show(
    ui: &mut Ui,
    controls: &mut Controls,
    mut content: impl FnMut(&mut Ui, Part),
) -> ThreadResponse {
    let mut toggle = false;
    let animating = annotation(ui, |ui| {
        let actions = |ui: &mut Ui| {
            collapse_button(ui, &mut controls.collapsed);
            if matches!(controls.action, Action::Busy) {
                ui.spinner();
            } else if matches!(controls.action, Action::Available) {
                let (icon, label) = if controls.resolved {
                    ("arrow-counter-clockwise", "Reopen")
                } else {
                    ("check-circle", "Resolve")
                };
                toggle = if ui.available_width() < 92. {
                    kit::icon_button(ui, icon, label).clicked()
                } else {
                    ui.button(icon_label(
                        ui,
                        icon,
                        label,
                        ui.visuals().strong_text_color(),
                    ))
                    .clicked()
                };
            } else if controls.resolved {
                ui.weak("Resolved");
            }
        };
        // Reserve actions first so a long handle or date wraps inside the card.
        let action_width = if ui.available_width() >= 510. {
            132.
        } else {
            64.
        };
        // Limit the root hover area to the header and its own body.
        let height_id = ui.scope_id().with("root-height");
        let mut rect = ui.available_rect_before_wrap();
        rect.set_height(
            ui.data(|data| data.get_temp::<f32>(height_id))
                .unwrap_or_default(),
        );
        ui.horizontal(|ui| {
            let width = (ui.available_width() - action_width - ui.spacing().item_spacing.x).max(0.);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 24.),
                Layout::left_to_right(Align::Center).with_main_wrap(true),
                |ui| content(ui, Part::Header(rect)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), actions);
        });
        let mut bottom = ui.min_rect().bottom();
        let animating = Collapsed(controls.collapsed).show_body(ui, |ui| {
            content(ui, Part::Body);
            bottom = ui.min_rect().bottom();
            if controls.show_replies {
                ui.indent("thread", |ui| content(ui, Part::Replies));
            }
        });
        let height = bottom.min(ui.min_rect().bottom()) - rect.top();
        ui.data_mut(|data| data.insert_temp(height_id, height));
        animating
    });
    ThreadResponse { toggle, animating }
}

pub(in crate::ui) fn provider(ui: &mut Ui, icon: &str, name: &str, kind: &str) {
    ui.label(icon_label(ui, icon, name, ui.visuals().strong_text_color()));
    ui.label(kind);
}

pub(in crate::ui) fn author(
    ui: &mut Ui,
    handle: &str,
    link: Option<&str>,
    texture: Option<egui::TextureId>,
) {
    avatar(ui, handle, texture);
    if let Some(link) = link {
        ui.hyperlink_to(handle, link);
    } else {
        ui.strong(handle);
    }
}

pub(in crate::ui) fn avatar(ui: &mut Ui, handle: &str, texture: Option<egui::TextureId>) {
    let size = egui::Vec2::splat(24.);
    if let Some(id) = texture {
        ui.add(egui::Image::new((id, size)).corner_radius(12.))
            .on_hover_text(handle);
    } else {
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        let center = rect.center();
        ui.painter()
            .circle_filled(center, 12., ui.visuals().faint_bg_color);
        let color = ui.visuals().weak_text_color();
        ui.painter()
            .circle_filled(center - egui::vec2(0., 4.), 3.5, color);
        ui.painter().rect_filled(
            egui::Rect::from_center_size(center + egui::vec2(0., 4.), egui::vec2(13., 6.)),
            3.,
            color,
        );
        response.on_hover_text(handle);
    }
}
#[derive(Clone, Copy)]
pub(in crate::ui) enum Readiness {
    Empty,
    Ready,
}

pub(in crate::ui) fn primary(ui: &mut Ui, icon: &str, label: &str, ready: Readiness) -> bool {
    let button = egui::Button::new(icon_label(ui, icon, label, ui.visuals().extreme_bg_color))
        .min_size(egui::vec2(84., 26.))
        .fill(accent(ui));
    ui.add_enabled(matches!(ready, Readiness::Ready), button)
        .clicked()
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum InputMode<'a> {
    #[cfg(feature = "storybook")]
    New(&'a str),
    Agent(&'a str),
    Edit {
        id: egui::Id,
        original: &'a str,
    },
}

// Keep the model and actions inside the same border as the editable text.
pub(in crate::ui) fn composer<R>(
    ui: &mut Ui,
    draft: &mut String,
    mode: InputMode<'_>,
    actions: impl FnOnce(&mut Ui, Readiness) -> R,
) -> (egui::Response, R) {
    Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            let input = egui::TextEdit::multiline(draft)
                .frame(Frame::NONE)
                .desired_width(f32::INFINITY)
                .desired_rows(2);
            let edit = match mode {
                InputMode::Agent(hint) => {
                    egui::ScrollArea::vertical()
                        .id_salt("agent-input")
                        .max_height(120.)
                        .show(ui, |ui| ui.add(input.hint_text(hint)))
                        .inner
                }
                #[cfg(feature = "storybook")]
                InputMode::New(hint) => ui.add(input.hint_text(hint)),
                InputMode::Edit { id, .. } => {
                    let filter = egui::EventFilter {
                        escape: true,
                        ..input.get_event_filter()
                    };
                    let input = input.id(id).event_filter(filter).hint_text("Edit comment…");
                    egui::ScrollArea::vertical()
                        .id_salt(("body", id))
                        .max_height(120.)
                        .show(ui, |ui| ui.add(input))
                        .inner
                }
            };
            let ready = if draft.trim().is_empty()
                || matches!(mode, InputMode::Edit { original, .. } if draft == original)
            {
                Readiness::Empty
            } else {
                Readiness::Ready
            };
            (edit, ui.horizontal(|ui| actions(ui, ready)).inner)
        })
        .inner
}

pub(in crate::ui) fn actions(ui: &mut Ui, single: &str, ready: Readiness) -> Option<super::Action> {
    ui.with_layout(
        Layout::right_to_left(Align::Center).with_main_wrap(true),
        |ui| {
            if primary(ui, "plus", "Add to review", ready) {
                return Some(super::Action::Pending);
            }
            let fill = if ui.visuals().dark_mode {
                Color32::from_rgb(36, 62, 91)
            } else {
                Color32::from_rgb(221, 237, 255)
            };
            let direct = egui::Button::new(icon_label(
                ui,
                "paper-plane-tilt",
                single,
                ui.visuals().strong_text_color(),
            ))
            .min_size(egui::vec2(84., 26.))
            .fill(fill);
            if ui
                .add_enabled(matches!(ready, Readiness::Ready), direct)
                .clicked()
            {
                return Some(super::Action::Direct);
            }
            None
        },
    )
    .inner
}
pub(in crate::ui) fn green(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(113, 221, 185)
    } else {
        Color32::from_rgb(11, 110, 83)
    }
}

pub(in crate::ui) fn red(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 160, 156)
    } else {
        Color32::from_rgb(168, 50, 54)
    }
}

pub(in crate::ui) enum Anchor {
    Deleted,
    Added,
    Original,
    Review,
}

impl Anchor {
    pub(super) fn label(self, ui: &Ui, start: u32, end: u32) -> (RichText, &'static str) {
        let (prefix, color, hint) = match self {
            Self::Added => ("Added line", green(ui), "Highlight added lines"),
            Self::Deleted => ("Deleted line", red(ui), "Show original line in Split"),
            Self::Original => ("Original line", accent(ui), "Show original line in Split"),
            Self::Review => ("Line", accent(ui), "Highlight review line"),
        };
        let label = if start < end {
            format!("{prefix}s {start}–{end}")
        } else {
            format!("{prefix} {end}")
        };
        (RichText::new(label).strong().color(color), hint)
    }

    pub(in crate::ui) fn link(self, ui: &mut Ui, start: u32, end: u32) -> bool {
        let (label, hint) = self.label(ui, start, end);
        ui.link(label).on_hover_text(hint).clicked()
    }
}
