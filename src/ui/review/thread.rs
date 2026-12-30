//! Shared line annotation frame and conversation layout for PRs and Storybook.
pub(in crate::ui) use crate::ui::kit::annotation_inset;
use crate::ui::kit::{
    self, AnnotationKind, HoverActions, Readiness, accent, action_label, primary,
};
use egui::{Align, Color32, Frame, Layout, RichText, Ui};

#[derive(Clone, Copy)]
pub(in crate::ui) enum ReplyRow {
    Closed,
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
    let (expanded, previous) = ui
        .data(|data| data.get_temp::<(f32, f32)>(id))
        .unwrap_or((0., progress));
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt("reply-row"));
    if progress < 1. && open {
        let mut clip = row.max_rect();
        clip.set_height(expanded * progress);
        row.shrink_clip_rect(clip);
        row.multiply_opacity(progress);
    }
    contents(&mut row);
    let mut rect = row.min_rect();
    let expanded = if open { rect.height() } else { expanded };
    let animating = (open && progress < 1.) || (!open && progress > 0.);
    if animating {
        rect.set_height(expanded * progress);
    }
    if open || animating {
        ui.advance_cursor_after_rect(rect);
    }
    ui.data_mut(|data| data.insert_temp(id, (expanded, progress)));
    if animating {
        ReplyTransition::Animating
    } else if open && previous < 1. {
        ReplyTransition::Opened
    } else {
        ReplyTransition::Stable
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

#[derive(Clone, Copy)]
struct BodyMotion {
    frame: u64,
    progress: f32,
    height: f32,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct Collapsed(pub bool);

impl Collapsed {
    /// Clip the whole discussion, including the gap under the header. Report
    /// intermediate measurements to the document without starting a second resize.
    pub(in crate::ui) fn show_body(self, ui: &mut Ui, body: impl FnOnce(&mut Ui)) -> bool {
        let id = ui.scope_id().with("annotation-body");
        let frame = ui.ctx().cumulative_frame_nr();
        let target = if self.0 { 0. } else { 1. };
        let duration = ui.style().animation_time;
        // A pane that wasn't painted may have changed state in another view.
        let previous = ui
            .data(|d| d.get_temp::<BodyMotion>(id))
            .filter(|m| frame <= m.frame + 1 && duration > 0.);
        let progress = previous.map_or(target, |m| {
            if m.frame == frame {
                return m.progress;
            }
            let step = ui.input(|i| i.stable_dt) / duration;
            m.progress + (target - m.progress).clamp(-step, step)
        });
        let moving = (progress - target).abs() > f32::EPSILON;
        if moving {
            ui.ctx().request_repaint();
        }
        let mut height = previous.map_or(0., |m| m.height);
        if progress > 0. {
            let gap = ui.spacing().item_spacing.y;
            let fraction = egui::emath::easing::quadratic_in_out(progress);
            let visible = |height: f32| (height + gap) * fraction - gap;
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt("annotation-body"));
            if progress < 1. {
                let mut clip = child.clip_rect();
                clip.max.y = clip
                    .bottom()
                    .min(child.max_rect().top() + visible(height).max(0.));
                child.set_clip_rect(clip);
            }
            if self.0 {
                let opacity = child.opacity();
                child.disable();
                child.set_opacity(opacity);
            }
            body(&mut child);
            let mut rect = child.min_rect();
            height = rect.height();
            if visible(height) < 0. {
                ui.add_space(visible(height));
            } else {
                rect.set_height(visible(height));
                ui.advance_cursor_after_rect(rect);
            }
        }
        ui.data_mut(|d| {
            d.insert_temp(
                id,
                BodyMotion {
                    frame,
                    progress,
                    height,
                },
            )
        });
        moving || previous.is_some_and(|m| (m.progress - progress).abs() > f32::EPSILON)
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ReplyButton {
    Reply,
    Resume,
    Close,
    CloseDraft,
}

impl ReplyButton {
    pub(in crate::ui) fn for_thread(open: Option<&str>, paused: &str) -> Self {
        if open.is_some() {
            Self::Close
        } else if !paused.is_empty() {
            Self::Resume
        } else {
            Self::Reply
        }
    }

    pub(in crate::ui) fn show(self, ui: &mut Ui, actions: HoverActions) -> egui::Response {
        let (icon, tip) = match self {
            Self::Reply => ("arrow-bend-up-left", "Reply"),
            Self::Resume => ("arrow-bend-up-left", "Resume draft"),
            Self::Close => ("x-circle", "Close reply and keep draft"),
            Self::CloseDraft => ("x-circle", "Close and keep draft"),
        };
        actions.show(ui, |ui| kit::icon_button(ui, icon, tip))
    }
}

pub(in crate::ui) struct ThreadResponse {
    pub toggle: bool,
    pub animating: bool,
}

pub(in crate::ui) enum Part {
    Header,
    Reply(HoverActions),
    Details(HoverActions),
    Body(HoverActions),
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
    pub indent_replies: bool,
}

pub(in crate::ui) fn annotation<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    AnnotationKind::Review.show(ui, content).inner
}

/// Reserve the same right-aligned space even while the controls are hidden.
/// On narrow cards the controls wrap onto their own row below the byline.
pub(in crate::ui) fn header_tools(ui: &mut Ui, tools: impl FnOnce(&mut Ui)) {
    if ui.available_rect_before_wrap().width() < 280. {
        ui.end_row();
    }
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_rect_before_wrap().width().max(0.), 24.),
        Layout::right_to_left(Align::Center).with_main_wrap(true),
        tools,
    );
}

