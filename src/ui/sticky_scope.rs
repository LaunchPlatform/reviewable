//! Pinned scope names above the code the reviewer is reading.
//!
//! The lines float over the viewport. They do not insert a panel, so the code
//! does not jump when a scope sticks or lets go.

/// One pinned scope, already limited to the innermost few.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct StickyScopeLine<'a> {
    /// Signature shown on the pin. The host trims the source indent.
    pub label: &'a str,
}

/// Where the pins sit for one frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct StickyScopeProps<'a> {
    /// Code viewport, in screen coordinates. Pins stay inside it.
    pub viewport: egui::Rect,
    pub lines: &'a [StickyScopeLine<'a>],
    /// Left inset so the label lines up with the code text, past the gutter.
    pub text_inset: f32,
    pub row_height: f32,
    /// A toolbar that must remain visible above the pins.
    pub avoid: Option<egui::Rect>,
}

/// The reviewer clicked a pin. `index` is into [`StickyScopeProps::lines`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum StickyScopeEvent {
    /// The pin at `index` was clicked.
    Activate { index: usize },
}

/// What the pins did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::ui) struct StickyScopeReport {
    /// Painted stack, when any pins were drawn.
    pub rect: Option<egui::Rect>,
    pub event: Option<StickyScopeEvent>,
}

const CODE_FONT: f32 = 13.0;
const SCROLLBAR_GAP: f32 = 14.0;

/// Paints the pins and reports a click. Nothing is drawn when `lines` is empty.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &StickyScopeProps<'_>) -> StickyScopeReport {
    if props.lines.is_empty()
        || props.row_height < 1.0
        || props.viewport.height() < props.row_height
    {
        return StickyScopeReport::default();
    }
    let mut top = props.viewport.top();
    if let Some(avoid) = props.avoid
        && avoid.intersects(props.viewport)
    {
        top = top.max(avoid.bottom());
    }
    let height = props.row_height * crate::count_f32(props.lines.len());
    let bottom = (top + height).min(props.viewport.bottom());
    let right = (props.viewport.right() - SCROLLBAR_GAP).max(props.viewport.left() + 1.0);
    let rect = egui::Rect::from_min_max(
        egui::pos2(props.viewport.left(), top),
        egui::pos2(right.min(props.viewport.right()), bottom),
    );
    if rect.height() < props.row_height || rect.width() < 8.0 {
        return StickyScopeReport::default();
    }
    let mut activated = None;
    let fill_idle = ui.visuals().extreme_bg_color;
    egui::Area::new(ui.make_persistent_id("sticky-scopes"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.left_top())
        .constrain_to(props.viewport)
        .movable(false)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            ui.set_min_width(rect.width());
            ui.set_max_width(rect.width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, line) in props.lines.iter().enumerate() {
                let (row_rect, response) = ui.allocate_exact_size(
                    egui::vec2(rect.width(), props.row_height),
                    egui::Sense::click(),
                );
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let fill = if response.hovered() {
                    egui::Color32::from_rgb(46, 54, 72)
                } else {
                    fill_idle
                };
                ui.painter().rect_filled(row_rect, 0.0, fill);
                ui.painter().hline(
                    row_rect.x_range(),
                    row_rect.bottom() - 0.5,
                    egui::Stroke::new(1.0, egui::Color32::from_gray(72)),
                );
                let text_left = row_rect.left() + props.text_inset.max(0.0);
                let text_rect = egui::Rect::from_min_max(
                    egui::pos2(text_left, row_rect.top()),
                    row_rect.right_bottom(),
                );
                if text_rect.width() > 4.0 {
                    ui.painter().with_clip_rect(text_rect).text(
                        text_rect.left_top() + egui::vec2(0.0, 1.0),
                        egui::Align2::LEFT_TOP,
                        line.label,
                        egui::FontId::monospace(CODE_FONT),
                        egui::Color32::from_gray(220),
                    );
                }
                if response.clicked() {
                    activated = Some(StickyScopeEvent::Activate { index });
                }
            }
        });
    StickyScopeReport {
        rect: Some(rect),
        event: activated,
    }
}
