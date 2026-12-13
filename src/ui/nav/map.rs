//! Borderless floating video-game-style navigation minimap HUD painted near bottom center.

use super::EdgeOverflow;
use super::KeyFlashView;
use super::NavKey;
use super::NavMapModel;
use super::NavNodeLabel;
use super::StackedViewTab;
use super::TransitionView;
use super::ViewStack;
use super::ViewStep;
use super::state::TransitionKind;
use crate::ui::kit::clamped_u8;

/// Maximum width of the floating minimap overlay.
const MAX_HUD_WIDTH: f32 = 900.0;
/// Minimum width so the three spatial columns remain legible on narrow windows.
const MIN_HUD_WIDTH: f32 = 480.0;
/// Vertical clearance above the bottom edge of the viewport anchor.
const BOTTOM_MARGIN: f32 = 18.0;
/// Slide distance in pixels for horizontal level transitions (`H` / `L`).
const LEVEL_SLIDE_PX: f32 = 28.0;
/// Slide distance in pixels for vertical sibling transitions (`J` / `K`).
const SIBLING_SLIDE_PX: f32 = 18.0;
/// Vertical step between each recessed Z-space view tab peeking above the center card.
const STACK_PEEK_STEP_Y: f32 = 21.0;
/// Horizontal inset per Z-depth level so deeper tabs narrow in perspective.
const STACK_INSET_STEP_X: f32 = 12.0;

/// User interaction triggered by clicking a node or view tab inside the floating map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NavMapEvent {
    Key(NavKey),
}

/// Output reported by [`show`] for one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::ui) struct NavMapReport {
    pub(in crate::ui) events: Vec<NavMapEvent>,
    pub(in crate::ui) rect: Option<egui::Rect>,
    pub(in crate::ui) hovered: bool,
}

#[derive(Clone, Copy)]
struct Palette {
    opacity: f32,
    scrim_rgb: [u8; 3],
    node_bg: egui::Color32,
    node_border: egui::Color32,
    current_bg: egui::Color32,
    current_border: egui::Color32,
    stack_bg: egui::Color32,
    stack_border: egui::Color32,
    accent: egui::Color32,
    text_strong: egui::Color32,
    text_muted: egui::Color32,
    keycap_bg: egui::Color32,
    keycap_border: egui::Color32,
    visual_bg: egui::Color32,
    visual_border: egui::Color32,
    connector: egui::Color32,
}

impl Palette {
    fn new(opacity: f32, bg_fill: egui::Color32) -> Self {
        let a = opacity.clamp(0.0, 1.0);
        Self {
            opacity: a,
            scrim_rgb: [bg_fill.r(), bg_fill.g(), bg_fill.b()],
            node_bg: rgba(24, 29, 39, 214.0 * a),
            node_border: rgba(74, 86, 110, 148.0 * a),
            current_bg: rgba(28, 46, 72, 238.0 * a),
            current_border: rgba(104, 180, 255, 232.0 * a),
            stack_bg: rgba(22, 30, 44, 218.0 * a),
            stack_border: rgba(88, 120, 162, 165.0 * a),
            accent: rgba(104, 186, 255, 255.0 * a),
            text_strong: rgba(240, 245, 253, 255.0 * a),
            text_muted: rgba(158, 172, 196, 255.0 * a),
            keycap_bg: rgba(38, 46, 62, 232.0 * a),
            keycap_border: rgba(96, 110, 138, 200.0 * a),
            visual_bg: rgba(86, 58, 24, 224.0 * a),
            visual_border: rgba(238, 178, 78, 225.0 * a),
            connector: rgba(96, 116, 148, 145.0 * a),
        }
    }

    fn scrim(&self, alpha: f32) -> egui::Color32 {
        rgba(
            self.scrim_rgb[0],
            self.scrim_rgb[1],
            self.scrim_rgb[2],
            alpha * self.opacity,
        )
    }

    fn faded(color: egui::Color32, factor: f32) -> egui::Color32 {
        let scale = factor.clamp(0.0, 1.0);
        egui::Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            clamped_u8(f32::from(color.a()) * scale),
        )
    }
}

