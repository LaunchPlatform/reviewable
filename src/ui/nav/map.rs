//! Floating component-only navigation minimap HUD with a 3D rolling-wheel center card.

use std::f32::consts::FRAC_PI_2;
use std::f32::consts::PI;
use std::sync::Arc;

use super::EdgeOverflow;
use super::KeyFlashView;
use super::NavKey;
use super::NavMapModel;
use super::NavNodeLabel;
use super::StackedViewTab;
use super::TransitionView;
use super::ViewStack;
use super::ViewStep;
use super::WheelBoundary;
use super::state::TransitionKind;
use crate::git::FileListMark;
use crate::git::FileStat;
use crate::ui::kit::{self, AnnotationKind, clamped_u8};
use crate::ui::sidebar::added_count_color;
use crate::ui::sidebar::removed_count_color;

/// Maximum width of the floating minimap cluster.
const MAX_HUD_WIDTH: f32 = 1040.0;
/// Minimum width so left ancestors, center rolling wheel, and right child stay legible.
const MIN_HUD_WIDTH: f32 = 560.0;
/// Vertical clearance above the bottom edge of the viewport anchor.
const BOTTOM_MARGIN: f32 = 18.0;
/// Height of the big center card frame containing the active view header and 3D wheel.
const CENTER_CARD_HEIGHT: f32 = 198.0;
/// Height of the active view header strip inside the top of the center card.
const CENTER_HEADER_HEIGHT: f32 = 28.0;
/// Vertical step between each recessed Z-space view tab peeking above the center card.
const STACK_PEEK_STEP_Y: f32 = 24.0;
/// Horizontal inset per Z-depth level so deeper tabs narrow in perspective.
const STACK_INSET_STEP_X: f32 = 16.0;
/// Angular spacing (radians) per item on the 3D rolling cylinder (~31 degrees).
const WHEEL_STEP_RAD: f32 = 0.54;

/// User interaction triggered by clicking a node, wheel row, keycap, or view tab.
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
    node_bg: egui::Color32,
    node_border: egui::Color32,
    wheel_bg: egui::Color32,
    wheel_border: egui::Color32,
    reticle_bg: egui::Color32,
    reticle_line: egui::Color32,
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
    shadow: egui::Color32,
}

impl Palette {
    fn new(ui: &egui::Ui, opacity: f32) -> Self {
        let a = opacity.clamp(0.0, 1.0);
        if !ui.visuals().dark_mode {
            return Self {
                opacity: a,
                node_bg: rgba(244, 248, 255, 251. * a),
                node_border: rgba(134, 154, 185, 235. * a),
                wheel_bg: rgba(255, 255, 255, 253. * a),
                wheel_border: rgba(42, 95, 176, 240. * a),
                reticle_bg: rgba(197, 222, 255, 180. * a),
                reticle_line: rgba(59, 116, 194, 200. * a),
                stack_bg: rgba(228, 237, 250, 249. * a),
                stack_border: rgba(95, 126, 168, 230. * a),
                accent: rgba(16, 76, 158, 255. * a),
                text_strong: rgba(19, 34, 56, 255. * a),
                text_muted: rgba(61, 78, 103, 255. * a),
                keycap_bg: rgba(225, 236, 253, 255. * a),
                keycap_border: rgba(119, 146, 183, 235. * a),
                visual_bg: rgba(255, 240, 200, 250. * a),
                visual_border: rgba(165, 98, 11, 235. * a),
                connector: rgba(77, 103, 142, 200. * a),
                shadow: rgba(23, 47, 81, 48. * a),
            };
        }
        Self {
            opacity: a,
            node_bg: rgba(20, 25, 34, 232.0 * a),
            node_border: rgba(84, 98, 124, 178.0 * a),
            wheel_bg: rgba(18, 24, 36, 240.0 * a),
            wheel_border: rgba(102, 178, 255, 224.0 * a),
            reticle_bg: rgba(44, 78, 124, 132.0 * a),
            reticle_line: rgba(108, 186, 255, 168.0 * a),
            stack_bg: rgba(22, 30, 44, 228.0 * a),
            stack_border: rgba(92, 126, 172, 178.0 * a),
            accent: rgba(108, 188, 255, 255.0 * a),
            text_strong: rgba(242, 246, 254, 255.0 * a),
            text_muted: rgba(158, 172, 198, 255.0 * a),
            keycap_bg: rgba(34, 42, 58, 238.0 * a),
            keycap_border: rgba(102, 118, 148, 205.0 * a),
            visual_bg: rgba(88, 60, 24, 232.0 * a),
            visual_border: rgba(240, 180, 78, 230.0 * a),
            connector: rgba(106, 126, 160, 150.0 * a),
            shadow: rgba(0, 0, 0, 110.0 * a),
        }
    }

    // Recessed light cards need an opaque enough backing to hide the code below.
    fn backing(ui: &egui::Ui, color: egui::Color32, fade: f32) -> egui::Color32 {
        let amount = if ui.visuals().dark_mode {
            fade
        } else {
            1. - (1. - fade.clamp(0., 1.)).powi(4)
        };
        Self::faded(color, amount)
    }

    fn faded(color: egui::Color32, factor: f32) -> egui::Color32 {
        // Color32 already stores premultiplied channels.
        color.gamma_multiply(factor.clamp(0., 1.))
    }
}

// A new appearance starts after a frame away. Changing the line or range
// while the same hint is visible must not restart its animation.
fn entrance(ui: &egui::Ui, id: egui::Id) -> f32 {
    let frame = ui.ctx().cumulative_frame_nr();
    let now = ui.input(|input| input.time);
    let start = ui.data_mut(|data| {
        let state = data.get_temp_mut_or_insert_with(id, || (frame, now));
        if frame.saturating_sub(state.0) > 1 {
            state.1 = now;
        }
        state.0 = frame;
        state.1
    });
    let progress = crate::ui::kit::narrow_f32((now - start) / 0.18).clamp(0.0, 1.0);
    if progress < 1.0 {
        ui.ctx().request_repaint();
    }
    ease_out_quart(progress)
}

