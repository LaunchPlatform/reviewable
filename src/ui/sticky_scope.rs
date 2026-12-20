//! Pinned scope names above the code the reviewer is reading.
//!
//! The lines float over the viewport. They do not insert a panel, so the code
//! does not jump when a scope sticks or lets go.

use crate::ui::text_view::CodeWrap;
use crate::ui::text_view::code_job;

/// One pinned scope, already limited to the innermost few.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct StickyScopeLine<'a> {
    /// Signature shown on the pin, including the source indent.
    pub label: &'a str,
    /// Highlight spans in `label`, from the same tokens as the code row.
    /// Empty when the language has no highlight query.
    pub tokens: &'a [crate::highlight::TokenSpan],
}

/// Screen Y where the stack starts: the top of the code viewport, or just
/// below a find bar that covers that top edge.
///
/// `column_left` is the left edge of the whole code column. A split pane is
/// only part of that column. The find bar is right-aligned in its pane, so
/// measuring the gap from the pane would treat a normal bar as covering the
/// top line and would pin the row under the bar.
pub(in crate::ui) fn stack_screen_top(
    viewport: egui::Rect,
    avoid: Option<egui::Rect>,
    row_height: f32,
    column_left: f32,
) -> f32 {
    let top = viewport.top();
    let Some(avoid) = avoid.filter(|rect| rect.intersects(viewport)) else {
        return top;
    };
    let stack = row_height * crate::count_f32(crate::scope_headers::MAX_STICKY_SCOPES);
    let overlaps = avoid.bottom() > top && avoid.top() < top + stack;
    if overlaps && bar_covers_left(avoid, column_left) {
        top.max(avoid.bottom())
    } else {
        top
    }
}

/// The find bar starts close enough to the code column's left edge that the
/// pins must move below it. A bar further right only shortens the pins.
fn bar_covers_left(avoid: egui::Rect, column_left: f32) -> bool {
    avoid.left() - column_left < 120.0
}

/// Right edge of one pin stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum StickyEdge {
    /// Leave a gap so the pins do not cover the code scrollbar.
    Scrollbar,
    /// Use the pane edge. The scrollbar belongs to the other pane.
    Pane,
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
    /// Whether this stack shares its right edge with the scrollbar.
    pub edge: StickyEdge,
    /// Left edge of the whole code column, for the find-bar overlap test.
    pub column_left: f32,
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

const SCROLLBAR_GAP: f32 = 14.0;

/// Foreground layer of the pin stack in this `Ui` scope.
///
/// The Zen highlight stroke is painted on this same layer, after the pins, so
/// it sits on the frame without covering the Zen HUD. A new unregistered
/// foreground layer is drawn after every area, including that HUD.
pub(in crate::ui) fn pin_layer_id(scope: egui::Id) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, scope.with("sticky-scopes"))
}

/// Paints the pins and reports a click. Nothing is drawn when `lines` is empty.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &StickyScopeProps<'_>) -> StickyScopeReport {
    if props.lines.is_empty()
        || props.row_height < 1.0
        || props.viewport.height() < props.row_height
    {
        return StickyScopeReport::default();
    }
    let top = stack_screen_top(
        props.viewport,
        props.avoid,
        props.row_height,
        props.column_left,
    );
    let height = props.row_height * crate::count_f32(props.lines.len());
    let bottom = (top + height).min(props.viewport.bottom());
    let mut right = props.viewport.right();
    if props.edge == StickyEdge::Scrollbar {
        right = (right - SCROLLBAR_GAP).max(props.viewport.left() + 1.0);
    }
    if let Some(avoid) = props.avoid
        && avoid.intersects(props.viewport)
        && top < avoid.bottom()
        && !bar_covers_left(avoid, props.column_left)
    {
        right = right.min(avoid.left() - 4.0);
    }
    let rect = egui::Rect::from_min_max(
        egui::pos2(props.viewport.left(), top),
        egui::pos2(right.min(props.viewport.right()), bottom),
    );
    if rect.height() < props.row_height || rect.width() < 8.0 {
        return StickyScopeReport::default();
    }
    let mut activated = None;
    let fill_idle = ui.visuals().extreme_bg_color;
    let limit = egui::Rect::from_min_max(
        egui::pos2(props.viewport.left(), top),
        props.viewport.right_bottom(),
    );
    // The pin is already at `rect`. A fade would blank it for a moment when the
    // stack first appears, and a constrain pass would slide it using last
    // frame's size. The limit still clips the text.
    egui::Area::new(pin_layer_id(ui.scope_id()).id)
        .order(egui::Order::Foreground)
        .fixed_pos(rect.left_top())
        .constrain_to(limit)
        .constrain(false)
        .fade_in(false)
        .movable(false)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            ui.set_min_width(rect.width());
            ui.set_max_width(rect.width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, line) in props.lines.iter().enumerate() {
                if paint_pin_line(ui, props, line, fill_idle, rect.width()) {
                    activated = Some(StickyScopeEvent::Activate { index });
                }
            }
        });
    StickyScopeReport {
        rect: Some(rect),
        event: activated,
    }
}

fn paint_pin_line(
    ui: &mut egui::Ui,
    props: &StickyScopeProps<'_>,
    line: &StickyScopeLine<'_>,
    fill_idle: egui::Color32,
    width: f32,
) -> bool {
    let (row_rect, response) =
        ui.allocate_exact_size(egui::vec2(width, props.row_height), egui::Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let shade = crate::ui::appearance::Shade::current(ui);
    let fill = if response.hovered() {
        match shade {
            crate::ui::appearance::Shade::Dark => egui::Color32::from_rgb(46, 54, 72),
            crate::ui::appearance::Shade::Light => egui::Color32::from_rgb(226, 234, 246),
        }
    } else {
        fill_idle
    };
    ui.painter().rect_filled(row_rect, 0.0, fill);
    let rule = match shade {
        crate::ui::appearance::Shade::Dark => egui::Color32::from_gray(72),
        crate::ui::appearance::Shade::Light => egui::Color32::from_gray(210),
    };
    ui.painter().hline(
        row_rect.x_range(),
        row_rect.bottom() - 0.5,
        egui::Stroke::new(1.0, rule),
    );
    let text_left = row_rect.left() + props.text_inset.max(0.0);
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(text_left, row_rect.top()),
        row_rect.right_bottom(),
    );
    if text_rect.width() > 4.0 {
        let fallback = if response.hovered() && shade == crate::ui::appearance::Shade::Dark {
            egui::Color32::from_gray(230)
        } else {
            ui.visuals().text_color()
        };
        let font = crate::ui::appearance::code_metrics(ui.ctx()).font;
        let job = code_job(
            line.label,
            line.tokens,
            fallback,
            CodeWrap::Scroll,
            &font,
            shade,
        );
        let galley = ui.painter().layout_job(job);
        ui.painter().with_clip_rect(text_rect).galley(
            text_rect.left_top() + egui::vec2(0.0, 1.0),
            galley,
            fallback,
        );
    }
    response.clicked()
}