/// Paints the borderless floating navigation minimap near the bottom center of `model.anchor`.
pub(in crate::ui) fn show(ui: &mut egui::Ui, model: &NavMapModel<'_>) -> NavMapReport {
    let mut report = NavMapReport::default();
    if model.opacity <= 0.001 {
        return report;
    }
    let bg_fill = ui.visuals().panel_fill;
    let palette = Palette::new(model.opacity, bg_fill);
    let area_id = ui.make_persistent_id("floating-nav-map");
    let hud_width = (model.anchor.width() - 28.0).clamp(MIN_HUD_WIDTH, MAX_HUD_WIDTH);
    let origin = egui::pos2(
        model.anchor.center().x,
        model.anchor.bottom() - BOTTOM_MARGIN,
    );
    let shown = egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .pivot(egui::Align2::CENTER_BOTTOM)
        .movable(false)
        .interactable(true)
        .constrain_to(model.anchor)
        .show(ui.ctx(), |ui| {
            // No border stroke or sharp box: the HUD paints its own soft feathered atmosphere.
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(20, 14))
                .show(ui, |ui| {
                    ui.set_width(hud_width);
                    paint_hud(ui, model, &palette, &mut report.events);
                });
        });
    let rect = shown.response.rect;
    report.rect = Some(rect);
    report.hovered = ui
        .ctx()
        .input(|input| input.pointer.hover_pos().is_some_and(|p| rect.contains(p)));
    report
}

fn paint_hud(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let stack_depth = model
        .view_stack
        .as_ref()
        .map_or(0, |stack| stack.behind.len());
    let has_banner = model.visual_banner.is_some() || model.notice.is_some();
    let stack_extra = stack_height(stack_depth);
    let canvas_height = 204.0 + stack_extra + if has_banner { 26.0 } else { 0.0 };
    let (hud_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), canvas_height),
        egui::Sense::hover(),
    );

    paint_feathered_backdrop(ui.painter(), hud_rect, palette);
    paint_header_label(ui.painter(), hud_rect, model, palette);

    let (shift_x, shift_y) = transition_offset(model.transition);
    let body_top = hud_rect.top() + 22.0;
    let body_bottom = hud_rect.bottom() - if has_banner { 30.0 } else { 8.0 };
    let body_rect = egui::Rect::from_min_max(
        egui::pos2(hud_rect.left() + 8.0, body_top),
        egui::pos2(hud_rect.right() - 8.0, body_bottom),
    );
    let center_rect = center_card_rect(body_rect, stack_extra, shift_x, shift_y);

    let layout = SpatialLayout {
        body_rect,
        center_rect,
        stack_extra,
    };

    paint_left_ancestors(ui, model, palette, &layout, events);
    paint_vertical_siblings(ui, model, palette, &layout, events);
    paint_right_child(ui, model, palette, &layout, events);
    paint_center_z_stack(ui, model, palette, &layout, events);

    if has_banner {
        paint_bottom_banner(ui.painter(), hud_rect, model, palette);
    }

    paint_edge_fades(ui.painter(), hud_rect, model.overflow, palette);
}

struct SpatialLayout {
    body_rect: egui::Rect,
    center_rect: egui::Rect,
    stack_extra: f32,
}

fn stack_height(behind_count: usize) -> f32 {
    match behind_count {
        0 => 0.0,
        1 => STACK_PEEK_STEP_Y + 4.0,
        _ => STACK_PEEK_STEP_Y * 2.0 + 4.0,
    }
}

fn center_card_rect(body: egui::Rect, stack_extra: f32, shift_x: f32, shift_y: f32) -> egui::Rect {
    let width = (body.width() * 0.36).clamp(210.0, 268.0);
    let height = 66.0;
    // Shift slightly downward when Z-stack lips peek above the front card so K siblings stay balanced.
    let cy = body.center().y + stack_extra * 0.32 + shift_y;
    let cx = body.center().x + shift_x;
    egui::Rect::from_center_size(egui::pos2(cx, cy), egui::vec2(width, height))
}

/// Paints a soft, borderless multi-ring feathered atmosphere so the HUD floats like a game minimap
/// and dissolves seamlessly into the underlying code instead of ending at a sharp rectangle.
fn paint_feathered_backdrop(painter: &egui::Painter, rect: egui::Rect, palette: &Palette) {
    const LAYERS: usize = 12;
    for step in 0..LAYERS {
        let ratio = narrow_f32(step) / narrow_f32(LAYERS - 1);
        // Outer layers expand slightly and are near-transparent; inner core is denser for legibility.
        let inset_x = ratio * rect.width() * 0.14;
        let inset_y = ratio * rect.height() * 0.16;
        let layer_rect = rect.shrink2(egui::vec2(inset_x, inset_y));
        if layer_rect.width() <= 4.0 || layer_rect.height() <= 4.0 {
            continue;
        }
        let radius = 38.0 - ratio * 16.0;
        let alpha = 10.0 + ratio * ratio * 24.0;
        painter.rect_filled(layer_rect, radius, palette.scrim(alpha));
    }
    // Soft ambient radial glow behind the active center card.
    let core = rect.shrink2(egui::vec2(rect.width() * 0.22, rect.height() * 0.22));
    if core.width() > 8.0 && core.height() > 8.0 {
        painter.rect_filled(core, 26.0, rgba(16, 22, 34, 64.0 * palette.opacity));
    }
}