/// Paints only the visible floating HUD components near the bottom center of `model.anchor`,
/// with no outer background fill or bounding box around them.
pub(in crate::ui) fn show(ui: &mut egui::Ui, model: &NavMapModel<'_>) -> NavMapReport {
    let mut report = NavMapReport::default();
    if model.opacity <= 0.001 {
        return report;
    }
    let area_id = ui.make_persistent_id("floating-nav-map");
    let reveal = entrance(ui, area_id.with("entrance"));
    let palette = Palette::new(ui, model.opacity.min(reveal));
    let hud_width = (model.anchor.width() - 24.0).clamp(MIN_HUD_WIDTH, MAX_HUD_WIDTH);
    let origin = egui::pos2(
        model.anchor.center().x,
        model.anchor.bottom() - BOTTOM_MARGIN + 12.0 * (1.0 - reveal),
    );
    let shown = egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .pivot(egui::Align2::CENTER_BOTTOM)
        .movable(false)
        .interactable(true)
        .constrain_to(model.anchor)
        .show(ui.ctx(), |ui| {
            // Pure transparent container: no outer background, no border, only visible cards.
            egui::Frame::NONE.show(ui, |ui| {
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
    let stack_extra = stack_height(stack_depth);
    let has_banner = model.visual_banner.is_some() || model.notice.is_some();
    let k_clearance = 34.0;
    let j_clearance = 34.0;
    let banner_h = 30.0
        * ease_out_quart(ui.ctx().animate_bool_with_time(
            ui.make_persistent_id("nav-banner-space"),
            has_banner,
            0.18,
        ));
    let total_height = k_clearance + stack_extra + CENTER_CARD_HEIGHT + j_clearance + banner_h;

    let (hud_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), total_height),
        egui::Sense::hover(),
    );

    let center_w = (hud_rect.width() * 0.40).clamp(290.0, 390.0);
    let center_top = hud_rect.top() + k_clearance + stack_extra;
    let center_rect = egui::Rect::from_min_size(
        egui::pos2(hud_rect.center().x - center_w * 0.5, center_top),
        egui::vec2(center_w, CENTER_CARD_HEIGHT),
    );
    let level_anim = level_motion(model.transition);
    let animated_center = animated_center_rect(hud_rect, center_rect, level_anim);
    let layout = SpatialLayout {
        hud_rect,
        center_rect,
        animated_center,
        stack_extra,
        level_anim,
    };

    paint_left_ancestors(ui, model, palette, &layout, events);
    paint_right_child(ui, model, palette, &layout, events);
    paint_center_wheel_card(ui, model, palette, &layout, events);
    paint_outside_k_j_keys(ui, model, palette, &layout, events);

    if has_banner {
        let id = ui.make_persistent_id(("nav-banner", model.notice.is_some()));
        let reveal = entrance(ui, id);
        let banner = hud_rect.translate(egui::vec2(0.0, 30.0 - banner_h + 4.0 * (1.0 - reveal)));
        paint_bottom_banner(
            ui.painter(),
            banner,
            model,
            &Palette::new(ui, palette.opacity * reveal),
        );
    }
}

struct SpatialLayout {
    hud_rect: egui::Rect,
    center_rect: egui::Rect,
    animated_center: egui::Rect,
    stack_extra: f32,
    level_anim: Option<LevelMotion>,
}

const SIDE_GAP: f32 = 18.0;
const IMMEDIATE_PILL_HEIGHT: f32 = 58.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelDir {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LevelMotion {
    dir: LevelDir,
    progress: f32,
}

fn level_motion(transition: Option<TransitionView>) -> Option<LevelMotion> {
    let tr = transition?;
    let dir = match tr.kind {
        TransitionKind::LevelIn => LevelDir::In,
        TransitionKind::LevelOut => LevelDir::Out,
        _ => return None,
    };
    Some(LevelMotion {
        dir,
        progress: tr.progress.clamp(0.0, 1.0),
    })
}

fn lerp_rect(a: egui::Rect, b: egui::Rect, t: f32) -> egui::Rect {
    let lerp = |u: f32, v: f32| u + (v - u) * t;
    egui::Rect::from_min_max(
        egui::pos2(lerp(a.left(), b.left()), lerp(a.top(), b.top())),
        egui::pos2(lerp(a.right(), b.right()), lerp(a.bottom(), b.bottom())),
    )
}

fn immediate_left_rect(hud_rect: egui::Rect, center_rect: egui::Rect) -> egui::Rect {
    let available_left = (center_rect.left() - hud_rect.left() - SIDE_GAP).max(0.0);
    let width = (available_left * 0.60).clamp(124.0, 206.0);
    let y_center = center_rect.center().y;
    let right = center_rect.left() - SIDE_GAP;
    egui::Rect::from_min_max(
        egui::pos2(right - width, y_center - IMMEDIATE_PILL_HEIGHT * 0.5),
        egui::pos2(right, y_center + IMMEDIATE_PILL_HEIGHT * 0.5),
    )
}

fn immediate_right_rect(hud_rect: egui::Rect, center_rect: egui::Rect) -> egui::Rect {
    let available_right = (hud_rect.right() - center_rect.right() - SIDE_GAP).max(0.0);
    let width = (available_right * 0.84).clamp(124.0, 214.0);
    let y_center = center_rect.center().y;
    let left = center_rect.right() + SIDE_GAP;
    egui::Rect::from_min_max(
        egui::pos2(left, y_center - IMMEDIATE_PILL_HEIGHT * 0.5),
        egui::pos2(left + width, y_center + IMMEDIATE_PILL_HEIGHT * 0.5),
    )
}

/// Morphs the incoming center wheel card smoothly from the right child slot (`L` / `LevelIn`)
/// or from the left parent slot (`H` / `LevelOut`) into the resting center card rect.
fn animated_center_rect(
    hud_rect: egui::Rect,
    center_rect: egui::Rect,
    motion: Option<LevelMotion>,
) -> egui::Rect {
    let Some(m) = motion else {
        return center_rect;
    };
    let k = ease_out_back(m.progress, 0.55);
    let from = match m.dir {
        LevelDir::In => immediate_right_rect(hud_rect, center_rect),
        LevelDir::Out => immediate_left_rect(hud_rect, center_rect),
    };
    lerp_rect(from, center_rect, k)
}

fn stack_height(behind_count: usize) -> f32 {
    match behind_count {
        0 => 0.0,
        1 => STACK_PEEK_STEP_Y + 4.0,
        _ => STACK_PEEK_STEP_Y * 2.0 + 4.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisAvailability {
    Available,
    Disabled,
}

/// Paints `K` (above the center stack) and `J` (below the center card) floating cleanly outside
/// the center frame so the rolling wheel inside stays uncluttered.
fn paint_outside_k_j_keys(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let key_palette = Palette::new(ui, palette.opacity * level_crossfade(model.transition));
    let cx = layout.animated_center.center().x;
    let stack_top_y = layout.animated_center.top() - layout.stack_extra;

    let k_state = if model.siblings_above.is_empty() {
        AxisAvailability::Disabled
    } else {
        AxisAvailability::Available
    };
    let k_center = egui::pos2(cx, stack_top_y - 16.0);
    if paint_floating_axis_key(
        ui,
        k_center,
        NavKey::K,
        "▲",
        k_state,
        flash_strength(model.key_flash, NavKey::K),
        &key_palette,
        "nav-outside-k",
    ) && k_state == AxisAvailability::Available
    {
        events.push(NavMapEvent::Key(NavKey::K));
    }

    let j_state = if model.siblings_below.is_empty() {
        AxisAvailability::Disabled
    } else {
        AxisAvailability::Available
    };
    let j_center = egui::pos2(cx, layout.animated_center.bottom() + 18.0);
    if model.show_composer_hints && !ui.ctx().egui_wants_keyboard_input() {
        // Share the existing J row so selection banners never move the wheel.
        for (offset, key, label) in [
            (-88., NavKey::Comment, "Comment"),
            (88., NavKey::Ask, "Ask AI"),
        ] {
            let rect = egui::Rect::from_center_size(
                j_center + egui::vec2(offset, 0.),
                egui::vec2(102., 24.),
            );
            paint_extra_hint_chip(ui, rect, key, label, model.key_flash, &key_palette, events);
        }
    }
    if paint_floating_axis_key(
        ui,
        j_center,
        NavKey::J,
        "▼",
        j_state,
        flash_strength(model.key_flash, NavKey::J),
        &key_palette,
        "nav-outside-j",
    ) && j_state == AxisAvailability::Available
    {
        events.push(NavMapEvent::Key(NavKey::J));
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "renders one floating K/J directional pill outside the rolling wheel"
)]
fn paint_floating_axis_key(
    ui: &mut egui::Ui,
    center: egui::Pos2,
    key: NavKey,
    chevron: &str,
    state: AxisAvailability,
    flash: f32,
    palette: &Palette,
    id_salt: &'static str,
) -> bool {
    let enabled = state == AxisAvailability::Available;
    let fade = if enabled { 0.96 } else { 0.34 };
    let rect = egui::Rect::from_center_size(center, egui::vec2(54.0, 24.0));
    let painter = ui.painter();

    // Soft floating drop shadow directly under the pill.
    painter.rect_filled(
        rect.translate(egui::vec2(0.0, 2.0)),
        12.0,
        Palette::faded(palette.shadow, fade * 0.7),
    );
    let fill = lerp_color(
        Palette::backing(ui, palette.node_bg, fade),
        palette.accent,
        flash * 0.75,
    );
    let border = lerp_color(
        Palette::faded(palette.node_border, fade),
        palette.accent,
        flash * 0.9,
    );
    painter.rect_filled(rect, 12.0, fill);
    painter.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0 + flash * 0.6, border),
        egui::StrokeKind::Inside,
    );

    let text_color = lerp_color(
        Palette::faded(palette.text_strong, fade),
        palette.wheel_bg,
        flash,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{} {chevron}", key.badge()),
        egui::FontId::monospace(11.0),
        text_color,
    );

    let response = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::click());
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        painter.rect_stroke(
            rect,
            12.0,
            egui::Stroke::new(1.3, Palette::faded(palette.accent, 0.85)),
            egui::StrokeKind::Inside,
        );
    }
    response.clicked()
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
    let available_left = (layout.center_rect.left() - layout.hud_rect.left() - SIDE_GAP).max(0.0);
    if available_left < 88.0 {
        return;
    }

    let mut cursor_right = layout.center_rect.left() - SIDE_GAP;
    let y_center = layout.center_rect.center().y;
    let count = model.ancestors.len();
    let mut prev_drawn_left = layout.animated_center.left();

    for (rev_idx, node) in model.ancestors.iter().rev().enumerate() {
        let is_immediate = rev_idx == 0;
        let width = if is_immediate {
            (available_left * 0.60).clamp(124.0, 206.0)
        } else {
            (available_left * 0.40).clamp(96.0, 152.0)
        };
        let height = if is_immediate {
            IMMEDIATE_PILL_HEIGHT
        } else {
            46.0
        };
        let rest_rect = egui::Rect::from_min_max(
            egui::pos2(cursor_right - width, y_center - height * 0.5),
            egui::pos2(cursor_right, y_center + height * 0.5),
        );
        let (rect, motion_alpha) =
            animated_ancestor_rect(rest_rect, layout.center_rect, rev_idx, layout.level_anim);
        if rect.right() <= layout.hud_rect.left() + 6.0 {
            break;
        }
        let clipped_extra = if !is_immediate && model.overflow.left == EdgeOverflow::Clipped {
            0.72
        } else {
            1.0
        };
        let fade = (if is_immediate {
            0.96
        } else {
            0.56 * clipped_extra
        }) * motion_alpha;

        if rect.right() + 2.0 < prev_drawn_left {
            ui.painter().line_segment(
                [
                    egui::pos2(rect.right(), y_center),
                    egui::pos2(prev_drawn_left, y_center),
                ],
                egui::Stroke::new(1.2, Palette::faded(palette.connector, fade)),
            );
        }

        let flash = node
            .key_hint
            .map_or(0.0, |key| flash_strength(model.key_flash, key));
        let clipped_rect = rect.intersect(layout.hud_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped_rect,
            &NodePillProps {
                node,
                palette,
                fade,
                flash,
                id_salt: ("nav-ancestor", count.saturating_sub(rev_idx)),
            },
        );
        if clicked && is_immediate {
            events.push(NavMapEvent::Key(NavKey::H));
        }

        prev_drawn_left = rect.left();
        cursor_right = rest_rect.left() - SIDE_GAP;
        if cursor_right <= layout.hud_rect.left() + 10.0 {
            break;
        }
    }
}

/// Morphs the immediate parent pill out of the center card on `L` (`LevelIn`), and slides the
/// ancestor chain cleanly left or right along the horizontal depth axis on `L` / `H`.
fn animated_ancestor_rect(
    rest_rect: egui::Rect,
    center_rect: egui::Rect,
    rev_idx: usize,
    motion: Option<LevelMotion>,
) -> (egui::Rect, f32) {
    let Some(m) = motion else {
        return (rest_rect, 1.0);
    };
    let k = ease_out_quart(m.progress);
    match m.dir {
        LevelDir::In => {
            if rev_idx == 0 {
                // Outgoing center card shrinks and glides left into the immediate parent pill.
                (lerp_rect(center_rect, rest_rect, k), 1.0)
            } else {
                let shift = (rest_rect.width() + SIDE_GAP) * (1.0 - k);
                (rest_rect.translate(egui::vec2(shift, 0.0)), 1.0)
            }
        }
        LevelDir::Out => {
            let shift = (rest_rect.width() + SIDE_GAP) * (1.0 - k);
            let alpha = if rev_idx == 0 { 1.0 } else { 0.35 + 0.65 * k };
            (rest_rect.translate(egui::vec2(-shift, 0.0)), alpha)
        }
    }
}

/// Paints the big center card with Z-space view tabs peeking behind its top edge
/// and a smooth 3D-perspective rolling wheel inside the frame.
///
/// On `Tab` / `Shift+Tab`, the Z-stack animates smoothly in depth:
/// - `Tab` (`Next`): the outgoing front card recedes deeper into Z-space and fades away while the
///   next card glides forward into focus.
/// - `Shift+Tab` (`Prev`): the existing deck shifts one layer deeper while the incoming card drops
///   onto the front of the stack and clears from translucent to opaque.
fn paint_center_wheel_card(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let z_motion = view_stack_motion(model.transition);
    let base_rect = layout.animated_center;
    let level_fade = level_crossfade(model.transition);
    let z_palette = Palette::new(ui, palette.opacity * level_fade);
    if let Some(stack) = &model.view_stack {
        paint_recessed_z_tabs(
            ui,
            base_rect,
            stack,
            model.key_flash,
            z_motion,
            &z_palette,
            events,
        );
    }

    let (rect, front_alpha) = animated_front_card_frame(base_rect, z_motion);
    let card_palette = Palette::new(ui, palette.opacity * front_alpha);

    let tab_flash = flash_strength(model.key_flash, NavKey::Tab)
        .max(flash_strength(model.key_flash, NavKey::ShiftTab));
    let level_flash =
        flash_strength(model.key_flash, NavKey::H).max(flash_strength(model.key_flash, NavKey::L));
    // Keep the incoming mode legible through the middle of the switch.
    let pulse = z_motion.map_or(0.0, |m| (PI * m.progress).sin());
    let border_boost = tab_flash.max(level_flash * 0.65).max(pulse);

    let painter = ui.painter();
    // Soft elevated drop shadow so the center card floats crisply over code without any outer box.
    painter.rect_filled(
        rect.expand(3.0).translate(egui::vec2(0.0, 6.0)),
        15.0,
        card_palette.shadow,
    );
    if border_boost > 0.01 {
        painter.rect_filled(
            rect.expand(3.0),
            14.0,
            Palette::faded(card_palette.accent, border_boost * 0.20),
        );
    }
    let border = lerp_color(
        card_palette.wheel_border,
        card_palette.accent,
        border_boost * 0.8,
    );
    painter.rect_filled(rect, 12.0, card_palette.wheel_bg);
    painter.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.5 + border_boost * 0.5 + pulse, border),
        egui::StrokeKind::Inside,
    );

    // Optional active view header strip inside the top of the card.
    let wheel_top = if let Some(stack) = &model.view_stack {
        let header_rect = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.right(), rect.top() + CENTER_HEADER_HEIGHT),
        );
        paint_center_view_header(ui, header_rect, stack, tab_flash, &card_palette);
        header_rect.bottom() + 2.0
    } else {
        rect.top() + 8.0
    };

    // Use the existing bottom inset so the wheel and its click targets never move.
    if let Some(progress) = animated_list_progress(ui, model) {
        let track = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.bottom() - 5.0),
            egui::vec2(rect.width() - 28.0, 3.0),
        );
        painter.rect_filled(track, 1.5, card_palette.node_border);
        let mut fill = track;
        fill.set_width((track.width() * progress).max(track.height()));
        painter.rect_filled(fill, 1.5, card_palette.accent);
    }

    let wheel_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, wheel_top),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 8.0),
    );
    paint_rolling_wheel(ui, wheel_rect, model, &card_palette, events);
}