/// A wrapping row leaves its cursor immediately after the last line, even
/// when earlier lines filled the entire card.
pub(in crate::ui) fn body_text(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> egui::Rect {
    ui.horizontal_wrapped(|ui| {
        ui.label(text);
        ui.cursor()
    })
    .inner
}

pub(in crate::ui) fn review_text(ui: &mut Ui, text: &str) -> egui::Rect {
    body_text(ui, RichText::new(text).strong())
}

pub(in crate::ui) fn ai_footer(
    ui: &mut Ui,
    tail: egui::Rect,
    actions: HoverActions,
    created: Option<jiff::Timestamp>,
    location: impl FnMut(&mut Ui),
) {
    let time = created.map(|created| crate::shell::ReviewTime {
        created,
        url: String::new(),
    });
    footer(ui, tail, actions, time.as_ref(), location);
}

/// Measure the entire group without interaction. Hidden links reserve exactly
/// the same space as visible ones, so revealing them never moves the code.
pub(in crate::ui) fn footer(
    ui: &mut Ui,
    tail: egui::Rect,
    actions: HoverActions,
    time: Option<&crate::shell::ReviewTime>,
    mut location: impl FnMut(&mut Ui),
) {
    let mut draw = |ui: &mut Ui| {
        if let Some(time) = time {
            actions.show(ui, |ui| super::timestamp(ui, time));
        }
        actions.show(ui, &mut location);
    };
    let layout = Layout::right_to_left(Align::Center);
    let right = ui.max_rect().right().min(tail.right());
    if tail.left() < right && tail.bottom() >= ui.min_rect().bottom() - 0.5 {
        let row = egui::Rect::from_min_max(tail.min, egui::pos2(right, tail.bottom()));
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("measure-footer")
                .invisible()
                .sizing_pass()
                .max_rect(row)
                .layout(layout),
        );
        measure.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        draw(&mut measure);
        let size = measure.min_size();
        if size.x <= row.width() && size.y <= row.height() + 0.5 {
            let mut inline = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(layout));
            draw(&mut inline);
            return;
        }
    }
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        layout.with_main_wrap(true),
        draw,
    );
}

impl Controls {
    fn resolve_button(&self, ui: &mut Ui) -> bool {
        match self.action {
            Action::Busy => {
                ui.spinner();
            }
            Action::Available => {
                let (icon, label) = if self.resolved {
                    ("arrow-counter-clockwise", "Reopen thread")
                } else {
                    ("check-circle", "Resolve thread")
                };
                return kit::icon_button(ui, icon, label).clicked();
            }
            Action::Hidden if self.resolved => {
                ui.weak("Resolved");
            }
            Action::Hidden => {}
        }
        false
    }
}