fn paint_header_label(
    painter: &egui::Painter,
    hud_rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
) {
    let title_pos = egui::pos2(hud_rect.center().x, hud_rect.top() + 8.0);
    painter.text(
        title_pos,
        egui::Align2::CENTER_TOP,
        model.level_title.to_uppercase(),
        egui::FontId::proportional(10.0),
        Palette::faded(palette.text_muted, 0.78),
    );
}

fn paint_left_ancestors(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    if model.ancestors.is_empty() {
        return;
    }
    let gap = 16.0;
    let available_left = (layout.center_rect.left() - layout.body_rect.left() - gap).max(0.0);
    if available_left < 72.0 {
        return;
    }

    let mut cursor_right = layout.center_rect.left() - gap;
    let y_center = layout.center_rect.center().y;
    let count = model.ancestors.len();

    for (rev_idx, node) in model.ancestors.iter().rev().enumerate() {
        let is_immediate = rev_idx == 0;
        let width = if is_immediate {
            (available_left * 0.62).clamp(112.0, 178.0)
        } else {
            (available_left * 0.42).clamp(84.0, 134.0)
        };
        let height = if is_immediate { 50.0 } else { 42.0 };
        let rect = egui::Rect::from_min_max(
            egui::pos2(cursor_right - width, y_center - height * 0.5),
            egui::pos2(cursor_right, y_center + height * 0.5),
        );
        if rect.right() <= layout.body_rect.left() + 6.0 {
            break;
        }
        let fade = if is_immediate {
            0.94
        } else {
            0.52 / narrow_f32(rev_idx)
        };

        // Connector from this ancestor's right edge to the next node's left edge.
        let line_end_x = if is_immediate {
            layout.center_rect.left()
        } else {
            cursor_right + gap
        };
        ui.painter().line_segment(
            [
                egui::pos2(rect.right(), y_center),
                egui::pos2(line_end_x, y_center),
            ],
            egui::Stroke::new(1.2, Palette::faded(palette.connector, fade)),
        );

        let flash = node
            .key_hint
            .map_or(0.0, |key| flash_strength(model.key_flash, key));
        let clipped_rect = rect.intersect(layout.body_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped_rect,
            &NodePillProps {
                node,
                palette,
                fade,
                flash,
                is_current: NodeEmphasis::Normal,
                id_salt: ("nav-ancestor", count.saturating_sub(rev_idx)),
            },
        );
        if clicked && is_immediate {
            events.push(NavMapEvent::Key(NavKey::H));
        }

        cursor_right = rect.left() - gap;
        if cursor_right <= layout.body_rect.left() + 10.0 {
            break;
        }
    }
}

fn paint_vertical_siblings(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let cx = layout.center_rect.center().x;
    let pill_w = (layout.center_rect.width() * 0.88).clamp(158.0, 224.0);
    let pill_h = 30.0;
    let gap = 10.0;
    let stack_top_y = layout.center_rect.top() - layout.stack_extra;

    // Siblings above (K): sit cleanly above the top of the Z-space view stack.
    let mut cursor_bottom = stack_top_y - gap;
    for (rev_idx, node) in model.siblings_above.iter().rev().enumerate() {
        let is_immediate = rev_idx == 0;
        let rect = egui::Rect::from_min_max(
            egui::pos2(cx - pill_w * 0.5, cursor_bottom - pill_h),
            egui::pos2(cx + pill_w * 0.5, cursor_bottom),
        );
        if rect.bottom() <= layout.body_rect.top() + 2.0 {
            break;
        }
        let fade = if is_immediate { 0.90 } else { 0.44 };
        let connector_bottom = if is_immediate {
            stack_top_y
        } else {
            cursor_bottom + gap
        };
        ui.painter().line_segment(
            [
                egui::pos2(cx, rect.bottom()),
                egui::pos2(cx, connector_bottom),
            ],
            egui::Stroke::new(1.1, Palette::faded(palette.connector, fade)),
        );
        let flash = node
            .key_hint
            .map_or(0.0, |key| flash_strength(model.key_flash, key));
        let clipped = rect.intersect(layout.body_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped,
            &NodePillProps {
                node,
                palette,
                fade,
                flash,
                is_current: NodeEmphasis::Normal,
                id_salt: ("nav-above", rev_idx),
            },
        );
        if clicked && is_immediate {
            events.push(NavMapEvent::Key(NavKey::K));
        }
        cursor_bottom = rect.top() - gap;
    }

    // Siblings below (J): sit cleanly below the front center card.
    let mut cursor_top = layout.center_rect.bottom() + gap;
    for (idx, node) in model.siblings_below.iter().enumerate() {
        let is_immediate = idx == 0;
        let rect = egui::Rect::from_min_max(
            egui::pos2(cx - pill_w * 0.5, cursor_top),
            egui::pos2(cx + pill_w * 0.5, cursor_top + pill_h),
        );
        if rect.top() >= layout.body_rect.bottom() - 2.0 {
            break;
        }
        let fade = if is_immediate { 0.90 } else { 0.44 };
        let connector_top = if is_immediate {
            layout.center_rect.bottom()
        } else {
            cursor_top - gap
        };
        ui.painter().line_segment(
            [egui::pos2(cx, connector_top), egui::pos2(cx, rect.top())],
            egui::Stroke::new(1.1, Palette::faded(palette.connector, fade)),
        );
        let flash = node
            .key_hint
            .map_or(0.0, |key| flash_strength(model.key_flash, key));
        let clipped = rect.intersect(layout.body_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped,
            &NodePillProps {
                node,
                palette,
                fade,
                flash,
                is_current: NodeEmphasis::Normal,
                id_salt: ("nav-below", idx),
            },
        );
        if clicked && is_immediate {
            events.push(NavMapEvent::Key(NavKey::J));
        }
        cursor_top = rect.bottom() + gap;
    }
}