/// Interpolate only within a visible list. A new card starts at its own position.
fn animated_list_progress(ui: &egui::Ui, model: &NavMapModel<'_>) -> Option<f32> {
    let target = model.list_progress?;
    let id = ui.make_persistent_id("zen-list-progress");
    let frame = ui.ctx().cumulative_frame_nr();
    let continuous = ui.data_mut(|data| {
        let last = data.get_temp_mut_or_default::<Option<u64>>(id);
        last.replace(frame)
            .is_some_and(|previous| frame.saturating_sub(previous) <= 1)
    });
    let new_card = matches!(
        model.transition.map(|tr| tr.kind),
        Some(TransitionKind::LevelIn | TransitionKind::LevelOut | TransitionKind::ViewSwitch(_))
    );
    // Retarget from the painted width on rapid keys, without queueing old steps.
    let duration = if continuous && !new_card { 0.14 } else { 0.0 };
    Some(ui.ctx().animate_value_with_time(id, target, duration))
}

fn paint_annotation_icon(
    ui: &egui::Ui,
    kind: AnnotationKind,
    center: egui::Pos2,
    color: egui::Color32,
) {
    if let Some((glyph, mut font)) = kit::phosphor_icon(kind.icon()) {
        font.size = 14.;
        ui.painter()
            .text(center, egui::Align2::CENTER_CENTER, glyph, font, color);
    }
}

fn paint_center_view_header(
    ui: &egui::Ui,
    header_rect: egui::Rect,
    stack: &ViewStack,
    tab_flash: f32,
    palette: &Palette,
) {
    let painter = ui.painter();
    let dot_center = egui::pos2(header_rect.left() + 16.0, header_rect.center().y);
    let accent = if let Some(kind) = stack.annotation {
        let ink = Palette::faded(kind.color(ui), palette.opacity);
        paint_annotation_icon(ui, kind, dot_center, ink);
        ink
    } else {
        painter.circle_filled(dot_center, 3.5 + tab_flash, palette.accent);
        palette.accent
    };
    let label_color = lerp_color(accent, palette.text_strong, tab_flash * 0.5);
    let title_left = header_rect.left() + 26.0;
    // The view name can include Original or Review plus a short commit id. Give it the header
    // width first. The file and branch context uses whatever space is left.
    let max_title_w = (header_rect.right() - 12.0 - title_left).max(40.0);
    let galley = layout_single_line(
        painter,
        &stack.current,
        egui::FontId::proportional(12.0),
        label_color,
        max_title_w,
    );
    let title_right = title_left + galley.size().x;
    painter.galley(
        egui::pos2(title_left, header_rect.center().y - galley.size().y * 0.5),
        galley,
        label_color,
    );
    if let Some(context) = stack.context.as_deref() {
        let context_right = header_rect.right() - 12.0;
        let available = context_right - (title_right + 12.0);
        if available >= 32.0 {
            let ctx_color = Palette::faded(palette.text_muted, 0.95);
            let ctx_galley = layout_single_line(
                painter,
                context,
                egui::FontId::proportional(11.0),
                ctx_color,
                available,
            );
            painter.galley(
                egui::pos2(
                    context_right - ctx_galley.size().x,
                    header_rect.center().y - ctx_galley.size().y * 0.5,
                ),
                ctx_galley,
                ctx_color,
            );
        }
    }
    painter.line_segment(
        [
            egui::pos2(header_rect.left() + 10.0, header_rect.bottom()),
            egui::pos2(header_rect.right() - 10.0, header_rect.bottom()),
        ],
        egui::Stroke::new(1.0, Palette::faded(palette.node_border, 0.55)),
    );
}

