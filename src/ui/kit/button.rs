//! Keep egui's native button semantics, text layout and hit testing. Only paint
//! changes while the pointer enters, presses and leaves.
use super::{interaction, phosphor_icon};
use egui::{Button, Color32, CursorIcon, IntoAtoms, Response, RichText, Stroke, Ui, Widget};

pub(in crate::ui) struct ButtonState {
    pub(in crate::ui) stroke_width: f32,
    pub(in crate::ui) hover: f32,
    pub(in crate::ui) pressed: bool,
    pub(in crate::ui) focused: bool,
    pub(in crate::ui) visible: bool,
}

/// Read the same previous-pass geometry that `egui::Button` uses for styling.
/// Call immediately before adding the button, inside any sizing/enabled scope.
pub(in crate::ui) fn button_state(ui: &Ui) -> ButtonState {
    let id = ui.next_auto_id();
    let response = ui.read_response(id);
    let stroke_width = response
        .as_ref()
        .map_or(ui.visuals().widgets.inactive.bg_stroke.width, |r| {
            ui.style().interact(r).bg_stroke.width
        });
    let visible = ui.is_enabled()
        && ui.opacity() > 0.
        && response
            .as_ref()
            .is_some_and(|r| ui.is_rect_visible(r.rect));
    let pressed = visible
        && response
            .as_ref()
            .is_some_and(Response::is_pointer_button_down_on);
    let focused = visible && response.as_ref().is_some_and(Response::has_focus);
    let hot = pressed
        || focused
        || response
            .as_ref()
            .is_some_and(|r| r.hovered() || r.highlighted());
    ButtonState {
        stroke_width,
        hover: if visible {
            interaction(ui, id, hot.into())
        } else {
            0.
        },
        pressed,
        focused,
        visible,
    }
}

pub(in crate::ui) fn button<'a>(atoms: impl IntoAtoms<'a>) -> impl Widget {
    animated(Button::new(atoms))
}

pub(in crate::ui) fn small_button<'a>(atoms: impl IntoAtoms<'a>) -> impl Widget {
    animated(Button::new(atoms).small())
}

pub(in crate::ui) fn animated(button: Button<'_>) -> impl Widget {
    move |ui: &mut Ui| {
        let base = if ui.visuals().button_frame {
            ui.visuals().widgets.inactive.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        paint(ui, button, base, ui.visuals().widgets.hovered.weak_bg_fill)
    }
}

pub(in crate::ui) fn filled_button(button: Button<'_>, fill: Color32) -> impl Widget {
    move |ui: &mut Ui| {
        paint(
            ui,
            button,
            fill,
            fill.lerp_to_gamma(ui.visuals().strong_text_color(), 0.12),
        )
    }
}

fn paint(ui: &mut Ui, button: Button<'_>, base: Color32, hover: Color32) -> Response {
    let state = button_state(ui);
    let widgets = &ui.visuals().widgets;
    let fill = if state.pressed {
        hover.lerp_to_gamma(ui.visuals().extreme_bg_color, 0.16)
    } else {
        base.lerp_to_gamma(hover, state.hover)
    };
    let outline = if state.focused || state.pressed {
        widgets.active.bg_stroke
    } else {
        Stroke::new(
            1.,
            widgets
                .hovered
                .bg_stroke
                .color
                .gamma_multiply(0.65 * state.hover),
        )
    };
    let radius = widgets.inactive.corner_radius;
    // egui compensates for the native stroke in its inner margins. Preserve
    // that width, and paint the fading edge inside the fixed hit rectangle.
    let response = ui.add(
        button
            .fill(fill)
            .stroke(Stroke::new(state.stroke_width, Color32::TRANSPARENT)),
    );
    if !outline.is_empty() {
        ui.painter()
            .rect_stroke(response.rect, radius, outline, egui::StrokeKind::Inside);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub(in crate::ui) const COMPACT_SIZE: f32 = 22.;

pub(in crate::ui) fn compact_icon_button(
    ui: &mut Ui,
    name: &str,
    fallback: &str,
    tip: &str,
) -> Response {
    let mut button = Button::new(icon_control(name, fallback, 14.))
        .small()
        .min_size(egui::Vec2::splat(COMPACT_SIZE));
    if ui.opacity() == 0. {
        button = button.sense(egui::Sense::focusable_noninteractive());
    }
    // The default eight points on each side would make a 14 pt icon
    // wider than the space reserved for it in a narrow toolbar.
    let padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding.x = 2.;
    let response = paint(
        ui,
        button,
        Color32::TRANSPARENT,
        ui.visuals().widgets.hovered.weak_bg_fill,
    );
    ui.spacing_mut().button_padding = padding;
    describe(response, tip)
}

pub(in crate::ui) fn icon_control(name: &str, fallback: &str, size: f32) -> RichText {
    match phosphor_icon(name) {
        Some((glyph, mut font)) => {
            font.size = size;
            RichText::new(glyph.to_string()).font(font)
        }
        None => RichText::new(fallback),
    }
}

pub(in crate::ui) fn icon_button(ui: &mut Ui, name: &str, tip: &str) -> Response {
    let mut button = Button::new(icon_control(name, name, 16.));
    // A first tap on a transparent action should reveal it, while Tab must still reach it.
    if ui.opacity() == 0. {
        button = button.sense(egui::Sense::focusable_noninteractive());
    }
    describe(ui.add(animated(button)), tip)
}

pub(in crate::ui) fn describe(response: Response, tip: &str) -> Response {
    // Avoid allocating tooltip strings when accessibility is inactive.
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(tip));
    response.on_hover_text(tip)
}