/// Paints the active center card with any alternative `Tab` / `Shift+Tab` views stacked behind it
/// in vertical Z-space so each deeper view peeks out above the top edge like a browser tab lip.
fn paint_center_z_stack(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let view_lift = view_switch_lift(model.transition);
    if let Some(stack) = &model.view_stack {
        paint_recessed_z_tabs(
            ui,
            layout.center_rect,
            stack,
            model.key_flash,
            view_lift,
            palette,
            events,
        );
    }

    // Front active card animates subtly forward along Z/Y when switching views.
    let front_rect = layout
        .center_rect
        .translate(egui::vec2(0.0, -view_lift.front_dy))
        .shrink2(egui::vec2(view_lift.front_inset_x, 0.0));
    paint_front_center_card(ui, front_rect, model, palette);
}

#[derive(Clone, Copy, Default)]
struct ViewLift {
    front_dy: f32,
    front_inset_x: f32,
    back_settle_dy: f32,
}

fn view_switch_lift(transition: Option<TransitionView>) -> ViewLift {
    let Some(tr) = transition else {
        return ViewLift::default();
    };
    let rem = (1.0 - tr.eased).clamp(0.0, 1.0);
    match tr.kind {
        TransitionKind::ViewSwitch(ViewStep::Next) => ViewLift {
            front_dy: STACK_PEEK_STEP_Y * 0.85 * rem,
            front_inset_x: STACK_INSET_STEP_X * 0.85 * rem,
            back_settle_dy: 6.0 * rem,
        },
        TransitionKind::ViewSwitch(ViewStep::Prev) => ViewLift {
            front_dy: STACK_PEEK_STEP_Y * 1.25 * rem,
            front_inset_x: STACK_INSET_STEP_X * 1.3 * rem,
            back_settle_dy: -6.0 * rem,
        },
        _ => ViewLift::default(),
    }
}

