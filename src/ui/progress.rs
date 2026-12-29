//! Non-blocking progress indicators for background operations.
//!
//! Provides three presentations backed by the same borrowed [`ProgressProps`]:
//! - [`show_status`] — compact single-line indicator inside the fixed-height bottom status bar.
//! - [`show_overlay`] — non-reflowing floating corner pill (`egui::Area`) when the status bar is
//!   hidden (such as Fullscreen).
//! - [`show`] — framed banner for the folder picker and CLI page.

use crate::ui::kit;
use std::time::Duration;

use super::kit::narrow_f32;

/// Gentle animation tick for visible spinners and indeterminate bars (~16 fps).
pub(in crate::ui) const PROGRESS_ANIMATION_INTERVAL: Duration = Duration::from_millis(60);

/// User actions emitted by progress widgets when a cancel button is present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ProgressEvent {
    /// The user clicked the cancel button.
    Cancel,
}

/// Borrowed inputs for [`show`], [`show_status`], and [`show_overlay`].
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

/// Paints a framed progress banner for the folder picker and CLI page
/// and returns [`ProgressEvent::Cancel`] if Cancel was clicked.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &ProgressProps<'_>) -> Option<ProgressEvent> {
    let mut event = None;
    let fill = ui.visuals().extreme_bg_color;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            let summary = |ui: &mut egui::Ui| {
                paint_spinner(ui, 12.0);
                ui.label(egui::RichText::new(props.title).strong());
                if !props.detail.is_empty() {
                    ui.label(
                        egui::RichText::new(props.detail).color(ui.visuals().weak_text_color()),
                    );
                }
            };
            let controls = |ui: &mut egui::Ui| {
                let mut clicked = None;
                if let Some(label) = props.cancel_label
                    && ui
                        .add(kit::button(label))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    clicked = Some(ProgressEvent::Cancel);
                }
                paint_bar_sized(ui, ui.available_width().min(160.0), 6.0, props.fraction);
                clicked
            };
            event = if ui.available_width() < 540.0 {
                ui.horizontal_wrapped(summary);
                ui.horizontal(controls).inner
            } else {
                egui::Sides::new()
                    .shrink_left()
                    .show(ui, summary, controls)
                    .1
            };
        });
    event
}

/// Paints a compact single-line progress indicator sized for the fixed-height bottom status bar.
///
/// Respects the parent `ui`'s horizontal flow direction so it reads left-to-right
/// (`spinner · title · detail · bar · [Cancel]`) whether placed in a left-to-right row or inside
/// the right-to-left side of [`egui::Sides`].
pub(in crate::ui) fn show_status(
    ui: &mut egui::Ui,
    props: &ProgressProps<'_>,
) -> Option<ProgressEvent> {
    const SPINNER_SIZE: f32 = 11.0;
    const BAR_WIDTH: f32 = 72.0;
    const BAR_HEIGHT: f32 = 5.0;

    let mut event = None;
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        if let Some(label) = props.cancel_label {
            let response = ui
                .add(kit::small_button(label))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                event = Some(ProgressEvent::Cancel);
            }
        }
        paint_bar_sized(ui, BAR_WIDTH, BAR_HEIGHT, props.fraction);
        if !props.detail.is_empty() {
            ui.label(egui::RichText::new(props.detail).color(ui.visuals().weak_text_color()));
        }
        ui.label(egui::RichText::new(props.title).strong());
        paint_spinner(ui, SPINNER_SIZE);
    } else {
        ui.horizontal(|ui| {
            paint_spinner(ui, SPINNER_SIZE);
            ui.label(egui::RichText::new(props.title).strong());
            if !props.detail.is_empty() {
                ui.label(egui::RichText::new(props.detail).color(ui.visuals().weak_text_color()));
            }
            paint_bar_sized(ui, BAR_WIDTH, BAR_HEIGHT, props.fraction);
            if let Some(label) = props.cancel_label {
                let response = ui
                    .add(kit::small_button(label))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    event = Some(ProgressEvent::Cancel);
                }
            }
        });
    }
    event
}

