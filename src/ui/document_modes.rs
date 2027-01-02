//! Right edge of the document toolbar. Fullscreen and Zen mode are independent.
use super::{NavMode, about, kit, shortcut::CommandKey};
use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

pub(super) struct Props<'a> {
    pub nav: NavMode,
    pub workspace: bool,
    pub fullscreen: bool,
    pub preview: Option<&'a str>,
}

pub(super) enum Event {
    Zen,
    Fullscreen,
    About,
}

/// Called in right-to-left order, before any variable-width actions.
pub(super) fn show(ui: &mut Ui, props: &Props<'_>) -> Option<Event> {
    let mut event = None;
    let full = props.fullscreen;
    let (icon, label) = if full {
        ("corners-in", "Exit fullscreen (F)")
    } else {
        ("corners-out", "Enter fullscreen (F)")
    };
    let response = ui
        .add_enabled(
            props.workspace,
            kit::choice::button(ui, full.into(), kit::icon_control(icon, label, 16.))
                .min_size(vec2(30., 30.)),
        )
        .accessible_name(label)
        .on_disabled_hover_text("Open a workspace first")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        event = Some(Event::Fullscreen);
    }
    if !exit_hint(ui, response.rect, props) {
        response.on_hover_text(label);
    }

    let zen = props.nav == NavMode::Zen;
    let key = CommandKey::current(ui.ctx()).zen_toggle();
    let button = kit::choice::button(
        ui,
        zen.into(),
        kit::icon_control("frame-corners", "Zen mode", 16.),
    );
    if kit::describe(
        ui.add(button.min_size(vec2(30., 30.))),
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

fn exit_hint(ui: &Ui, button: Rect, props: &Props<'_>) -> bool {
    const HOLD: f64 = 2.5;
    const FADE: f64 = 0.45;
    // One timer per window, shared across documents and toolbar layout changes.
    let id = egui::Id::unique("fullscreen-entry");
    if !props.fullscreen {
        ui.data_mut(|data| data.remove::<f64>(id));
        return false;
    }
    let now = ui.input(|input| input.time);
    let start = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(id, || now));
    let elapsed = now - start;
    if elapsed >= HOLD + FADE {
        return false;
    }
    if elapsed < HOLD {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(HOLD - elapsed));
    } else {
        ui.ctx().request_repaint();
    }
    // Paint without an interactive area so the hint cannot intercept clicks.
    let mut painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
    painter.set_opacity(kit::narrow_f32(((HOLD + FADE - elapsed) / FADE).min(1.)));
    let text = painter.layout_no_wrap(
        "Click here or press F to exit fullscreen".into(),
        egui::TextStyle::Body.resolve(ui.style()),
        Color32::PLACEHOLDER,
    );
    let tip = button.center_bottom() + vec2(0., 2.);
    let rect = Align2::RIGHT_TOP.anchor_size(
        pos2(button.right(), tip.y + 7.),
        text.size() + vec2(22., 14.),
    );
    let fill = ui.visuals().strong_text_color();
    painter.rect_filled(rect, 6., fill);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, tip + vec2(7., 8.), tip + vec2(-7., 8.)],
        fill,
        egui::Stroke::NONE,
    ));
    painter.galley(rect.min + vec2(11., 7.), text, ui.visuals().panel_fill);
    true
}
