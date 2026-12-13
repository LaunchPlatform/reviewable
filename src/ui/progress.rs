//! Non-blocking progress banner for background operations with cooperative cancellation.
//!
//! Draws from borrowed props and reports [`ProgressEvent::Cancel`] when the user
//! asks to stop the running task.

use std::time::Duration;

use super::kit::narrow_f32;

/// Gentle animation tick for visible spinners and indeterminate bars (~16 fps).
const PROGRESS_ANIMATION_INTERVAL: Duration = Duration::from_millis(60);

/// User actions emitted by [`show`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ProgressEvent {
    /// The user clicked the cancel button.
    Cancel,
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct ProgressProps<'a> {
    /// Short summary of what is running (for example, `"Opening reviewable"`).
    pub title: &'a str,
    /// Current stage or activity text (for example, `"Comparing branches…"`).
    pub detail: &'a str,
    /// Completion ratio in `0.0..=1.0`, or `None` for an indeterminate progress bar.
    pub fraction: Option<f32>,
    /// Label for the cancel button (typically `Some("Cancel")`), or `None` to omit it.
    pub cancel_label: Option<&'a str>,
}

/// Paints the progress banner and returns [`ProgressEvent::Cancel`] if Cancel was clicked.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &ProgressProps<'_>) -> Option<ProgressEvent> {
    let mut event = None;
    let fill = ui.visuals().extreme_bg_color;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            let ((), right_event) = egui::Sides::new().shrink_left().show(
                ui,
                |ui| {
                    paint_spinner(ui, 12.0);
                    ui.label(egui::RichText::new(props.title).strong());
                    if !props.detail.is_empty() {
                        ui.label(
                            egui::RichText::new(props.detail).color(ui.visuals().weak_text_color()),
                        );
                    }
                },
                |ui| {
                    let mut clicked = None;
                    if let Some(label) = props.cancel_label {
                        let response = ui
                            .button(label)
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            clicked = Some(ProgressEvent::Cancel);
                        }
                    }
                    paint_bar(ui, props.fraction);
                    clicked
                },
            );
            event = right_event;
        });
    event
}

fn paint_bar(ui: &mut egui::Ui, fraction: Option<f32>) {
    const WIDTH: f32 = 160.0;
    const HEIGHT: f32 = 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(WIDTH, HEIGHT), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    paint_bar_in_rect(ui, rect, fraction);
}

/// Paints a determinate or animated indeterminate progress bar inside `rect`.
pub(in crate::ui) fn paint_bar_in_rect(ui: &egui::Ui, rect: egui::Rect, fraction: Option<f32>) {
    let height = rect.height();
    let rounding = height * 0.5;
    let painter = ui.painter();
    painter.rect_filled(rect, rounding, ui.visuals().widgets.inactive.bg_fill);
    let accent = ui.visuals().selection.bg_fill;
    if let Some(value) = fraction {
        let clamped = value.clamp(0.0, 1.0);
        let fill_width = (rect.width() * clamped).max(if clamped > 0.0 { height } else { 0.0 });
        if fill_width > 0.0 {
            let filled = egui::Rect::from_min_size(
                rect.min,
                egui::vec2(fill_width.min(rect.width()), height),
            );
            painter.rect_filled(filled, rounding, accent);
        }
    } else {
        let time = ui.input(|input| input.time);
        let phase = (time * 0.75).fract();
        let segment_w = rect.width() * 0.35;
        let travel = rect.width() + segment_w;
        let left = rect.min.x - segment_w + narrow_f32(phase) * travel;
        let right = left + segment_w;
        let clamped_left = left.max(rect.min.x);
        let clamped_right = right.min(rect.max.x);
        if clamped_right > clamped_left {
            let segment = egui::Rect::from_min_max(
                egui::pos2(clamped_left, rect.min.y),
                egui::pos2(clamped_right, rect.max.y),
            );
            painter.rect_filled(segment, rounding, accent);
        }
        ui.ctx().request_repaint_after(PROGRESS_ANIMATION_INTERVAL);
    }
}

/// Paints a rotating arc spinner of `size` points.
pub(in crate::ui) fn paint_spinner(ui: &mut egui::Ui, size: f32) {
    const POINTS: u32 = 10;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let time = ui.input(|input| input.time);
    let radius = (size * 0.5) - 1.5;
    let start = time * std::f64::consts::TAU;
    let sweep = 240f64.to_radians();
    let points: Vec<egui::Pos2> = (0..POINTS)
        .map(|index| {
            let angle = start + sweep * (f64::from(index) / f64::from(POINTS));
            let (sin, cos) = angle.sin_cos();
            rect.center() + radius * egui::vec2(narrow_f32(cos), narrow_f32(sin))
        })
        .collect();
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(1.5, ui.visuals().weak_text_color()),
    ));
    ui.ctx().request_repaint_after(PROGRESS_ANIMATION_INTERVAL);
}

#[cfg(test)]
mod tests {
    use super::ProgressEvent;
    use super::ProgressProps;

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_texts(child, out);
                }
            }
            _ => {}
        }
    }

    fn run_banner(
        props: &ProgressProps<'_>,
        events: Vec<egui::Event>,
    ) -> (Vec<String>, Option<ProgressEvent>, Option<egui::Pos2>) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(720.0, 80.0),
            )),
            time: Some(0.4),
            events,
            ..Default::default()
        };
        let mut emitted = None;
        let output = ctx.run_ui(input, |ui| {
            emitted = super::show(ui, props);
        });
        let mut texts = Vec::new();
        let mut cancel_pos = None;
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
            if let egui::Shape::Text(text) = &clipped.shape
                && text.galley.text() == "Cancel"
            {
                cancel_pos = Some(text.pos + text.galley.size() * 0.5);
            }
        }
        output.drop_without_applying_deltas();
        (texts, emitted, cancel_pos)
    }

    #[test]
    fn determinate_banner_shows_title_detail_and_cancel_button() {
        let props = ProgressProps {
            title: "Opening reviewable",
            detail: "Comparing branches…",
            fraction: Some(0.45),
            cancel_label: Some("Cancel"),
        };
        let (texts, emitted, cancel_pos) = run_banner(&props, Vec::new());
        assert!(emitted.is_none());
        assert!(texts.iter().any(|text| text == "Opening reviewable"));
        assert!(texts.iter().any(|text| text == "Comparing branches…"));
        assert!(texts.iter().any(|text| text == "Cancel"));
        let pos = cancel_pos.expect("Cancel button label should be painted");

        let click_events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 80.0));
        // Frame 0 lays out the button; frame 1 delivers the click.
        let out0 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.1),
                ..Default::default()
            },
            |ui| {
                let _ = super::show(ui, &props);
            },
        );
        out0.drop_without_applying_deltas();
        let mut clicked = None;
        let out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.2),
                events: click_events,
                ..Default::default()
            },
            |ui| {
                clicked = super::show(ui, &props);
            },
        );
        out1.drop_without_applying_deltas();
        assert_eq!(clicked, Some(ProgressEvent::Cancel));
    }

    #[test]
    fn non_cancellable_indeterminate_banner_omits_cancel_button() {
        let props = ProgressProps {
            title: "Indexing symbols",
            detail: "Scanning workspace…",
            fraction: None,
            cancel_label: None,
        };
        let (texts, emitted, _) = run_banner(&props, Vec::new());
        assert!(emitted.is_none());
        assert!(texts.iter().any(|text| text == "Indexing symbols"));
        assert!(texts.iter().any(|text| text == "Scanning workspace…"));
        assert!(!texts.iter().any(|text| text == "Cancel"));
    }
}