/// Paints a non-reflowing floating progress pill anchored to the bottom-right corner of `anchor`.
///
/// Used when the bottom status bar is hidden (such as Fullscreen) so background progress
/// remains visible without shifting the code viewport.
pub(in crate::ui) fn show_overlay(
    ui: &egui::Ui,
    anchor: egui::Rect,
    props: &ProgressProps<'_>,
) -> Option<ProgressEvent> {
    const MARGIN: f32 = 12.0;
    const SPINNER_SIZE: f32 = 11.0;
    const BAR_WIDTH: f32 = 80.0;
    const BAR_HEIGHT: f32 = 5.0;

    let mut event = None;
    let origin = egui::pos2(anchor.right() - MARGIN, anchor.bottom() - MARGIN);
    let area_id = ui.make_persistent_id("progress-overlay");
    egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(origin)
        .constrain_to(anchor)
        .interactable(props.cancel_label.is_some())
        .show(ui.ctx(), |ui| {
            egui::Frame::NONE
                .fill(if ui.visuals().dark_mode {
                    egui::Color32::from_rgba_unmultiplied(18, 22, 30, 225)
                } else {
                    ui.visuals().window_fill
                })
                .stroke(egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(110, 175, 255, 110),
                ))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        paint_spinner(ui, SPINNER_SIZE);
                        ui.label(
                            egui::RichText::new(props.title)
                                .strong()
                                .color(ui.visuals().strong_text_color()),
                        );
                        if !props.detail.is_empty() {
                            ui.label(
                                egui::RichText::new(props.detail)
                                    .color(ui.visuals().weak_text_color()),
                            );
                        }
                        paint_bar_sized(ui, BAR_WIDTH, BAR_HEIGHT, props.fraction);
                        if let Some(label) = props.cancel_label {
                            let response = ui
                                .add(kit::small_button(label))
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if response.clicked() {
                                event = Some(ProgressEvent::Cancel);
                            }
                        }
                    });
                });
        });
    event
}

