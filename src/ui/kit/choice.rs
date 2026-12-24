//! Compact choices for toolbars, independent filters and wrapping preference rows.

use super::Toggle;
use egui::{Button, Color32, CursorIcon, IntoAtoms, Response, Ui};

/// Add the returned button directly to this UI so the motion and hit target
/// share an ID. Keep the native selected state for keyboard and screen readers.
pub(in crate::ui) fn button<'a>(
    ui: &Ui,
    selected: Toggle,
    label: impl IntoAtoms<'a>,
) -> Button<'a> {
    let state = super::button_state(ui);
    let amount = if state.visible {
        super::selection(ui, ui.next_auto_id(), selected)
    } else {
        f32::from(selected.is_on())
    };
    let visuals = ui.visuals();
    let selection = visuals.selection;
    let hover = visuals
        .widgets
        .hovered
        .weak_bg_fill
        .gamma_multiply(state.hover);
    let fill = if state.pressed {
        visuals
            .widgets
            .active
            .weak_bg_fill
            .lerp_to_gamma(selection.bg_fill, 0.5)
    } else {
        let highlight = selection
            .bg_fill
            .lerp_to_gamma(visuals.extreme_bg_color, 0.10 * state.hover);
        hover.lerp_to_gamma(highlight, amount)
    };
    let outline = if state.focused {
        selection.stroke.color
    } else {
        Color32::TRANSPARENT
    };
    Button::selectable(selected.is_on(), label)
        .fill(fill)
        .stroke((state.stroke_width, outline))
        .corner_radius(6)
}

/// A single independently selectable option.
pub(in crate::ui) fn toggle<'a>(
    ui: &mut Ui,
    selected: Toggle,
    label: impl IntoAtoms<'a>,
) -> Response {
    ui.add(button(ui, selected, label))
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// Shared case matching switch in project search and the in-file find bar.
pub(in crate::ui) fn match_case(ui: &mut Ui, selected: Toggle) -> Response {
    super::describe(toggle(ui, selected, "Aa"), "Match case")
}

/// A mutually exclusive choice. Use the host layout so narrow rows can wrap.
/// Clicking the current value never triggers a redundant settings write.
pub(in crate::ui) fn group<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    choices: &[(T, &str)],
) -> Option<T> {
    let mut changed = None;
    for &(value, label) in choices {
        if toggle(ui, (current == value).into(), label).clicked() && current != value {
            changed = Some(value);
        }
    }
    changed
}

#[test]
fn reversing_selection_fades_both_ways_without_moving_adjacent_controls() {
    let ctx = egui::Context::default();
    let frame = |tick: i32, selected| {
        let mut controls = [egui::Rect::NOTHING; 2];
        let input = egui::RawInput {
            time: Some(f64::from(tick) / 60.),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            ui.horizontal(|ui| {
                controls[0] = toggle(ui, selected, "Custom").rect;
                controls[1] = toggle(ui, Toggle::Off, "Full width").rect;
            });
        });
        let opacity = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(controls[0].center())
                        && !rect.rect.contains(controls[1].center()) =>
                {
                    Some(rect.fill.a())
                }
                _ => None,
            })
            .max()
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        (controls, opacity)
    };
    let (rects, on) = frame(0, Toggle::On);
    frame(1, Toggle::On);
    frame(2, Toggle::Off);
    frame(3, Toggle::Off);
    let (during, faded) = frame(4, Toggle::Off);
    let (reversed, brighter) = frame(5, Toggle::On);
    assert!(
        0 < faded && faded < brighter && brighter < on,
        "selection should reverse smoothly: {on}, {faded}, {brighter}"
    );
    assert_eq!(rects, during);
    assert_eq!(rects, reversed);
}