/// The caller owns the resolution state until its provider confirms the change.
pub(in crate::ui) fn show(
    ui: &mut Ui,
    controls: &mut Controls,
    mut content: impl FnMut(&mut Ui, Part),
) -> ThreadResponse {
    let mut toggle = false;
    let animating = annotation(ui, |ui| {
        // Edit and delete belong to the root comment, not its replies.
        let height_id = ui.scope_id().with("root-height");
        let mut rect = ui.available_rect_before_wrap();
        rect.set_height(
            ui.data(|data| data.get_temp::<f32>(height_id))
                .unwrap_or_default(),
        );
        let comment_actions = HoverActions::for_rect(ui, rect);
        // Thread controls share one hover area, including the open editor.
        let actions = HoverActions::for_card(ui);
        ui.horizontal_wrapped(|ui| {
            ui.set_row_height(24.);
            content(ui, Part::Header);
            header_tools(ui, |ui| {
                actions.show(ui, |ui| collapse_button(ui, &mut controls.collapsed));
                if !controls.collapsed {
                    content(ui, Part::Reply(actions));
                }
                toggle = actions.show(ui, |ui| controls.resolve_button(ui));
                content(ui, Part::Details(comment_actions));
            });
        });
        let mut bottom = ui.min_rect().bottom();
        let animating = Collapsed(controls.collapsed).show_body(ui, |ui| {
            content(ui, Part::Body(comment_actions));
            bottom = ui.min_rect().bottom();
            if controls.indent_replies {
                ui.indent("thread", |ui| content(ui, Part::Replies));
            } else {
                // An empty indent would reserve a gap below a lone comment.
                content(ui, Part::Replies);
            }
        });
        let height = bottom.min(ui.min_rect().bottom()) - rect.top();
        ui.data_mut(|data| data.insert_temp(height_id, height));
        animating
    });
    ThreadResponse { toggle, animating }
}

pub(in crate::ui) fn provider(ui: &mut Ui, kind: AnnotationKind, byline: &str) {
    let (icon, name) = match kind {
        AnnotationKind::Review => ("github-logo", "GitHub"),
        AnnotationKind::Ai => (kind.icon(), "Agent"),
    };
    ui.label(kit::icon_control(icon, name, 16.).color(kind.color(ui)))
        .accessible_name(name)
        .on_hover_text(name);
    ui.colored_label(byline_color(ui), byline);
}

// Ignore the chat panel's brighter body text override in inline headers.
fn byline_color(ui: &Ui) -> Color32 {
    let visuals = ui.visuals();
    visuals
        .weak_text_color
        .unwrap_or_else(|| visuals.widgets.noninteractive.text_color())
}