fn paint_recessed_z_tabs(
    ui: &mut egui::Ui,
    front_rect: egui::Rect,
    stack: &ViewStack,
    key_flash: Option<KeyFlashView>,
    lift: ViewLift,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    // Draw furthest Z-card first so closer cards layer naturally in front of deeper ones.
    for (idx, tab) in stack.behind.iter().enumerate().rev() {
        let depth = narrow_f32(idx + 1);
        let inset_x = STACK_INSET_STEP_X * depth;
        let peek_y = STACK_PEEK_STEP_Y * depth + lift.back_settle_dy * (depth * 0.5);
        let card_rect = egui::Rect::from_min_max(
            egui::pos2(front_rect.left() + inset_x, front_rect.top() - peek_y),
            egui::pos2(front_rect.right() - inset_x, front_rect.top() + 14.0),
        );
        let depth_fade = if idx == 0 { 0.86 } else { 0.62 };
        let flash = flash_strength(key_flash, tab.key);
        let fill = lerp_color(
            Palette::faded(palette.stack_bg, depth_fade),
            palette.current_bg,
            flash * 0.65,
        );
        let border = lerp_color(
            Palette::faded(palette.stack_border, depth_fade),
            palette.accent,
            flash * 0.85,
        );

        let painter = ui.painter();
        painter.rect_filled(card_rect, 8.0, fill);
        painter.rect_stroke(
            card_rect,
            8.0,
            egui::Stroke::new(1.0 + flash * 0.5, border),
            egui::StrokeKind::Inside,
        );

        // Exposed top lip area (browser-tab header strip) for key badge + view label + click.
        let lip_rect = egui::Rect::from_min_max(
            card_rect.min,
            egui::pos2(card_rect.right(), card_rect.top() + STACK_PEEK_STEP_Y),
        );
        paint_stacked_tab_lip(painter, lip_rect, tab, depth_fade, flash, palette);

        let response = ui.interact(
            lip_rect,
            ui.make_persistent_id(("nav-z-tab", idx, tab.label.as_str())),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.rect_stroke(
                card_rect,
                8.0,
                egui::Stroke::new(1.2, Palette::faded(palette.accent, 0.72)),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            events.push(NavMapEvent::Key(tab.key));
        }
    }
}

fn paint_stacked_tab_lip(
    painter: &egui::Painter,
    lip_rect: egui::Rect,
    tab: &StackedViewTab,
    depth_fade: f32,
    flash: f32,
    palette: &Palette,
) {
    let badge_w = paint_keycap(
        painter,
        egui::pos2(lip_rect.left() + 8.0, lip_rect.center().y),
        tab.key.badge(),
        palette,
        depth_fade,
        flash,
    );
    let text_color = lerp_color(
        Palette::faded(palette.text_strong, depth_fade),
        palette.accent,
        flash * 0.5,
    );
    let max_label_w = (lip_rect.width() - badge_w - 22.0).max(40.0);
    let galley = painter.layout(
        tab.label.clone(),
        egui::FontId::proportional(11.0),
        text_color,
        max_label_w,
    );
    let text_pos = egui::pos2(
        lip_rect.left() + 8.0 + badge_w + 7.0,
        lip_rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, text_color);
}

fn paint_front_center_card(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
) {
    let tab_flash = flash_strength(model.key_flash, NavKey::Tab)
        .max(flash_strength(model.key_flash, NavKey::ShiftTab));
    let glow_rect = rect.expand(3.0 + tab_flash * 2.0);
    ui.painter().rect_filled(
        glow_rect,
        12.0,
        Palette::faded(palette.accent, 0.12 + tab_flash * 0.24),
    );
    let fill = lerp_color(
        palette.current_bg,
        rgba(46, 76, 118, 248.0 * palette.opacity),
        tab_flash * 0.5,
    );
    let border = lerp_color(palette.current_border, palette.accent, tab_flash * 0.7);
    ui.painter().rect_filled(rect, 9.0, fill);
    ui.painter().rect_stroke(
        rect,
        9.0,
        egui::Stroke::new(1.5 + tab_flash * 0.5, border),
        egui::StrokeKind::Inside,
    );

    let inner = rect.shrink2(egui::vec2(12.0, 7.0));
    let mut top_y = inner.top();

    // Active view pill at the top of the front card (matching the browser-tab / Z-stack header).
    if let Some(stack) = &model.view_stack {
        let dot_center = egui::pos2(inner.left() + 4.0, top_y + 7.0);
        ui.painter().circle_filled(dot_center, 3.0, palette.accent);
        ui.painter().text(
            egui::pos2(inner.left() + 12.0, top_y + 7.0),
            egui::Align2::LEFT_CENTER,
            &stack.current,
            egui::FontId::proportional(10.5),
            palette.accent,
        );
        top_y += 16.0;
    }

    // Main current node title (e.g. `main.rs` or `main.rs:31`).
    let title_galley = ui.painter().layout(
        model.current.title.clone(),
        egui::FontId::proportional(14.0),
        palette.text_strong,
        inner.width(),
    );
    let title_y = if model.current.detail.is_some() {
        top_y + 1.0
    } else {
        f32::midpoint(top_y, inner.bottom()) - title_galley.size().y * 0.5
    };
    ui.painter().galley(
        egui::pos2(inner.left(), title_y),
        title_galley,
        palette.text_strong,
    );

    if let Some(detail) = &model.current.detail {
        let detail_galley = ui.painter().layout(
            detail.clone(),
            egui::FontId::proportional(10.5),
            palette.text_muted,
            inner.width(),
        );
        let detail_y = (inner.bottom() - detail_galley.size().y).max(title_y + 16.0);
        ui.painter().galley(
            egui::pos2(inner.left(), detail_y),
            detail_galley,
            palette.text_muted,
        );
    }
}

fn paint_right_child(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let gap = 18.0;
    let available_right = (layout.body_rect.right() - layout.center_rect.right() - gap).max(0.0);
    if available_right < 88.0 {
        return;
    }

    let y_center = layout.center_rect.center().y;
    let child_w = (available_right * 0.86).clamp(112.0, 186.0);
    let child_h = 50.0;

    if let Some(child) = &model.child {
        let rect = egui::Rect::from_min_max(
            egui::pos2(layout.center_rect.right() + gap, y_center - child_h * 0.5),
            egui::pos2(
                layout.center_rect.right() + gap + child_w,
                y_center + child_h * 0.5,
            ),
        );
        ui.painter().line_segment(
            [
                egui::pos2(layout.center_rect.right(), y_center),
                egui::pos2(rect.left(), y_center),
            ],
            egui::Stroke::new(1.2, palette.connector),
        );
        let key = child.key_hint.unwrap_or(NavKey::L);
        let flash = flash_strength(model.key_flash, key);
        let clipped = rect.intersect(layout.body_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped,
            &NodePillProps {
                node: child,
                palette,
                fade: 0.94,
                flash,
                is_current: NodeEmphasis::Normal,
                id_salt: ("nav-child", 0_usize),
            },
        );
        if clicked {
            events.push(NavMapEvent::Key(key));
        }

        if let Some((hint_key, label)) = &model.extra_hint {
            let hint_rect = egui::Rect::from_min_size(
                egui::pos2(rect.left(), rect.bottom() + 8.0),
                egui::vec2(child_w, 26.0),
            );
            paint_extra_hint_chip(
                ui,
                hint_rect,
                *hint_key,
                label,
                model.key_flash,
                palette,
                events,
            );
        }
    } else if let Some((hint_key, label)) = &model.extra_hint {
        let hint_rect = egui::Rect::from_min_max(
            egui::pos2(layout.center_rect.right() + gap, y_center - 15.0),
            egui::pos2(layout.center_rect.right() + gap + child_w, y_center + 15.0),
        );
        ui.painter().line_segment(
            [
                egui::pos2(layout.center_rect.right(), y_center),
                egui::pos2(hint_rect.left(), y_center),
            ],
            egui::Stroke::new(1.1, Palette::faded(palette.connector, 0.75)),
        );
        paint_extra_hint_chip(
            ui,
            hint_rect,
            *hint_key,
            label,
            model.key_flash,
            palette,
            events,
        );
    }
}

fn paint_extra_hint_chip(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    key: NavKey,
    label: &str,
    key_flash: Option<KeyFlashView>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let flash = flash_strength(key_flash, key);
    let fill = lerp_color(palette.node_bg, palette.visual_bg, flash * 0.7);
    let border = lerp_color(palette.node_border, palette.visual_border, flash * 0.85);
    ui.painter().rect_filled(rect, 7.0, fill);
    ui.painter().rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0 + flash * 0.4, border),
        egui::StrokeKind::Inside,
    );
    let badge_w = paint_keycap(
        ui.painter(),
        egui::pos2(rect.left() + 7.0, rect.center().y),
        key.badge(),
        palette,
        0.95,
        flash,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 7.0 + badge_w + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.0),
        palette.text_strong,
    );
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("nav-extra-hint", label)),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        events.push(NavMapEvent::Key(key));
    }
}