/// Paints the iOS-style 3D cylindrical rolling wheel inside `wheel_rect`.
///
/// Items at offset `0` sit on the frosted center reticle; offsets `±1` are clear prev/next items;
/// offsets `±2` sit along the curved top/bottom edge fading smoothly away in alpha and scale.
fn paint_rolling_wheel(
    ui: &mut egui::Ui,
    wheel_rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let wheel_phase = rolling_wheel_phase(model.transition);
    let level_fade = level_crossfade(model.transition);
    let clipped = ui.painter().with_clip_rect(wheel_rect);

    // Stationary center selection reticle (like iOS picker highlight bar).
    let reticle_h = 46.0;
    let reticle = egui::Rect::from_center_size(
        wheel_rect.center(),
        egui::vec2(wheel_rect.width() - 4.0, reticle_h),
    );
    let step_flash = flash_strength(model.key_flash, NavKey::J)
        .max(flash_strength(model.key_flash, NavKey::K))
        .max(flash_strength(model.key_flash, NavKey::Top))
        .max(flash_strength(model.key_flash, NavKey::Bottom))
        .max(flash_strength(model.key_flash, NavKey::HalfPageUp))
        .max(flash_strength(model.key_flash, NavKey::HalfPageDown))
        .max(flash_strength(model.key_flash, NavKey::PageUp))
        .max(flash_strength(model.key_flash, NavKey::PageDown));
    let reticle_fill = lerp_color(
        palette.reticle_bg,
        Palette::faded(palette.accent, 0.36),
        step_flash * 0.45,
    );
    clipped.rect_filled(reticle, 8.0, reticle_fill);
    clipped.line_segment(
        [
            egui::pos2(reticle.left() + 6.0, reticle.top()),
            egui::pos2(reticle.right() - 6.0, reticle.top()),
        ],
        egui::Stroke::new(1.0, Palette::faded(palette.reticle_line, 0.75)),
    );
    clipped.line_segment(
        [
            egui::pos2(reticle.left() + 6.0, reticle.bottom()),
            egui::pos2(reticle.right() - 6.0, reticle.bottom()),
        ],
        egui::Stroke::new(1.0, Palette::faded(palette.reticle_line, 0.75)),
    );

    // Collect logical slots: negative offsets above, 0 = current, positive offsets below.
    let mut slots: Vec<(i32, &NavNodeLabel)> = Vec::with_capacity(7);
    let above_len = model.siblings_above.len();
    for (idx, node) in model.siblings_above.iter().enumerate() {
        let dist = i32::try_from(above_len.saturating_sub(idx)).unwrap_or(3);
        slots.push((-dist, node));
    }
    slots.push((0, &model.current));
    for (idx, node) in model.siblings_below.iter().enumerate() {
        let dist = i32::try_from(idx + 1).unwrap_or(3);
        slots.push((dist, node));
    }

    let radius = wheel_rect.height() * 0.54;
    let center = wheel_rect.center();

    for (offset, node) in slots {
        paint_wheel_slot(
            ui,
            &clipped,
            wheel_rect,
            center,
            radius,
            offset,
            node,
            wheel_phase,
            level_fade,
            palette,
            events,
        );
    }

    for boundary in &model.wheel_boundaries {
        paint_wheel_boundary(
            &clipped,
            wheel_rect,
            center,
            radius,
            boundary,
            wheel_phase,
            level_fade,
            palette,
        );
    }

    // Subtle curved glass fade ONLY inside the top/bottom lip of wheel_rect so edge items dissolve
    // smoothly around the back of the cylinder without painting anything outside the card.
    paint_wheel_lip_fade(&clipped, wheel_rect, model.overflow, palette);
}