pub(in crate::ui) fn model_label(ui: &Ui, name: &str) -> RichText {
    RichText::new(name).underline().color(byline_color(ui))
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
pub(in crate::ui) enum InputMode<'a> {
    #[cfg(feature = "storybook")]
    New(&'a str),
    Agent(&'a str),
    Edit {
        id: egui::Id,
        original: &'a str,
    },
}

pub(in crate::ui) fn ask_shortcut(ui: &Ui, edit: &egui::Response) -> bool {
    edit.has_focus()
        && ui.is_enabled()
        && super::take_submission(ui, crate::shell::ComposerMode::Ask).is_some()
}

pub(in crate::ui) fn annotation_question(
    ui: &mut Ui,
    draft: &mut String,
    hint: &str,
    actions: impl FnOnce(&mut Ui, Readiness) -> bool,
) -> (egui::Response, bool) {
    let (edit, clicked) = composer(ui, draft, InputMode::Agent(hint), actions);
    let shortcut = ask_shortcut(ui, &edit);
    (edit, clicked || (shortcut && !draft.trim().is_empty()))
}

// Keep the model and actions inside the same border as the editable text.
pub(in crate::ui) fn composer<R>(
    ui: &mut Ui,
    draft: &mut String,
    mode: InputMode<'_>,
    actions: impl FnOnce(&mut Ui, Readiness) -> R,
) -> (egui::Response, R) {
    composer_with_header(ui, draft, mode, |_| {}, actions)
}

pub(in crate::ui) fn composer_with_header<R>(
    ui: &mut Ui,
    draft: &mut String,
    mode: InputMode<'_>,
    header: impl FnOnce(&mut Ui),
    actions: impl FnOnce(&mut Ui, Readiness) -> R,
) -> (egui::Response, R) {
    Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            header(ui);
            let input = egui::TextEdit::multiline(draft)
                .frame(Frame::NONE)
                .desired_width(f32::INFINITY)
                .desired_rows(2);
            let edit = match mode {
                InputMode::Agent(hint) => {
                    let input = input.return_key(egui::KeyboardShortcut::new(
                        egui::Modifiers::SHIFT,
                        egui::Key::Enter,
                    ));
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

pub(in crate::ui) fn actions(
    ui: &mut Ui,
    single: &str,
    ready: Readiness,
    posting: super::Posting,
) -> Option<super::Action> {
    ui.with_layout(
        Layout::right_to_left(Align::Center).with_main_wrap(true),
        |ui| {
            if posting == super::Posting::ReviewOrDirect
                && primary(ui, "plus", "Add to review", ready)
            {
                return Some(super::Action::Pending);
            }
            let fill = if ui.visuals().dark_mode {
                Color32::from_rgb(36, 62, 91)
            } else {
                Color32::from_rgb(221, 237, 255)
            };
            let direct = egui::Button::new(action_label(
                ui,
                "paper-plane-tilt",
                single,
                ui.visuals().strong_text_color(),
            ))
            .min_size(egui::vec2(84., 26.));
            if ui
                .add_enabled(
                    matches!(ready, Readiness::Ready),
                    kit::filled_button(direct, fill),
                )
                .accessible_name(single)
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
        HoverActions::link(ui, label).on_hover_text(hint).clicked()
    }
}

#[test]
fn reversing_a_thread_midway_keeps_the_current_height() {
    let ctx = egui::Context::default();
    let frame = |state: Collapsed| {
        let mut height = 0.;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("Header");
            state.show_body(ui, |ui| ui.add_space(300.));
            height = ui.min_rect().height();
        })
        .drop_without_applying_deltas();
        height
    };
    let open = frame(Collapsed(false));
    frame(Collapsed(false));
    let mut closing = open;
    let start = ctx.input(|i| i.time);
    while ctx.input(|i| i.time) - start < f64::from(ctx.global_style().animation_time) / 2. {
        closing = frame(Collapsed(true));
    }
    let reversed = frame(Collapsed(false));
    assert!(closing < reversed && reversed < open);
    assert!(
        reversed - closing < open / 4.,
        "jumped from {closing} to {reversed}"
    );
}

#[test]
fn returning_to_an_inactive_pane_uses_the_current_thread_state() {
    let ctx = egui::Context::default();
    let render = |pane: &str, state: Collapsed| {
        let mut shown = false;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.push_id(pane, |ui| {
                state.show_body(ui, |_| shown = true);
            });
        })
        .drop_without_applying_deltas();
        shown
    };
    assert!(render("unified", Collapsed(false)));
    assert!(!render("split", Collapsed(true)));
    assert!(!render("unified", Collapsed(true)));
}

#[test]
fn pressing_a_hidden_dismiss_button_only_reveals_it() {
    let ctx = egui::Context::default();
    let frame = |events| {
        let mut clicked = false;
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                clicked = HoverActions::for_card(ui).discard(ui, "Dismiss annotation");
            },
        )
        .drop_without_applying_deltas();
        clicked
    };
    frame(vec![]);
    let pos = egui::pos2(8., 8.);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(pos), press(true)]);
    assert!(!frame(vec![press(false)]));
    frame(vec![press(true)]);
    assert!(frame(vec![press(false)]));
}

#[test]
fn hidden_anchor_keeps_its_tab_stop_without_accepting_a_first_tap() {
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        for visible in [false, true] {
            ui.set_opacity(if visible { 1. } else { 0. });
            let id = ui.next_auto_id();
            Anchor::Review.link(ui, 2, 3);
            let response = ui.read_response(id).unwrap();
            assert!(response.sense.is_focusable());
            assert_eq!(response.sense.senses_click(), visible);
        }
    })
    .drop_without_applying_deltas();
}
