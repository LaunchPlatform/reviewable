//! Status controls share the Overview card with the existing merge options.
use super::{Color32, Details, Event, Pull, PullStatus, RichText, State, Ui, kit, sidebar};
use crate::ui::pulls::lifecycle::Action;

const READY: Color32 = Color32::from_rgb(21, 102, 192);
pub(super) const MERGE: Color32 = Color32::from_rgb(31, 130, 84);

fn draft(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(241, 190, 101)
    } else {
        Color32::from_rgb(145, 84, 0)
    }
}

fn reopen(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(192, 164, 255)
    } else {
        Color32::from_rgb(105, 61, 189)
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn action_colors(ui: &Ui) -> [(&'static str, Color32); 5] {
    [
        ("Merge", MERGE),
        ("Ready for review", READY),
        ("Draft", draft(ui)),
        ("Reopen", reopen(ui)),
        ("Close", sidebar::removed_count_color(ui)),
    ]
}

// Separate atoms center each font independently. With a shared baseline the
// larger Phosphor glyph pushes the text below the center of the button.
pub(super) fn button(icon: &str, text: &str, color: Color32, size: f32) -> egui::Button<'static> {
    let mut atoms = egui::Atoms::new(RichText::new(text).color(color));
    if let Some((glyph, mut font)) = kit::phosphor_icon(icon) {
        font.size = size;
        atoms.push_left(RichText::new(glyph.to_string()).font(font).color(color));
    }
    egui::Button::new(atoms).gap(5.).corner_radius(6)
}

fn outlined(
    ui: &mut Ui,
    button: egui::Button<'_>,
    color: Color32,
    fill: Color32,
) -> egui::Response {
    let id = ui.next_auto_id();
    let hovered = ui.is_enabled() && ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let progress = ui.ctx().animate_bool_with_time_and_easing(
        id.with("outline_hover"),
        hovered,
        0.15,
        egui::emath::easing::quadratic_in_out,
    );
    let tint = fill.lerp_to_gamma(color.gamma_multiply(0.20), progress);

    // Set the stroke before egui computes padding. Button::stroke overrides it
    // afterwards, leaving the theme's different idle and hover margins in place.
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        state.bg_stroke = egui::Stroke::new(1., color);
    }
    widgets.inactive.weak_bg_fill = tint;
    widgets.hovered.weak_bg_fill = tint;
    widgets.active.weak_bg_fill = color.gamma_multiply(0.28);
    ui.add(button)
}

fn control(ui: &mut Ui, action: Action, width: f32) -> bool {
    let text = action.label();
    let response = match action {
        Action::Ready => ui.add_sized(
            [width, 34.],
            button("paper-plane-tilt", text, Color32::WHITE, 19.).fill(READY),
        ),
        Action::Reopen => ui.add_sized([width, 34.], |ui: &mut Ui| {
            let color = reopen(ui);
            outlined(
                ui,
                button("arrow-counter-clockwise", text, color, 19.),
                color,
                color.gamma_multiply(0.10),
            )
        }),
        Action::Draft => ui.add_sized([width, 28.], |ui: &mut Ui| {
            let color = draft(ui);
            outlined(
                ui,
                button("pencil-simple", text, color, 17.),
                color,
                Color32::TRANSPARENT,
            )
        }),
        Action::Close => ui.add_sized(
            [width, 28.],
            button("x-circle", text, sidebar::removed_count_color(ui), 17.).frame(false),
        ),
    };
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(super) fn show(ui: &mut Ui, s: &State, p: &Pull, d: &Details, event: &mut Option<Event>) {
    let allowed = |action| d.actions(p.status).any(|a| a == action);
    let available = s.worker.is_none() && !s.writing && s.current_operation().is_none();
    if s.confirm_close == Some(p.number) && allowed(Action::Close) {
        ui.separator();
        ui.strong(format!("Close #{} without merging?", p.number));
        ui.horizontal_wrapped(|ui| {
            let close =
                RichText::new(Action::Close.label()).color(sidebar::removed_count_color(ui));
            if ui
                .add_enabled(available, egui::Button::new(close))
                .clicked()
            {
                *event = Some(Event::ChangeStatus(Action::Close));
            }
            if ui.button("Cancel").clicked() {
                *event = Some(Event::Cancel);
            }
        });
        return;
    }
    if p.status == PullStatus::Open && !d.conflict {
        ui.add_enabled_ui(!s.writing, |ui| super::merge_controls(ui, s, p, d, event));
    }
    if s.confirm.is_some() {
        return;
    }
    ui.add_enabled_ui(available, |ui| {
        for action in [Action::Ready, Action::Reopen] {
            if allowed(action) && control(ui, action, ui.available_width()) {
                *event = Some(Event::ChangeStatus(action));
            }
        }
        let draft = allowed(Action::Draft);
        let close = allowed(Action::Close);
        if !draft && !close {
            return;
        }
        ui.separator();
        let width = ui.available_width();
        let compact = width < 230.;
        ui.spacing_mut().button_padding.x = if compact { 3. } else { 7. };
        let close_width = if compact { 80. } else { 94. };
        let draft_width = if compact || !close {
            width
        } else {
            width - close_width - ui.spacing().item_spacing.x
        };
        ui.horizontal_wrapped(|ui| {
            if draft && control(ui, Action::Draft, draft_width) {
                *event = Some(Event::ChangeStatus(Action::Draft));
            }
            if !draft {
                ui.add_space((width - close_width).max(0.));
            }
            if close && control(ui, Action::Close, close_width) {
                *event = Some(Event::ConfirmClose);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_hover_fades_in_and_out_without_moving_the_row() {
        let ctx = egui::Context::default();
        kit::install_fonts(&ctx);
        let frame = |pointer| {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            };
            let mut row = egui::Rect::NOTHING;
            let mut draft_color = Color32::TRANSPARENT;
            let output = ctx.run_ui(input, |ui| {
                // Exercise a tight row where the content determines the minimum width.
                draft_color = draft(ui);
                row = ui
                    .horizontal(|ui| {
                        ui.spacing_mut().button_padding.x = 7.;
                        control(ui, Action::Draft, 128.);
                        control(ui, Action::Close, 94.);
                    })
                    .response
                    .rect;
            });
            let button = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.stroke.color == draft_color => {
                        Some((rect.rect, rect.fill))
                    }
                    _ => None,
                })
                .unwrap();
            output.drop_without_applying_deltas();
            (row, button)
        };
        let away = egui::pos2(500., 500.);
        let (row, (rect, fill)) = frame(away);
        let sample = |pointer| {
            let (current_row, (current_rect, tint)) = frame(pointer);
            assert_eq!((current_row, current_rect), (row, rect));
            tint.a()
        };
        let entering = sample(rect.center());
        for _ in 0..12 {
            sample(rect.center());
        }
        let hovered = sample(rect.center());
        assert!(
            fill.a() < entering && entering < hovered,
            "expected a gradual fade in"
        );
        let leaving = sample(away);
        assert!(
            fill.a() < leaving && leaving < hovered,
            "expected a gradual fade out"
        );
        for _ in 0..12 {
            sample(away);
        }
        assert_eq!(frame(away), (row, (rect, fill)));
    }
}