#[expect(
    clippy::too_many_arguments,
    reason = "projects one cross-file boundary line and left-aligned path label onto the 3D drum"
)]
fn paint_wheel_boundary(
    clipped: &egui::Painter,
    wheel_rect: egui::Rect,
    center: egui::Pos2,
    radius: f32,
    boundary: &WheelBoundary,
    wheel_phase: f32,
    level_fade: f32,
    palette: &Palette,
) {
    let continuous_slot = boundary.slot + wheel_phase;
    let angle = continuous_slot * WHEEL_STEP_RAD;
    if angle.abs() >= FRAC_PI_2 {
        return;
    }
    let depth = angle.cos().clamp(0.0, 1.0);
    let alpha = (depth * depth * level_fade).clamp(0.0, 1.0);
    if alpha <= 0.03 {
        return;
    }

    let y = center.y + radius * angle.sin();
    let width_scale = 0.78 + 0.22 * depth;
    let row_w = (wheel_rect.width() - 16.0) * width_scale;
    let left_x = center.x - row_w * 0.5;
    let right_x = center.x + row_w * 0.5;

    let font_size = 9.0 + 1.5 * depth;
    let label_color = Palette::faded(palette.accent, alpha * 0.88);
    let max_label_w = (row_w * 0.58).max(48.0);
    let galley = layout_single_line(
        clipped,
        &boundary.path_label,
        egui::FontId::monospace(font_size),
        label_color,
        max_label_w,
    );
    let label_w = galley.size().x;
    let label_h = galley.size().y;
    let label_pos = egui::pos2(left_x, y - label_h * 0.5);
    let label_bg = egui::Rect::from_min_size(label_pos, egui::vec2(label_w, label_h))
        .expand2(egui::vec2(3.0, 1.0));
    clipped.rect_filled(
        label_bg,
        3.0,
        Palette::faded(palette.wheel_bg, alpha * 0.92),
    );
    clipped.galley(label_pos, galley, label_color);

    let rule_start = label_bg.right() + 5.0;
    if rule_start + 8.0 < right_x {
        let rule_color = Palette::faded(palette.accent, alpha * 0.46);
        clipped.line_segment(
            [egui::pos2(rule_start, y), egui::pos2(right_x, y)],
            egui::Stroke::new(1.0, rule_color),
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints a single 3D-projected slot on the rolling wheel drum"
)]
fn paint_wheel_slot(
    ui: &mut egui::Ui,
    clipped: &egui::Painter,
    wheel_rect: egui::Rect,
    center: egui::Pos2,
    radius: f32,
    offset: i32,
    node: &NavNodeLabel,
    wheel_phase: f32,
    level_fade: f32,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let continuous_slot = narrow_i32_f32(offset) + wheel_phase;
    let angle = continuous_slot * WHEEL_STEP_RAD;
    if angle.abs() >= FRAC_PI_2 {
        return;
    }
    let depth = angle.cos().clamp(0.0, 1.0);
    // Smooth cylindrical alpha falloff: full at 0, clear at ±1, fading away at ±2.
    let alpha = (depth * depth * level_fade).clamp(0.0, 1.0);
    if alpha <= 0.02 {
        return;
    }

    let y = center.y + radius * angle.sin();
    let width_scale = 0.76 + 0.24 * depth;
    let row_w = (wheel_rect.width() - 24.0) * width_scale;
    let font_size = 10.5 + 5.0 * depth;
    let is_centered = offset == 0 && wheel_phase.abs() < 0.45;
    let title_color = if is_centered {
        Palette::faded(palette.text_strong, alpha)
    } else {
        Palette::faded(palette.text_strong, alpha * 0.88)
    };
    paint_wheel_slot_text(
        ui,
        clipped,
        egui::pos2(center.x, y),
        row_w,
        font_size,
        depth,
        alpha,
        title_color,
        node,
        palette,
    );

    // Allow clicking the immediate prev (-1) or next (+1) row right inside the wheel.
    if offset == -1 || offset == 1 {
        let hit = egui::Rect::from_center_size(egui::pos2(center.x, y), egui::vec2(row_w, 28.0))
            .intersect(wheel_rect);
        if hit.height() > 4.0 {
            let response = ui.interact(
                hit,
                ui.make_persistent_id(("nav-wheel-slot", offset)),
                egui::Sense::click(),
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                events.push(NavMapEvent::Key(if offset < 0 {
                    NavKey::K
                } else {
                    NavKey::J
                }));
            }
        }
    }
}

fn paint_wheel_lip_fade(
    painter: &egui::Painter,
    wheel_rect: egui::Rect,
    overflow: super::state::MapOverflow,
    palette: &Palette,
) {
    const STEPS: usize = 6;
    let band_h = 26.0;
    let step_h = band_h / narrow_f32(STEPS);
    let top_peak = if overflow.top == EdgeOverflow::Clipped {
        215.0
    } else {
        130.0
    };
    let bottom_peak = if overflow.bottom == EdgeOverflow::Clipped {
        215.0
    } else {
        130.0
    };
    let bg = palette.wheel_bg;
    for idx in 0..STEPS {
        let ratio = 1.0 - narrow_f32(idx) / narrow_f32(STEPS);
        let offset = narrow_f32(idx) * step_h;

        let top_strip = egui::Rect::from_min_max(
            egui::pos2(wheel_rect.left(), wheel_rect.top() + offset),
            egui::pos2(wheel_rect.right(), wheel_rect.top() + offset + step_h + 0.5),
        );
        painter.rect_filled(
            top_strip,
            0.0,
            Palette::faded(bg, top_peak * ratio * ratio / 255.),
        );

        let bottom_strip = egui::Rect::from_min_max(
            egui::pos2(
                wheel_rect.left(),
                wheel_rect.bottom() - offset - step_h - 0.5,
            ),
            egui::pos2(wheel_rect.right(), wheel_rect.bottom() - offset),
        );
        painter.rect_filled(
            bottom_strip,
            0.0,
            Palette::faded(bg, bottom_peak * ratio * ratio / 255.),
        );
    }
}

fn rolling_wheel_phase(transition: Option<TransitionView>) -> f32 {
    let Some(tr) = transition else {
        return 0.0;
    };
    let rem = 1.0 - spring_out(tr.progress);
    match tr.kind {
        // J (next): incoming current item starts below (+1) and springs briskly up to 0.
        TransitionKind::SiblingNext => rem,
        // K (prev): incoming current item starts above (-1) and springs briskly down to 0.
        TransitionKind::SiblingPrev => -rem,
        _ => 0.0,
    }
}

fn level_crossfade(transition: Option<TransitionView>) -> f32 {
    let Some(tr) = transition else {
        return 1.0;
    };
    match tr.kind {
        TransitionKind::LevelIn | TransitionKind::LevelOut => {
            0.25 + 0.75 * ease_out_quart(tr.progress)
        }
        _ => 1.0,
    }
}

#[derive(Clone, Copy)]
struct ZStackMotion {
    step: ViewStep,
    progress: f32,
}

fn view_stack_motion(transition: Option<TransitionView>) -> Option<ZStackMotion> {
    let tr = transition?;
    let TransitionKind::ViewSwitch(step) = tr.kind else {
        return None;
    };
    Some(ZStackMotion {
        step,
        progress: tr.progress.clamp(0.0, 1.0),
    })
}

impl ZStackMotion {
    // Let the eye follow the cards before the spring settles them into place.
    fn travel(self) -> f32 {
        let t = self.progress;
        t * t * (2.0 - t)
    }
}

/// Projects a continuous Z-depth (`0.0` = front active card, `1.0+` = deeper behind,
/// negative = elevated slightly closer in front) into a perspective-shifted card rect.
fn z_card_rect(front: egui::Rect, depth: f32) -> egui::Rect {
    let inset_x = STACK_INSET_STEP_X * depth;
    let shift_y = -STACK_PEEK_STEP_Y * depth;
    let shrink_h = (front.height() * 0.045 * depth).clamp(-14.0, 26.0);
    egui::Rect::from_min_max(
        egui::pos2(front.left() + inset_x, front.top() + shift_y),
        egui::pos2(front.right() - inset_x, front.bottom() + shift_y - shrink_h),
    )
}

/// Computes the animated front card frame and clarity alpha during a `Tab` / `Shift+Tab` switch.
fn animated_front_card_frame(base: egui::Rect, motion: Option<ZStackMotion>) -> (egui::Rect, f32) {
    let Some(m) = motion else {
        return (base, 1.0);
    };
    let clarity = ease_out_quart(m.progress);
    match m.step {
        // Tab: incoming card steps forward from depth 1 -> 0 with a lively spring settle.
        ViewStep::Next => {
            let k = ease_out_back(m.travel(), 1.45);
            let depth = 1.0 - k;
            let alpha = (0.68 + 0.32 * clarity).clamp(0.0, 1.0);
            (z_card_rect(base, depth), alpha)
        }
        // Shift+Tab: new card drops down onto the front of the stack from translucent to crystal clear.
        ViewStep::Prev => {
            let k = ease_out_back(m.travel(), 1.65);
            let rem = 1.0 - k;
            let drop_rect = z_card_rect(base, -0.55 * rem).translate(egui::vec2(0.0, -42.0 * rem));
            let alpha = (0.08 + 0.92 * clarity).clamp(0.0, 1.0);
            (drop_rect, alpha)
        }
    }
}

fn paint_recessed_z_tabs(
    ui: &mut egui::Ui,
    front_rect: egui::Rect,
    stack: &ViewStack,
    key_flash: Option<KeyFlashView>,
    motion: Option<ZStackMotion>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let count = stack.behind.len();
    if count == 0 {
        return;
    }

    // On `Tab` (Next), the previous front card cycled to the back (`stack.behind.last()`).
    // Paint it receding deeper behind the stack while smoothly fading out to zero alpha.
    if let Some(m) = motion
        && m.step == ViewStep::Next
        && let Some(departing) = stack.behind.last()
    {
        let k = ease_out_back(m.travel(), 1.15);
        let clarity = ease_out_quart(m.progress);
        let target_depth = narrow_f32(count) + 0.95;
        let depth = target_depth * k;
        let ghost_alpha = ((1.0 - clarity) * 0.85).clamp(0.0, 1.0);
        if ghost_alpha > 0.02 {
            let ghost_rect = z_card_rect(front_rect, depth);
            paint_z_tab_card(
                ui,
                ghost_rect,
                departing,
                ghost_alpha,
                0.0,
                palette,
                None,
                events,
            );
        }
    }

    // Draw furthest Z-card first so closer tabs layer naturally in front of deeper ones.
    for (idx, tab) in stack.behind.iter().enumerate().rev() {
        let rest_depth = narrow_f32(idx + 1);
        let rest_fade = if idx == 0 { 0.90 } else { 0.68 };
        let (depth, depth_fade) = match motion {
            Some(m) if m.step == ViewStep::Next => {
                let k = ease_out_back(m.travel(), 1.35);
                let clarity = ease_out_quart(m.progress);
                if idx + 1 == count {
                    // Newly deepest tab fades cleanly in at its resting back lip.
                    (rest_depth + 0.35 * (1.0 - k), rest_fade * clarity)
                } else {
                    // Remaining behind cards step smoothly forward one depth layer.
                    let from_depth = rest_depth + 1.0;
                    let d = from_depth + (rest_depth - from_depth) * k;
                    let f = 0.64 + (rest_fade - 0.64) * clarity;
                    (d, f)
                }
            }
            Some(m) if m.step == ViewStep::Prev => {
                let k = ease_out_back(m.travel(), 1.45);
                let clarity = ease_out_quart(m.progress);
                // Every existing card pushes one layer deeper (0 -> 1, 1 -> 2, ...).
                let from_depth = rest_depth - 1.0;
                let d = from_depth + (rest_depth - from_depth) * k;
                let from_fade = if idx == 0 { 1.0 } else { 0.90 };
                let f = from_fade + (rest_fade - from_fade) * clarity;
                (d, f)
            }
            _ => (rest_depth, rest_fade),
        };
        if depth_fade <= 0.02 {
            continue;
        }
        let card_rect = z_card_rect(front_rect, depth);
        let flash = flash_strength(key_flash, tab.key);
        paint_z_tab_card(
            ui,
            card_rect,
            tab,
            depth_fade,
            flash,
            palette,
            Some(idx),
            events,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints one recessed Z-stack view card and handles clicks on its exposed top lip"
)]
fn paint_z_tab_card(
    ui: &mut egui::Ui,
    card_rect: egui::Rect,
    tab: &StackedViewTab,
    depth_fade: f32,
    flash: f32,
    palette: &Palette,
    interactive_idx: Option<usize>,
    events: &mut Vec<NavMapEvent>,
) {
    let fill = lerp_color(
        Palette::backing(ui, palette.stack_bg, depth_fade),
        palette.wheel_bg,
        flash * 0.65,
    );
    let border = lerp_color(
        Palette::faded(palette.stack_border, depth_fade),
        palette.accent,
        flash * 0.85,
    );

    let painter = ui.painter();
    painter.rect_filled(
        card_rect.translate(egui::vec2(0.0, 3.0)),
        10.0,
        Palette::faded(palette.shadow, depth_fade * 0.6),
    );
    painter.rect_filled(card_rect, 10.0, fill);
    painter.rect_stroke(
        card_rect,
        10.0,
        egui::Stroke::new(1.0 + flash * 0.5, border),
        egui::StrokeKind::Inside,
    );

    let lip_rect = egui::Rect::from_min_max(
        card_rect.min,
        egui::pos2(card_rect.right(), card_rect.top() + STACK_PEEK_STEP_Y),
    );
    paint_stacked_tab_lip(ui, lip_rect, tab, depth_fade, flash, palette);

    if let Some(idx) = interactive_idx {
        let response = ui.interact(
            lip_rect,
            ui.make_persistent_id(("nav-z-tab", idx, tab.label.as_str())),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.rect_stroke(
                card_rect,
                10.0,
                egui::Stroke::new(1.3, Palette::faded(palette.accent, 0.78)),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            events.push(NavMapEvent::Key(tab.key));
        }
    }
}

fn paint_stacked_tab_lip(
    ui: &egui::Ui,
    lip_rect: egui::Rect,
    tab: &StackedViewTab,
    depth_fade: f32,
    flash: f32,
    palette: &Palette,
) {
    let painter = ui.painter();
    let badge_w = paint_keycap(
        painter,
        egui::pos2(lip_rect.left() + 10.0, lip_rect.center().y),
        tab.key.badge(),
        palette,
        depth_fade,
        flash,
    );
    let mut left = lip_rect.left() + 18. + badge_w;
    if let Some(kind) = tab.annotation {
        let ink = Palette::faded(kind.color(ui), depth_fade * palette.opacity);
        paint_annotation_icon(ui, kind, egui::pos2(left + 7., lip_rect.center().y), ink);
        left += 18.;
    }
    let text_color = lerp_color(
        Palette::faded(palette.text_strong, depth_fade),
        palette.accent,
        flash * 0.5,
    );
    let max_label_w = (lip_rect.right() - left - 8.).max(48.);
    let galley = layout_single_line(
        painter,
        &tab.label,
        egui::FontId::proportional(11.5),
        text_color,
        max_label_w,
    );
    let text_pos = egui::pos2(left, lip_rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley, text_color);
}

fn paint_right_child(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    layout: &SpatialLayout,
    events: &mut Vec<NavMapEvent>,
) {
    let available_right =
        (layout.hud_rect.right() - layout.center_rect.right() - SIDE_GAP).max(0.0);
    if available_right < 96.0 {
        return;
    }

    let y_center = layout.center_rect.center().y;
    let rest_rect = immediate_right_rect(layout.hud_rect, layout.center_rect);
    let child_w = rest_rect.width();

    if let Some(child) = &model.child {
        let (rect, motion_alpha) =
            animated_right_child_rect(rest_rect, layout.center_rect, layout.level_anim);
        let fade = 0.96 * motion_alpha;
        if layout.animated_center.right() + 2.0 < rect.left() {
            ui.painter().line_segment(
                [
                    egui::pos2(layout.animated_center.right(), y_center),
                    egui::pos2(rect.left(), y_center),
                ],
                egui::Stroke::new(1.2, Palette::faded(palette.connector, fade)),
            );
        }
        let key = child.key_hint.unwrap_or(NavKey::L);
        let flash = flash_strength(model.key_flash, key);
        let clipped = rect.intersect(layout.hud_rect);
        let clicked = paint_node_pill(
            ui,
            rect,
            clipped,
            &NodePillProps {
                node: child,
                palette,
                fade,
                flash,
                id_salt: ("nav-child", 0_usize),
            },
        );
        if clicked {
            events.push(NavMapEvent::Key(key));
        }

        if let Some((hint_key, label)) = &model.extra_hint {
            let hint_rect = egui::Rect::from_min_size(
                egui::pos2(rect.left(), rect.bottom() + 10.0),
                egui::vec2(child_w, 30.0),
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
        let rest_hint = egui::Rect::from_min_max(
            egui::pos2(layout.center_rect.right() + SIDE_GAP, y_center - 16.0),
            egui::pos2(
                layout.center_rect.right() + SIDE_GAP + child_w,
                y_center + 16.0,
            ),
        );
        let (hint_rect, motion_alpha) =
            animated_right_child_rect(rest_hint, layout.center_rect, layout.level_anim);
        let hint_palette = Palette::new(ui, palette.opacity * motion_alpha);
        if layout.animated_center.right() + 2.0 < hint_rect.left() {
            ui.painter().line_segment(
                [
                    egui::pos2(layout.animated_center.right(), y_center),
                    egui::pos2(hint_rect.left(), y_center),
                ],
                egui::Stroke::new(1.1, Palette::faded(hint_palette.connector, 0.78)),
            );
        }
        paint_extra_hint_chip(
            ui,
            hint_rect,
            *hint_key,
            label,
            model.key_flash,
            &hint_palette,
            events,
        );
    }
}

/// Morphs the right child pill out of the center card on `H` (`LevelOut`), or slides a freshly
/// revealed child pill in from the right on `L` (`LevelIn`).
fn animated_right_child_rect(
    rest_rect: egui::Rect,
    center_rect: egui::Rect,
    motion: Option<LevelMotion>,
) -> (egui::Rect, f32) {
    let Some(m) = motion else {
        return (rest_rect, 1.0);
    };
    let k = ease_out_quart(m.progress);
    match m.dir {
        LevelDir::Out => {
            // Outgoing center card shrinks and glides right into the child pill slot.
            (lerp_rect(center_rect, rest_rect, k), 1.0)
        }
        LevelDir::In => {
            let slide = 76.0 * (1.0 - k);
            (rest_rect.translate(egui::vec2(slide, 0.0)), 0.15 + 0.85 * k)
        }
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
    let id = ui.make_persistent_id(("nav-extra-hint", label));
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = kit::interaction(ui, id, response.hovered().into());
    let reveal = entrance(ui, id.with("entrance"));
    let rect = rect.translate(egui::vec2(0.0, 5.0 * (1.0 - reveal)));
    let palette = &Palette::new(ui, palette.opacity * reveal);
    let flash = flash_strength(key_flash, key);
    let fill = lerp_color(palette.node_bg, palette.visual_bg, flash * 0.7);
    let annotation = match key {
        NavKey::Ask => Some(AnnotationKind::Ai),
        NavKey::Comment => Some(AnnotationKind::Review),
        _ => None,
    };
    let accent = annotation.map_or(palette.accent, |kind| {
        Palette::faded(kind.color(ui), palette.opacity)
    });
    let border = lerp_color(palette.node_border, accent, hover.max(flash));
    ui.painter().rect_filled(
        rect.translate(egui::vec2(0.0, 3.0)),
        8.0,
        Palette::faded(palette.shadow, 0.65),
    );
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(1.0 + flash * 0.4, border),
        egui::StrokeKind::Inside,
    );
    let badge_w = paint_keycap(
        ui.painter(),
        egui::pos2(rect.left() + 6., rect.center().y),
        key.badge(),
        palette,
        0.96,
        flash,
    );
    let mut left = rect.left() + 14. + badge_w;
    if let Some(kind) = annotation {
        paint_annotation_icon(ui, kind, egui::pos2(left + 3., rect.center().y), accent);
        left += 12.;
    }
    ui.painter().text(
        egui::pos2(left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.5),
        palette.text_strong,
    );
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
        egui::FontId::proportional(11.5),
        text_color,
    );
    let pill_w = (galley.size().x + 24.0).min(hud_rect.width() - 28.0);
    let pill_rect = egui::Rect::from_center_size(
        egui::pos2(hud_rect.center().x, hud_rect.bottom() - 14.0),
        egui::vec2(pill_w, 24.0),
    );
    painter.rect_filled(
        pill_rect.translate(egui::vec2(0.0, 2.0)),
        12.0,
        Palette::faded(palette.shadow, 0.7),
    );
    painter.rect_filled(pill_rect, 12.0, fill);
    painter.rect_stroke(
        pill_rect,
        12.0,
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

struct NodePillProps<'a, Id: std::hash::Hash + std::fmt::Debug> {
    node: &'a NavNodeLabel,
    palette: &'a Palette,
    fade: f32,
    flash: f32,
    id_salt: Id,
}

fn paint_node_pill<Id: std::hash::Hash + std::fmt::Debug>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    hit_rect: egui::Rect,
    props: &NodePillProps<'_, Id>,
) -> bool {
    let fill = lerp_color(
        Palette::backing(ui, props.palette.node_bg, props.fade),
        props.palette.wheel_bg,
        props.flash * 0.65,
    );
    let border = lerp_color(
        Palette::faded(props.palette.node_border, props.fade),
        props.palette.accent,
        props.flash * 0.85,
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect.translate(egui::vec2(0.0, 4.0)),
        10.0,
        Palette::faded(props.palette.shadow, props.fade * 0.7),
    );
    painter.rect_filled(rect, 10.0, fill);
    painter.rect_stroke(
        rect,
        10.0,
        egui::Stroke::new(1.0 + props.flash * 0.6, border),
        egui::StrokeKind::Inside,
    );

    let mut content_left = rect.left() + 10.0;
    if let Some(key) = props.node.key_hint {
        let badge_w = paint_keycap(
            painter,
            egui::pos2(content_left, rect.center().y),
            key.badge(),
            props.palette,
            props.fade,
            props.flash,
        );
        content_left += badge_w + 8.0;
    }

    let max_text_w = (rect.right() - content_left - 10.0).max(28.0);
    let title_color = Palette::faded(props.palette.text_strong, props.fade);
    let title_galley = layout_single_line(
        painter,
        &props.node.title,
        egui::FontId::proportional(13.0),
        title_color,
        max_text_w,
    );

    if let Some(detail) = &props.node.detail
        && rect.height() >= 42.0
    {
        let detail_color = Palette::faded(props.palette.text_muted, props.fade);
        let detail_galley = layout_single_line(
            painter,
            detail,
            egui::FontId::proportional(10.5),
            detail_color,
            max_text_w,
        );
        let title_h = title_galley.size().y;
        let total_h = title_h + detail_galley.size().y + 2.0;
        let top_y = rect.center().y - total_h * 0.5;
        painter.galley(egui::pos2(content_left, top_y), title_galley, title_color);
        painter.galley(
            egui::pos2(content_left, top_y + title_h + 2.0),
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
            10.0,
            egui::Stroke::new(1.3, Palette::faded(props.palette.accent, 0.8)),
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
        palette.wheel_bg,
        flash,
    );
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::monospace(10.5), text_color);
    let width = (galley.size().x + 10.0).max(20.0);
    let height = 18.0;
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

/// Single-line text layout clipped to `max_width` with a crisp ellipsis so pill titles and
/// subtitles never wrap across multiple rows or collide with each other.
fn layout_single_line(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_width.max(12.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

/// Damped spring curve (`0.0 -> 1.0`) with a brisk launch and gentle ~4% tactile settle
/// for the rolling picker wheel.
fn spring_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let raw = 1.0 - (-7.5 * t).exp() * (t * 1.45 * PI).cos();
    let end = 1.0 - (-7.5_f32).exp() * (1.45 * PI).cos();
    raw / end
}

/// Lively ease-out-back curve (`0.0 -> 1.0`) with a crisp settle overshoot for Z-stack cards.
fn ease_out_back(t: f32, overshoot: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c3 = overshoot + 1.0;
    let u = t - 1.0;
    1.0 + c3 * u * u * u + overshoot * u * u
}

/// Fast, non-overshooting ease-out-quart curve (`0.0 -> 1.0`) for alpha clarity transitions.
fn ease_out_quart(t: f32) -> f32 {
    let inv = (1.0 - t.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv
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
    egui::Color32::from_rgba_premultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

fn narrow_f32(value: usize) -> f32 {
    u16::try_from(value).map_or(f32::from(u16::MAX), f32::from)
}

fn narrow_i32_f32(value: i32) -> f32 {
    i16::try_from(value).map_or(f32::from(i16::MAX), f32::from)
}

#[expect(
    clippy::too_many_arguments,
    reason = "lays out a wheel slot title, optional +N/-M diff stat, and optional detail subtitle"
)]
fn paint_wheel_slot_text(
    ui: &egui::Ui,
    clipped: &egui::Painter,
    row_center: egui::Pos2,
    row_w: f32,
    font_size: f32,
    depth: f32,
    alpha: f32,
    title_color: egui::Color32,
    node: &NavNodeLabel,
    palette: &Palette,
) {
    let stat_gap = 8.0;
    let stat_galley = node.stat.and_then(|stat| {
        layout_stat_mark(
            ui,
            clipped,
            stat,
            (font_size * 0.78).max(9.5),
            alpha,
            palette.text_muted,
        )
    });
    let stat_w = stat_galley
        .as_ref()
        .map_or(0.0, |galley| galley.size().x + stat_gap);
    let title_max_w = (row_w - stat_w).max(48.0);

    let title_galley = layout_single_line(
        clipped,
        &node.title,
        egui::FontId::proportional(font_size),
        title_color,
        title_max_w,
    );
    let title_w = title_galley.size().x;
    let title_h = title_galley.size().y;
    let combined_w = title_w + stat_w;
    let title_x = row_center.x - combined_w * 0.5;
    let show_detail = depth > 0.82 && node.detail.is_some();
    if show_detail && let Some(detail) = &node.detail {
        let detail_color = Palette::faded(palette.text_muted, alpha * 0.92);
        let detail_galley = layout_single_line(
            clipped,
            detail,
            egui::FontId::proportional(11.0),
            detail_color,
            row_w,
        );
        let block_h = title_h + detail_galley.size().y + 1.0;
        let top_y = row_center.y - block_h * 0.5;
        clipped.galley(egui::pos2(title_x, top_y), title_galley, title_color);
        if let Some(stat_galley) = stat_galley {
            let stat_y = top_y + (title_h - stat_galley.size().y) * 0.5;
            clipped.galley(
                egui::pos2(title_x + title_w + stat_gap, stat_y),
                stat_galley,
                palette.text_muted,
            );
        }
        clipped.galley(
            egui::pos2(
                row_center.x - detail_galley.size().x * 0.5,
                top_y + block_h - detail_galley.size().y,
            ),
            detail_galley,
            detail_color,
        );
    } else {
        let title_y = row_center.y - title_h * 0.5;
        clipped.galley(egui::pos2(title_x, title_y), title_galley, title_color);
        if let Some(stat_galley) = stat_galley {
            let stat_y = row_center.y - stat_galley.size().y * 0.5;
            clipped.galley(
                egui::pos2(title_x + title_w + stat_gap, stat_y),
                stat_galley,
                palette.text_muted,
            );
        }
    }
}

/// Formats `+added −removed` line counts (or a binary/rename marker) as a compact single-line
/// colored monospace galley for changed-file wheel rows.
fn layout_stat_mark(
    ui: &egui::Ui,
    painter: &egui::Painter,
    stat: FileStat,
    font_size: f32,
    alpha: f32,
    muted: egui::Color32,
) -> Option<Arc<egui::Galley>> {
    let font_id = egui::FontId::monospace(font_size);
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: f32::INFINITY,
            max_rows: 1,
            break_anywhere: false,
            overflow_character: None,
        },
        ..Default::default()
    };
    match stat.list_mark()? {
        FileListMark::Counts { added, removed } => {
            job.append(
                &added,
                0.0,
                egui::text::TextFormat {
                    font_id: font_id.clone(),
                    color: Palette::faded(added_count_color(ui), alpha),
                    ..Default::default()
                },
            );
            job.append(
                &format!(" {removed}"),
                0.0,
                egui::text::TextFormat {
                    font_id,
                    color: Palette::faded(removed_count_color(ui), alpha),
                    ..Default::default()
                },
            );
        }
        FileListMark::Marker(marker) => {
            job.append(
                marker,
                0.0,
                egui::text::TextFormat {
                    font_id,
                    color: Palette::faded(muted, alpha * 0.9),
                    ..Default::default()
                },
            );
        }
    }
    Some(painter.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::show;
    use crate::git::FileStat;
    use crate::ui::nav::BranchItem;
    use crate::ui::nav::FileItem;
    use crate::ui::nav::HunkItem;
    use crate::ui::nav::NavContext;
    use crate::ui::nav::NavKey;
    use crate::ui::nav::NavState;

    #[test]
    fn entrance_replays_only_after_the_hint_disappears() {
        let ctx = egui::Context::default();
        let frame = |time, visible| {
            let mut progress = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    if visible {
                        progress = Some(super::entrance(ui, ui.scope_id()));
                    }
                },
            );
            output.textures_delta.clear();
            progress
        };
        assert_eq!(frame(0., true), Some(0.));
        let moving = frame(0.06, true).unwrap();
        assert!(moving > 0. && moving < 1.);
        assert_eq!(frame(0.3, true), Some(1.));
        assert_eq!(frame(2., true), Some(1.));
        frame(2.1, false);
        assert_eq!(frame(2.2, true), Some(0.));
    }

    #[test]
    fn composer_hints_follow_the_diff_and_dispatch_their_shortcuts() {
        use crate::ui::pulls::{Event, State};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 600.));
        let frame = |state: &State, events| {
            let model = state.map(anchor, 1., 1.5).unwrap();
            let mut report = super::NavMapReport::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(anchor),
                    events,
                    ..Default::default()
                },
                |ui| report = show(ui, &model),
            );
            output.textures_delta.clear();
            let labels = output
                .shapes
                .into_iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = s.shape {
                        Some((
                            t.galley.text().to_owned(),
                            t.visual_bounding_rect().center(),
                        ))
                    } else {
                        None
                    }
                })
                .collect::<std::collections::HashMap<_, _>>();
            (labels, report.events)
        };
        let mut state = State::sample();
        frame(&state, vec![]);
        let (list, _) = frame(&state, vec![]);
        assert!(!list.contains_key("Comment") && !list.contains_key("Ask AI"));
        state.handle(Event::File(0), &ctx, std::path::Path::new("."));
        for step in [None, Some(NavKey::L), Some(NavKey::V), Some(NavKey::L)] {
            if let Some(key) = step {
                state.zen(key);
            }
            frame(&state, vec![]);
            let (labels, _) = frame(&state, vec![]);
            for (badge, label, key, icon) in [
                ("C", "Comment", NavKey::Comment, "chat-circle"),
                ("A", "Ask AI", NavKey::Ask, "sparkle"),
            ] {
                assert!(labels.contains_key(badge), "missing {badge} after {step:?}");
                assert!(labels.contains_key(label));
                let pos = labels[badge];
                assert!(anchor.contains(pos));
                let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string();
                let between = egui::Rect::from_two_pos(pos, labels[label]).expand(3.);
                assert!(
                    labels
                        .get(&glyph)
                        .is_some_and(|point| between.contains(*point)),
                    "{label} should be marked by its own icon"
                );
                let click = |pressed| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                };
                frame(&state, click(true));
                assert_eq!(
                    frame(&state, click(false)).1,
                    [super::NavMapEvent::Key(key)]
                );
            }
        }
    }

    #[test]
    fn floating_map_paints_near_bottom_center_of_anchor() {
        let branches = [
            BranchItem {
                name: "add-vim-like-nav",
                stat: FileStat::Lines {
                    added: 139,
                    removed: 49,
                },
            },
            BranchItem {
                name: "master",
                stat: FileStat::Lines {
                    added: 0,
                    removed: 0,
                },
            },
        ];
        let files = [
            FileItem {
                path: "src/a.rs",
                stat: FileStat::Lines {
                    added: 12,
                    removed: 3,
                },
            },
            FileItem {
                path: "src/main.rs",
                stat: FileStat::Lines {
                    added: 123,
                    removed: 45,
                },
            },
            FileItem {
                path: "src/z.rs",
                stat: FileStat::Lines {
                    added: 4,
                    removed: 1,
                },
            },
        ];
        let hunks = [
            HunkItem {
                line: 31,
                summary: "fn main()",
            },
            HunkItem {
                line: 74,
                summary: "fn handle()",
            },
            HunkItem {
                line: 118,
                summary: "fn finish()",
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
            active_hunk: Some(1),
            composer_target: None,
            line_count: 180,
            active_line: 74,
            page_lines: super::super::DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();
        nav.on_key(NavKey::L, &ctx, 1.0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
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

    #[test]
    fn long_branch_pill_title_elides_to_single_line_without_wrapping() {
        let egui_ctx = egui::Context::default();
        let input = egui::RawInput::default();
        let mut rows = 0;
        let output = egui_ctx.run_ui(input, |ui| {
            let galley = super::layout_single_line(
                ui.painter(),
                "PR cursor/sidebar-shorthand-extra-long-branch-name",
                egui::FontId::proportional(13.0),
                egui::Color32::WHITE,
                110.0,
            );
            rows = galley.rows.len();
        });
        output.drop_without_applying_deltas();
        assert_eq!(
            rows, 1,
            "ancestor pill title must stay on one line so it never overlaps the subtitle"
        );
    }

    #[test]
    fn zen_progress_animates_reverses_and_resets_between_lists() {
        let ctx = egui::Context::default();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.));
        let mut model = crate::ui::pulls::State::sample()
            .map(anchor, 1., 0.)
            .unwrap();
        let mut frame = |time, progress, transition| {
            model.list_progress = progress;
            model.transition = transition;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(anchor),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    show(ui, &model);
                },
            );
            let mut widths = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if (r.rect.height() - 3.).abs() < 0.01 => Some(r.rect.width()),
                _ => None,
            });
            let fraction = widths
                .next()
                .zip(widths.next())
                .map(|(track, fill)| fill / track);
            output.drop_without_applying_deltas();
            fraction
        };
        frame(0., Some(0.25), None);
        assert!((frame(0.02, Some(0.25), None).unwrap() - 0.25).abs() < 0.01);
        frame(0.04, Some(1.), None);
        let mid = frame(0.10, Some(1.), None).unwrap();
        assert!((0.26..0.99).contains(&mid), "fill jumped to {mid}");
        let turn = frame(0.11, Some(0.2), None).unwrap();
        assert!((turn - mid).abs() < 0.1);
        let reverse = frame(0.17, Some(0.2), None).unwrap();
        assert!(reverse < turn && reverse > 0.2);
        assert!((frame(0.35, Some(0.2), None).unwrap() - 0.2).abs() < 0.01);
        let switch = super::TransitionView {
            kind: super::TransitionKind::ViewSwitch(super::ViewStep::Next),
            progress: 0.1,
            eased: 0.3,
        };
        assert!((frame(0.36, Some(0.9), Some(switch)).unwrap() - 0.9).abs() < 0.01);
        assert!(frame(0.38, None, None).is_none());
        assert!((frame(0.4, Some(0.3), None).unwrap() - 0.3).abs() < 0.01);
    }

    #[test]
    fn stack_switch_remains_visible_after_the_first_few_frames() {
        let base = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 160.));
        for step in [super::ViewStep::Next, super::ViewStep::Prev] {
            let (rect, alpha) = super::animated_front_card_frame(
                base,
                Some(super::ZStackMotion {
                    step,
                    progress: 0.25,
                }),
            );
            assert!(base.top() - rect.top() >= 12., "{step:?}: {rect:?}");
            assert!(alpha > 0.45);
        }
    }

    #[test]
    fn z_stack_motion_drops_in_on_prev_and_advances_forward_on_next() {
        let base = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(340.0, 198.0));

        // Tab (Next): starts recessed (narrower, higher, slightly dimmer) and settles onto base.
        let (next_start, next_alpha_start) = super::animated_front_card_frame(
            base,
            Some(super::ZStackMotion {
                step: super::ViewStep::Next,
                progress: 0.0,
            }),
        );
        assert!(next_start.width() < base.width());
        assert!(next_start.top() < base.top());
        assert!(next_alpha_start < 0.85);
        let (next_end, next_alpha_end) = super::animated_front_card_frame(
            base,
            Some(super::ZStackMotion {
                step: super::ViewStep::Next,
                progress: 1.0,
            }),
        );
        assert!((next_end.left() - base.left()).abs() < 0.1);
        assert!((next_alpha_end - 1.0).abs() < 0.01);

        // Shift+Tab (Prev): new card drops down from translucent to crisp opaque onto base.
        let (prev_start, prev_alpha_start) = super::animated_front_card_frame(
            base,
            Some(super::ZStackMotion {
                step: super::ViewStep::Prev,
                progress: 0.0,
            }),
        );
        assert!(prev_start.top() < base.top());
        assert!(prev_alpha_start < 0.25);
        let (prev_end, prev_alpha_end) = super::animated_front_card_frame(
            base,
            Some(super::ZStackMotion {
                step: super::ViewStep::Prev,
                progress: 1.0,
            }),
        );
        assert!((prev_end.top() - base.top()).abs() < 0.1);
        assert!((prev_alpha_end - 1.0).abs() < 0.01);
    }

    #[test]
    fn horizontal_level_motion_morphs_boxes_across_left_center_right() {
        let hud = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 320.0));
        let center = egui::Rect::from_min_size(egui::pos2(320.0, 60.0), egui::vec2(360.0, 198.0));
        let left_rest = super::immediate_left_rect(hud, center);
        let right_rest = super::immediate_right_rect(hud, center);

        // L (LevelIn): incoming center starts at right child and glides left into center;
        // outgoing center starts at center and shrinks left into immediate parent.
        let in_start = Some(super::LevelMotion {
            dir: super::LevelDir::In,
            progress: 0.0,
        });
        let center_in_0 = super::animated_center_rect(hud, center, in_start);
        assert!((center_in_0.center().x - right_rest.center().x).abs() < 0.5);
        assert!(center_in_0.height() < center.height());
        let (anc_in_0, _) = super::animated_ancestor_rect(left_rest, center, 0, in_start);
        assert!((anc_in_0.center().x - center.center().x).abs() < 0.5);
        assert!((anc_in_0.height() - center.height()).abs() < 0.5);

        let in_end = Some(super::LevelMotion {
            dir: super::LevelDir::In,
            progress: 1.0,
        });
        let center_in_1 = super::animated_center_rect(hud, center, in_end);
        assert!((center_in_1.center().x - center.center().x).abs() < 0.5);
        let (anc_in_1, _) = super::animated_ancestor_rect(left_rest, center, 0, in_end);
        assert!((anc_in_1.center().x - left_rest.center().x).abs() < 0.5);

        // H (LevelOut): incoming center starts at left parent and glides right into center;
        // outgoing center starts at center and shrinks right into right child.
        let out_start = Some(super::LevelMotion {
            dir: super::LevelDir::Out,
            progress: 0.0,
        });
        let center_out_0 = super::animated_center_rect(hud, center, out_start);
        assert!((center_out_0.center().x - left_rest.center().x).abs() < 0.5);
        let (child_out_0, _) = super::animated_right_child_rect(right_rest, center, out_start);
        assert!((child_out_0.center().x - center.center().x).abs() < 0.5);
        assert!((child_out_0.height() - center.height()).abs() < 0.5);
    }
}