fn paint_bottom_banner(
    painter: &egui::Painter,
    hud_rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
) {
    let (text, fill, border, text_color) = if let Some(notice) = model.notice {
        (notice, palette.node_bg, palette.accent, palette.text_strong)
    } else if let Some(banner) = &model.visual_banner {
        (
            banner.as_str(),
            palette.visual_bg,
            palette.visual_border,
            palette.text_strong,
        )
    } else {
        return;
    };
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(11.0),
        text_color,
    );
    let pill_w = (galley.size().x + 22.0).min(hud_rect.width() - 28.0);
    let pill_rect = egui::Rect::from_center_size(
        egui::pos2(hud_rect.center().x, hud_rect.bottom() - 14.0),
        egui::vec2(pill_w, 22.0),
    );
    painter.rect_filled(pill_rect, 11.0, fill);
    painter.rect_stroke(
        pill_rect,
        11.0,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            pill_rect.center().x - galley.size().x * 0.5,
            pill_rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        text_color,
    );
}

#[derive(Clone, Copy)]
enum NodeEmphasis {
    Normal,
}

struct NodePillProps<'a, Id: std::hash::Hash> {
    node: &'a NavNodeLabel,
    palette: &'a Palette,
    fade: f32,
    flash: f32,
    is_current: NodeEmphasis,
    id_salt: Id,
}

