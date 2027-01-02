//! Floating controls at the bottom right of the document area. Fullscreen and Zen mode are independent.
use super::{NavMode, about, kit, shortcut::CommandKey};
use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

pub(super) struct Props<'a> {
    pub nav: NavMode,
    pub has_repository: bool,
    pub fullscreen_since: Option<f64>,
    pub preview: Option<&'a str>,
}

pub(super) enum Event {
    Zen,
    Fullscreen,
    About,
}

const HOLD: f64 = 2.5;
const FADE: f64 = 0.45;
const INSET: f32 = 14.;
const SIZE: f32 = 30.;
pub(super) const HEIGHT: f32 = SIZE + 2. * INSET;

pub(super) fn show(ui: &Ui, area: Rect, props: &Props<'_>) -> Option<Event> {
    let size = vec2(2. * SIZE + 4., SIZE);
    let corner = area.right_bottom() - vec2(INSET, INSET);
    let bounds = Align2::RIGHT_BOTTOM.anchor_size(corner, size);
    let hint = props
        .fullscreen_since
        .map_or(0., |start| hint_opacity(ui, start));
    egui::Area::new(egui::Id::unique("document-modes"))
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(corner)
        .default_size(size)
        .constrain_to(area)
        .movable(false)
        .layout(egui::Layout::right_to_left(egui::Align::Center))
        .show(ui.ctx(), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding = vec2(5., 4.);
            let reveal = kit::HoverActions::for_rect(ui, bounds.expand(8.));
            let opacity = 0.46 + 0.54 * reveal.opacity(ui).max(hint);
            ui.multiply_opacity(opacity);
            // Give each glyph a quiet backing when it floats over source text.
            let fill = ui.visuals().window_fill;
            for x in [bounds.left(), bounds.right() - SIZE] {
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(x, bounds.top()), vec2(SIZE, SIZE)),
                    6.,
                    fill,
                );
            }
            buttons(ui, props, hint, reveal)
        })
        .inner
}

fn buttons(ui: &mut Ui, props: &Props<'_>, hint: f32, reveal: kit::HoverActions) -> Option<Event> {
    let mut event = None;
    let full = props.fullscreen_since.is_some();
    let (icon, label) = if full {
        ("corners-in", "Exit fullscreen (F)")
    } else {
        ("corners-out", "Enter fullscreen (F)")
    };
    let response = ui
        .add_enabled(
            props.has_repository,
            kit::choice::button(ui, full.into(), kit::icon_control(icon, label, 16.))
                .min_size(vec2(SIZE, SIZE)),
        )
        .accessible_name(label)
        .on_disabled_hover_text("Open a repository first")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        event = Some(Event::Fullscreen);
    }
    if hint > 0. {
        if exit_hint(ui, response.rect, hint).clicked() {
            event = Some(Event::Fullscreen);
        }
    } else {
        response.on_hover_text(label);
    }

    if reveal.opacity(ui) >= 1. {
        ui.set_opacity(1.);
    }
    let zen = props.nav == NavMode::Zen;
    let key = CommandKey::current(ui.ctx()).zen_toggle();
    let button = kit::choice::button(
        ui,
        zen.into(),
        kit::icon_control("frame-corners", "Zen mode", 16.),
    );
    if kit::describe(
        ui.add(button.min_size(vec2(SIZE, SIZE))),
        &format!("Zen mode ({key})"),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
    {
        event = Some(Event::Zen);
    }
    if full
        && props.preview.is_some()
        && about::show_version_button(ui, about::AboutProps::current().version, props.preview)
            .is_some()
    {
        event = Some(Event::About);
    }
    event
}

fn hint_opacity(ui: &Ui, start: f64) -> f32 {
    let now = ui.input(|input| input.time);
    let elapsed = now - start;
    if elapsed >= HOLD + FADE {
        return 0.;
    }
    if elapsed < HOLD {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(HOLD - elapsed));
    } else {
        ui.ctx().request_repaint();
    }
    kit::narrow_f32(((HOLD + FADE - elapsed) / FADE).min(1.))
}

fn exit_hint(ui: &Ui, button: Rect, opacity: f32) -> egui::Response {
    let id = egui::Id::unique("fullscreen-entry");
    let mut painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
    painter.set_opacity(opacity);
    let text = painter.layout_no_wrap(
        "Click here or press F to exit fullscreen".into(),
        egui::TextStyle::Body.resolve(ui.style()),
        Color32::PLACEHOLDER,
    );
    let tip = button.center_top() - vec2(0., 3.);
    let rect = Align2::RIGHT_BOTTOM.anchor_size(
        pos2(button.right(), tip.y - 7.),
        text.size() + vec2(22., 14.),
    );
    let fill = ui
        .visuals()
        .window_fill
        .lerp_to_gamma(kit::accent(ui), 0.19);
    painter.rect_filled(rect, 6., fill);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, tip + vec2(7., -8.), tip + vec2(-7., -8.)],
        fill,
        egui::Stroke::NONE,
    ));
    painter.galley(
        rect.min + vec2(11., 7.),
        text,
        ui.visuals().strong_text_color(),
    );
    // Keep clicks on the hint from reaching the document underneath.
    let hint = egui::Area::new(id)
        .order(egui::Order::Tooltip)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .sense(egui::Sense::click())
        .show(ui.ctx(), |ui| ui.set_min_size(rect.size()));
    hint.response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