fn paint_bar_sized(ui: &mut egui::Ui, width: f32, height: f32, fraction: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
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
    use std::time::Duration;

    use super::PROGRESS_ANIMATION_INTERVAL;
    use super::ProgressEvent;
    use super::ProgressProps;

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                out.push((text.galley.text().to_owned(), rect));
            }
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_texts(child, out);
                }
            }
            _ => {}
        }
    }

    fn collect_spinner_points(shape: &egui::Shape, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Path(path) if !path.stroke.is_empty() => {
                out.extend(path.points.iter().copied());
            }
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_spinner_points(child, out);
                }
            }
            _ => {}
        }
    }

    fn click_at(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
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
        ]
    }

    fn run_widget(
        screen: egui::Rect,
        time: f64,
        events: Vec<egui::Event>,
        paint: impl FnMut(&mut egui::Ui) -> Option<ProgressEvent>,
    ) -> (Vec<(String, egui::Rect)>, Option<ProgressEvent>, Duration) {
        let ctx = egui::Context::default();
        let mut paint = paint;
        let mut emitted = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                emitted = paint(ui);
            },
        );
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }
        let delay = output
            .viewport_output
            .values()
            .map(|viewport| viewport.repaint_delay)
            .min()
            .unwrap_or(Duration::MAX);
        output.drop_without_applying_deltas();
        (texts, emitted, delay)
    }

    #[test]
    fn narrow_cli_page_keeps_cancel_clear_of_progress_text() {
        use crate::ui::cli_install::{CliInstallProps, CliProgressView};
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300., 600.));
        let props = CliInstallProps {
            status: None,
            feedback: None,
            path_hint: None,
            busy: Some(CliProgressView {
                visible: true,
                title: "Installing 'revw'",
                detail: "Writing launcher…",
                fraction: Some(0.25),
            }),
        };
        let (texts, _, _) = run_widget(screen, 0.4, vec![], |ui| {
            let _ = crate::ui::cli_install::show(ui, &props);
            None
        });
        let rect = |label: &str| texts.iter().find(|(text, _)| text == label).unwrap().1;
        let cancel = rect("Cancel");
        assert!(screen.contains_rect(cancel));
        for label in ["Installing 'revw'", "Writing launcher…"] {
            let text = rect(label);
            assert!(
                screen.contains_rect(text) && !text.intersects(cancel),
                "{label} at {text:?}, Cancel at {cancel:?}"
            );
        }
    }

    #[test]
    fn determinate_banner_shows_title_detail_and_cancel_button() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 80.0));
        let props = ProgressProps {
            title: "Opening reviewable",
            detail: "Comparing branches…",
            fraction: Some(0.45),
            cancel_label: Some("Cancel"),
        };
        let (texts, emitted, _) = run_widget(screen, 0.4, Vec::new(), |ui| super::show(ui, &props));
        assert!(emitted.is_none());
        assert!(texts.iter().any(|(text, _)| text == "Opening reviewable"));
        assert!(texts.iter().any(|(text, _)| text == "Comparing branches…"));
        let pos = texts
            .iter()
            .find(|(text, _)| text == "Cancel")
            .map(|(_, rect)| rect.center())
            .expect("Cancel button label should be painted");

        let ctx = egui::Context::default();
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
                events: click_at(pos),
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
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 80.0));
        let props = ProgressProps {
            title: "Indexing symbols",
            detail: "Scanning workspace…",
            fraction: None,
            cancel_label: None,
        };
        let (texts, emitted, _) = run_widget(screen, 0.4, Vec::new(), |ui| super::show(ui, &props));
        assert!(emitted.is_none());
        assert!(texts.iter().any(|(text, _)| text == "Indexing symbols"));
        assert!(texts.iter().any(|(text, _)| text == "Scanning workspace…"));
        assert!(!texts.iter().any(|(text, _)| text == "Cancel"));
    }

    #[test]
    fn status_progress_keeps_left_to_right_visual_order_in_rtl_sides_and_clicks_cancel() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 32.0));
        let props = ProgressProps {
            title: "Opening reviewable",
            detail: "Comparing branches…",
            fraction: Some(0.45),
            cancel_label: Some("Cancel"),
        };
        let ctx = egui::Context::default();
        let paint_rtl = |events: Vec<egui::Event>, time: f64| {
            let mut emitted = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        emitted = super::show_status(ui, &props);
                    });
                },
            );
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
            (texts, emitted)
        };

        let (texts, emitted) = paint_rtl(Vec::new(), 0.1);
        assert!(emitted.is_none());
        let title_rect = texts
            .iter()
            .find(|(text, _)| text == "Opening reviewable")
            .map(|(_, rect)| *rect)
            .expect("title painted");
        let detail_rect = texts
            .iter()
            .find(|(text, _)| text == "Comparing branches…")
            .map(|(_, rect)| *rect)
            .expect("detail painted");
        let cancel_rect = texts
            .iter()
            .find(|(text, _)| text == "Cancel")
            .map(|(_, rect)| *rect)
            .expect("cancel painted");
        assert!(
            title_rect.right() <= detail_rect.left() + 1.0,
            "title should sit left of detail: title={title_rect:?}, detail={detail_rect:?}"
        );
        assert!(
            detail_rect.right() <= cancel_rect.left(),
            "detail should sit left of Cancel: detail={detail_rect:?}, cancel={cancel_rect:?}"
        );

        let (_, clicked) = paint_rtl(click_at(cancel_rect.center()), 0.2);
        assert_eq!(clicked, Some(ProgressEvent::Cancel));
    }

    #[test]
    fn status_progress_without_cancel_omits_button() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 32.0));
        let props = ProgressProps {
            title: "Indexing symbols",
            detail: "12 / 40 files",
            fraction: Some(0.3),
            cancel_label: None,
        };
        let (texts, emitted, _) =
            run_widget(screen, 0.1, Vec::new(), |ui| super::show_status(ui, &props));
        assert!(emitted.is_none());
        assert!(texts.iter().any(|(text, _)| text == "Indexing symbols"));
        assert!(texts.iter().any(|(text, _)| text == "12 / 40 files"));
        assert!(!texts.iter().any(|(text, _)| text == "Cancel"));
    }

    #[test]
    fn overlay_progress_anchors_to_bottom_right_and_handles_cancel() {
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 640.0));
        let props = ProgressProps {
            title: "Resolving names",
            detail: "Loading workspace…",
            fraction: None,
            cancel_label: Some("Cancel"),
        };
        let ctx = egui::Context::default();
        let paint_overlay = |events: Vec<egui::Event>, time: f64| {
            let mut emitted = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(anchor),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    emitted = super::show_overlay(ui, anchor, &props);
                },
            );
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
            (texts, emitted)
        };

        // Two layout frames so Area settles its intrinsic size with RIGHT_BOTTOM pivot.
        let _ = paint_overlay(Vec::new(), 0.1);
        let (texts, emitted) = paint_overlay(Vec::new(), 0.2);
        assert!(emitted.is_none());
        let cancel_rect = texts
            .iter()
            .find(|(text, _)| text == "Cancel")
            .map(|(_, rect)| *rect)
            .expect("overlay Cancel button painted");
        assert!(
            cancel_rect.right() > anchor.right() - 60.0 && cancel_rect.right() <= anchor.right(),
            "overlay should sit near right edge: {cancel_rect:?}"
        );
        assert!(
            cancel_rect.bottom() > anchor.bottom() - 60.0
                && cancel_rect.bottom() <= anchor.bottom(),
            "overlay should sit near bottom edge: {cancel_rect:?}"
        );

        let (_, clicked) = paint_overlay(click_at(cancel_rect.center()), 0.3);
        assert_eq!(clicked, Some(ProgressEvent::Cancel));
    }

    #[test]
    fn spinner_advances_across_frames_with_gentle_animation_interval() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
        let ctx = egui::Context::default();
        let run_spinner = |time: f64| {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    super::paint_spinner(ui, 12.0);
                },
            );
            let mut points = Vec::new();
            for clipped in &output.shapes {
                collect_spinner_points(&clipped.shape, &mut points);
            }
            let delay = output
                .viewport_output
                .values()
                .map(|viewport| viewport.repaint_delay)
                .min()
                .unwrap_or(Duration::MAX);
            output.drop_without_applying_deltas();
            (points, delay)
        };

        // Warm up initial layout frames so one-time 0ms sizing repaints settle.
        for step in 0..3 {
            let _ = run_spinner(f64::from(step) * 0.05);
        }

        let (earlier, earlier_delay) = run_spinner(0.2);
        let (later, later_delay) = run_spinner(0.45);
        for points in [&earlier, &later] {
            let bounds = egui::Rect::from_points(points);
            assert!(
                bounds.is_positive() && screen.contains_rect(bounds),
                "spinner must draw a visible arc in each frame: {bounds:?}"
            );
        }
        assert_ne!(earlier, later, "spinner angle must advance with frame time");
        assert!(
            earlier_delay > Duration::ZERO && earlier_delay <= PROGRESS_ANIMATION_INTERVAL,
            "spinner must tick at a gentle interval rather than 0ms: {earlier_delay:?}"
        );
        assert!(
            later_delay > Duration::ZERO && later_delay <= PROGRESS_ANIMATION_INTERVAL,
            "spinner must tick at a gentle interval rather than 0ms: {later_delay:?}"
        );
    }
}