fn paint_node_pill<Id: std::hash::Hash + std::fmt::Debug>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    hit_rect: egui::Rect,
    props: &NodePillProps<'_, Id>,
) -> bool {
    let NodeEmphasis::Normal = props.is_current;
    let fill = lerp_color(
        Palette::faded(props.palette.node_bg, props.fade),
        props.palette.current_bg,
        props.flash * 0.65,
    );
    let border = lerp_color(
        Palette::faded(props.palette.node_border, props.fade),
        props.palette.accent,
        props.flash * 0.85,
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, fill);
    painter.rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(1.0 + props.flash * 0.5, border),
        egui::StrokeKind::Inside,
    );

    let mut content_left = rect.left() + 8.0;
    if let Some(key) = props.node.key_hint {
        let badge_w = paint_keycap(
            painter,
            egui::pos2(content_left, rect.center().y),
            key.badge(),
            props.palette,
            props.fade,
            props.flash,
        );
        content_left += badge_w + 7.0;
    }

    let max_text_w = (rect.right() - content_left - 8.0).max(24.0);
    let title_color = Palette::faded(props.palette.text_strong, props.fade);
    let title_galley = painter.layout(
        props.node.title.clone(),
        egui::FontId::proportional(12.0),
        title_color,
        max_text_w,
    );

    if let Some(detail) = &props.node.detail
        && rect.height() >= 38.0
    {
        let detail_color = Palette::faded(props.palette.text_muted, props.fade);
        let detail_galley = painter.layout(
            detail.clone(),
            egui::FontId::proportional(10.0),
            detail_color,
            max_text_w,
        );
        let total_h = title_galley.size().y + detail_galley.size().y + 2.0;
        let top_y = rect.center().y - total_h * 0.5;
        painter.galley(egui::pos2(content_left, top_y), title_galley, title_color);
        painter.galley(
            egui::pos2(content_left, top_y + 16.0),
            detail_galley,
            detail_color,
        );
    } else {
        painter.galley(
            egui::pos2(content_left, rect.center().y - title_galley.size().y * 0.5),
            title_galley,
            title_color,
        );
    }

    if hit_rect.width() <= 4.0 || hit_rect.height() <= 4.0 {
        return false;
    }
    let response = ui.interact(
        hit_rect,
        ui.make_persistent_id(&props.id_salt),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        painter.rect_stroke(
            rect,
            8.0,
            egui::Stroke::new(1.2, Palette::faded(props.palette.accent, 0.75)),
            egui::StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn paint_keycap(
    painter: &egui::Painter,
    left_center: egui::Pos2,
    text: &str,
    palette: &Palette,
    fade: f32,
    flash: f32,
) -> f32 {
    let text_color = lerp_color(
        Palette::faded(palette.text_strong, fade),
        rgba(12, 20, 32, 255.0 * palette.opacity),
        flash,
    );
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::monospace(10.0), text_color);
    let width = (galley.size().x + 9.0).max(18.0);
    let height = 17.0;
    let rect = egui::Rect::from_min_size(
        egui::pos2(left_center.x, left_center.y - height * 0.5),
        egui::vec2(width, height),
    );
    let bg = lerp_color(
        Palette::faded(palette.keycap_bg, fade),
        palette.accent,
        flash,
    );
    let border = lerp_color(
        Palette::faded(palette.keycap_border, fade),
        palette.accent,
        flash,
    );
    painter.rect_filled(rect, 4.0, bg);
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        text_color,
    );
    width
}

/// Paints soft edge-fade gradients around the perimeter so nodes dissolve cleanly into the
/// surrounding UI, with stronger blur-like fade on directions where more nodes exist off-edge.
fn paint_edge_fades(
    painter: &egui::Painter,
    rect: egui::Rect,
    overflow: super::state::MapOverflow,
    palette: &Palette,
) {
    let left_strength = if overflow.left == EdgeOverflow::Clipped {
        170.0
    } else {
        70.0
    };
    let right_strength = if overflow.right == EdgeOverflow::Clipped {
        170.0
    } else {
        70.0
    };
    let top_strength = if overflow.top == EdgeOverflow::Clipped {
        155.0
    } else {
        55.0
    };
    let bottom_strength = if overflow.bottom == EdgeOverflow::Clipped {
        155.0
    } else {
        55.0
    };

    paint_horizontal_fade(painter, rect, FadeSide::Left, 44.0, left_strength, palette);
    paint_horizontal_fade(
        painter,
        rect,
        FadeSide::Right,
        44.0,
        right_strength,
        palette,
    );
    paint_vertical_fade(painter, rect, FadeSide::Top, 28.0, top_strength, palette);
    paint_vertical_fade(
        painter,
        rect,
        FadeSide::Bottom,
        28.0,
        bottom_strength,
        palette,
    );
}

#[derive(Clone, Copy)]
enum FadeSide {
    Left,
    Right,
    Top,
    Bottom,
}

fn paint_horizontal_fade(
    painter: &egui::Painter,
    rect: egui::Rect,
    side: FadeSide,
    band_w: f32,
    peak_alpha: f32,
    palette: &Palette,
) {
    const STEPS: usize = 8;
    let step_w = band_w / narrow_f32(STEPS);
    for idx in 0..STEPS {
        let ratio = 1.0 - narrow_f32(idx) / narrow_f32(STEPS);
        let alpha = peak_alpha * ratio * ratio;
        let offset = narrow_f32(idx) * step_w;
        let strip = match side {
            FadeSide::Left => egui::Rect::from_min_max(
                egui::pos2(rect.left() + offset, rect.top()),
                egui::pos2(rect.left() + offset + step_w + 0.5, rect.bottom()),
            ),
            FadeSide::Right => egui::Rect::from_min_max(
                egui::pos2(rect.right() - offset - step_w - 0.5, rect.top()),
                egui::pos2(rect.right() - offset, rect.bottom()),
            ),
            FadeSide::Top | FadeSide::Bottom => continue,
        };
        painter.rect_filled(strip, 0.0, palette.scrim(alpha));
    }
}

fn paint_vertical_fade(
    painter: &egui::Painter,
    rect: egui::Rect,
    side: FadeSide,
    band_h: f32,
    peak_alpha: f32,
    palette: &Palette,
) {
    const STEPS: usize = 6;
    let step_h = band_h / narrow_f32(STEPS);
    for idx in 0..STEPS {
        let ratio = 1.0 - narrow_f32(idx) / narrow_f32(STEPS);
        let alpha = peak_alpha * ratio * ratio;
        let offset = narrow_f32(idx) * step_h;
        let strip = match side {
            FadeSide::Top => egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + offset),
                egui::pos2(rect.right(), rect.top() + offset + step_h + 0.5),
            ),
            FadeSide::Bottom => egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - offset - step_h - 0.5),
                egui::pos2(rect.right(), rect.bottom() - offset),
            ),
            FadeSide::Left | FadeSide::Right => continue,
        };
        painter.rect_filled(strip, 0.0, palette.scrim(alpha));
    }
}

fn transition_offset(transition: Option<TransitionView>) -> (f32, f32) {
    let Some(tr) = transition else {
        return (0.0, 0.0);
    };
    let rem = (1.0 - tr.eased).clamp(0.0, 1.0);
    match tr.kind {
        TransitionKind::LevelIn => (LEVEL_SLIDE_PX * rem, 0.0),
        TransitionKind::LevelOut => (-LEVEL_SLIDE_PX * rem, 0.0),
        TransitionKind::SiblingNext => (0.0, SIBLING_SLIDE_PX * rem),
        TransitionKind::SiblingPrev => (0.0, -SIBLING_SLIDE_PX * rem),
        TransitionKind::ViewSwitch(_) => (0.0, 0.0),
    }
}

fn flash_strength(flash: Option<KeyFlashView>, key: NavKey) -> f32 {
    match flash {
        Some(active) if active.key == key => active.intensity.clamp(0.0, 1.0),
        _ => 0.0,
    }
}

fn rgba(r: u8, g: u8, b: u8, alpha: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, clamped_u8(alpha))
}

fn lerp_color(from: egui::Color32, to: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| clamped_u8(f32::from(a) + (f32::from(b) - f32::from(a)) * t);
    egui::Color32::from_rgba_unmultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

fn narrow_f32(value: usize) -> f32 {
    u16::try_from(value).map_or(f32::from(u16::MAX), f32::from)
}

#[cfg(test)]
mod tests {
    use super::show;
    use crate::ui::nav::HunkItem;
    use crate::ui::nav::NavContext;
    use crate::ui::nav::NavKey;
    use crate::ui::nav::NavState;

    #[test]
    fn floating_map_paints_near_bottom_center_of_anchor() {
        let branches = vec!["add-vim-like-nav".to_owned(), "master".to_owned()];
        let files = ["src/a.rs", "src/main.rs", "src/z.rs"];
        let hunks = [
            HunkItem {
                line: 31,
                summary: "fn main()",
            },
            HunkItem {
                line: 74,
                summary: "fn handle()",
            },
        ];
        let ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "add-vim-like-nav",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/main.rs"),
            hunks: &hunks,
            active_hunk: Some(0),
            line_count: 80,
            active_line: 12,
        };
        let mut nav = NavState::new();
        nav.on_key(NavKey::L, &ctx, 1.0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 720.0));
        let model = nav.model(&ctx, 1.05, anchor, None).expect("hud visible");

        let egui_ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(anchor),
            time: Some(1.05),
            ..Default::default()
        };
        let mut report = None;
        let output = egui_ctx.run_ui(input, |ui| {
            report = Some(show(ui, &model));
        });
        output.drop_without_applying_deltas();
        let rect = report
            .expect("show ran")
            .rect
            .expect("floating map painted a rect");
        assert!(
            (rect.center().x - anchor.center().x).abs() < 4.0,
            "horizontally centered: {rect:?}"
        );
        assert!(
            rect.bottom() > anchor.bottom() - 48.0 && rect.bottom() <= anchor.bottom(),
            "anchored near bottom edge: {rect:?}"
        );
    }
}
