//! Floating bottom-center navigation map HUD painted over the review window.

use super::EdgeOverflow;
use super::KeyFlashView;
use super::NavKey;
use super::NavMapModel;
use super::NavNodeLabel;
use super::TransitionView;
use super::ViewCarousel;
use super::ViewStep;
use super::state::TransitionKind;
use crate::ui::kit::clamped_u8;

/// Maximum width of the floating HUD card so it never spans the entire monitor.
const MAX_HUD_WIDTH: f32 = 760.0;
/// Minimum width of the floating HUD card so spatial columns stay legible.
const MIN_HUD_WIDTH: f32 = 420.0;
/// Vertical clearance above the bottom edge of the anchor (above the status bar).
const BOTTOM_MARGIN: f32 = 16.0;
/// Slide distance in pixels for horizontal level transitions.
const LEVEL_SLIDE_PX: f32 = 26.0;
/// Slide distance in pixels for vertical sibling transitions.
const SIBLING_SLIDE_PX: f32 = 16.0;

/// User interaction triggered by clicking a node inside the floating navigation map.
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
    card_bg: egui::Color32,
    card_border: egui::Color32,
    node_bg: egui::Color32,
    node_border: egui::Color32,
    current_bg: egui::Color32,
    current_border: egui::Color32,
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
    fn new(opacity: f32) -> Self {
        let a = opacity.clamp(0.0, 1.0);
        Self {
            opacity: a,
            card_bg: rgba(20, 23, 30, 236.0 * a),
            card_border: rgba(74, 84, 104, 195.0 * a),
            node_bg: rgba(31, 36, 47, 215.0 * a),
            node_border: rgba(66, 76, 96, 175.0 * a),
            current_bg: rgba(34, 52, 78, 240.0 * a),
            current_border: rgba(96, 172, 252, 235.0 * a),
            accent: rgba(96, 178, 255, 255.0 * a),
            text_strong: rgba(238, 243, 252, 255.0 * a),
            text_muted: rgba(154, 166, 188, 255.0 * a),
            keycap_bg: rgba(42, 48, 62, 235.0 * a),
            keycap_border: rgba(92, 104, 128, 215.0 * a),
            visual_bg: rgba(84, 58, 26, 225.0 * a),
            visual_border: rgba(232, 172, 74, 225.0 * a),
            connector: rgba(86, 98, 122, 160.0 * a),
        }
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

/// Paints the floating navigation map near the bottom center of `model.anchor`.
pub(in crate::ui) fn show(ui: &mut egui::Ui, model: &NavMapModel<'_>) -> NavMapReport {
    let mut report = NavMapReport::default();
    if model.opacity <= 0.001 {
        return report;
    }
    let palette = Palette::new(model.opacity);
    let area_id = ui.make_persistent_id("floating-nav-map");
    let hud_width = (model.anchor.width() - 32.0).clamp(MIN_HUD_WIDTH, MAX_HUD_WIDTH);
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
            let frame = egui::Frame::NONE
                .fill(palette.card_bg)
                .stroke(egui::Stroke::new(1.0, palette.card_border))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .shadow(egui::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 2,
                    color: rgba(0, 0, 0, 130.0 * palette.opacity),
                });
            frame.show(ui, |ui| {
                ui.set_width(hud_width);
                paint_hud(ui, model, &palette, &mut report.events);
            });
        });
    let rect = shown.response.rect;
    report.rect = Some(rect);
    report.hovered = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| rect.contains(pos));
    report
}

fn paint_hud(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    paint_header(ui, model, palette);
    if let Some(banner) = &model.visual_banner {
        ui.add_space(5.0);
        paint_banner(
            ui,
            banner,
            palette.visual_bg,
            palette.visual_border,
            palette.text_strong,
        );
    }
    if let Some(notice) = model.notice {
        ui.add_space(5.0);
        paint_banner(
            ui,
            notice,
            Palette::faded(palette.current_bg, 0.9),
            Palette::faded(palette.accent, 0.8),
            palette.text_strong,
        );
    }
    ui.add_space(8.0);
    paint_spatial_map(ui, model, palette, events);
}

fn paint_header(ui: &mut egui::Ui, model: &NavMapModel<'_>, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(model.level_title.to_ascii_uppercase())
                .small()
                .strong()
                .color(palette.accent),
        );
        ui.label(
            egui::RichText::new("·  H left  J/K move  L enter  TAB view")
                .small()
                .color(Palette::faded(palette.text_muted, 0.78)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(flash) = model.key_flash {
                paint_live_keystroke_pill(ui, flash, palette);
            }
        });
    });
}

fn paint_live_keystroke_pill(ui: &mut egui::Ui, flash: KeyFlashView, palette: &Palette) {
    let glow = flash.intensity.clamp(0.0, 1.0);
    let bg = lerp_color(palette.keycap_bg, palette.accent, 0.25 + 0.65 * glow);
    let border = lerp_color(palette.keycap_border, palette.text_strong, 0.3 + 0.7 * glow);
    let text_color = Palette::faded(palette.text_strong, 0.45 + 0.55 * glow);
    let pill = egui::Frame::NONE
        .fill(Palette::faded(bg, 0.25 + 0.75 * glow))
        .stroke(egui::Stroke::new(
            1.0 + 0.6 * glow,
            Palette::faded(border, glow),
        ))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(7, 2));
    let shown = pill.show(ui, |ui| {
        ui.label(
            egui::RichText::new(flash.key.badge())
                .monospace()
                .small()
                .strong()
                .color(text_color),
        );
    });
    if glow > 0.05 {
        let halo_expand = 1.0 + (1.0 - glow) * 4.0;
        ui.painter().rect_stroke(
            shown.response.rect.expand(halo_expand),
            6.0,
            egui::Stroke::new(1.2, Palette::faded(palette.accent, glow * 0.55)),
            egui::StrokeKind::Outside,
        );
    }
}

fn paint_banner(
    ui: &mut egui::Ui,
    text: &str,
    fill: egui::Color32,
    border: egui::Color32,
    text_color: egui::Color32,
) {
    egui::Frame::NONE
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, border))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .small()
                    .monospace()
                    .color(text_color),
            );
        });
}

fn paint_spatial_map(
    ui: &mut egui::Ui,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let total_w = ui.available_width().max(380.0);
    let map_h = if model.view_carousel.is_some() {
        166.0
    } else {
        134.0
    };
    let (map_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, map_h), egui::Sense::hover());
    let clip_painter = ui.painter_at(map_rect);

    let (dx, dy) = motion_offsets(model.transition);

    // Three horizontal zones: Left (H ancestors), Center (K / Current+Tab / J), Right (L child).
    let side_w = (total_w * 0.27).clamp(112.0, 200.0);
    let gap = 18.0;
    let center_w = (total_w - 2.0 * side_w - 2.0 * gap).max(160.0);
    let left_x = map_rect.left();
    let center_x = left_x + side_w + gap;
    let right_x = center_x + center_w + gap;
    let mid_y = map_rect.center().y;

    let current_h = if model.view_carousel.is_some() {
        64.0
    } else {
        40.0
    };
    let current_rect = egui::Rect::from_center_size(
        egui::pos2(center_x + center_w * 0.5 + dx, mid_y + dy),
        egui::vec2(center_w, current_h),
    );

    // Horizontal connectors linking parent -> current -> child.
    if !model.ancestors.is_empty() {
        let from = egui::pos2(left_x + side_w + dx * 0.65, mid_y);
        let to = egui::pos2(current_rect.left() - 2.0, mid_y + dy * 0.35);
        clip_painter.line_segment([from, to], egui::Stroke::new(1.2, palette.connector));
    }
    if model.child.is_some() {
        let from = egui::pos2(current_rect.right() + 2.0, mid_y + dy * 0.35);
        let to = egui::pos2(right_x + dx * 0.65, mid_y);
        clip_painter.line_segment([from, to], egui::Stroke::new(1.2, palette.connector));
    }

    // Left zone: H ancestor chain.
    let left_rect = egui::Rect::from_min_size(
        egui::pos2(left_x + dx * 0.65, map_rect.top()),
        egui::vec2(side_w, map_h),
    );
    paint_left_ancestors(ui, &clip_painter, left_rect, model, palette, events);

    // Center zone: K siblings above, Current (+3D Tab carousel), J siblings below.
    paint_vertical_siblings(
        ui,
        &clip_painter,
        current_rect,
        &model.siblings_above,
        SiblingSide::Above,
        model.key_flash,
        palette,
        events,
    );
    paint_vertical_siblings(
        ui,
        &clip_painter,
        current_rect,
        &model.siblings_below,
        SiblingSide::Below,
        model.key_flash,
        palette,
        events,
    );
    paint_current_card(ui, &clip_painter, current_rect, model, palette, events);

    // Right zone: L child preview + optional V extra hint.
    let right_rect = egui::Rect::from_min_size(
        egui::pos2(right_x + dx * 0.65, map_rect.top()),
        egui::vec2(side_w, map_h),
    );
    paint_right_child(ui, &clip_painter, right_rect, model, palette, events);

    // Edge fade masks where content exceeds the bounded window.
    paint_edge_fades(&clip_painter, map_rect, model, palette);
}

fn motion_offsets(transition: Option<TransitionView>) -> (f32, f32) {
    let Some(tr) = transition else {
        return (0.0, 0.0);
    };
    let remain = 1.0 - tr.eased;
    match tr.kind {
        TransitionKind::LevelIn => (remain * LEVEL_SLIDE_PX, 0.0),
        TransitionKind::LevelOut => (-remain * LEVEL_SLIDE_PX, 0.0),
        TransitionKind::SiblingNext => (0.0, remain * SIBLING_SLIDE_PX),
        TransitionKind::SiblingPrev => (0.0, -remain * SIBLING_SLIDE_PX),
        TransitionKind::ViewSwitch(_) => (0.0, 0.0),
    }
}

fn paint_left_ancestors(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    zone: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    if model.ancestors.is_empty() {
        painter.text(
            zone.center(),
            egui::Align2::CENTER_CENTER,
            "Root",
            egui::FontId::proportional(11.0),
            Palette::faded(palette.text_muted, 0.55),
        );
        return;
    }
    let mid_y = zone.center().y;
    let parent_h = 38.0;
    let parent_rect = egui::Rect::from_center_size(
        egui::pos2(zone.center().x, mid_y),
        egui::vec2(zone.width(), parent_h),
    );
    let count = model.ancestors.len();
    if count >= 2 {
        let gp = &model.ancestors[count - 2];
        let gp_rect = egui::Rect::from_center_size(
            egui::pos2(zone.center().x, mid_y - parent_h - 6.0),
            egui::vec2(zone.width() * 0.92, 24.0),
        );
        paint_node_box(
            painter,
            gp_rect,
            gp,
            NodeEmphasis::Faded(0.55),
            model.key_flash,
            palette,
        );
        // Subtle vertical breadcrumb link from grandparent down to parent.
        painter.line_segment(
            [
                egui::pos2(gp_rect.center().x, gp_rect.bottom()),
                egui::pos2(parent_rect.center().x, parent_rect.top()),
            ],
            egui::Stroke::new(1.0, Palette::faded(palette.connector, 0.6)),
        );
    }
    let parent = &model.ancestors[count - 1];
    paint_node_box(
        painter,
        parent_rect,
        parent,
        NodeEmphasis::Secondary,
        model.key_flash,
        palette,
    );
    let response = ui.interact(
        parent_rect,
        ui.make_persistent_id("nav-parent"),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        events.push(NavMapEvent::Key(NavKey::H));
    }
}

#[derive(Clone, Copy)]
enum SiblingSide {
    Above,
    Below,
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints one sibling rail from borrowed HUD state without allocating an intermediate layout struct"
)]
fn paint_vertical_siblings(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    current_rect: egui::Rect,
    siblings: &[NavNodeLabel],
    side: SiblingSide,
    key_flash: Option<KeyFlashView>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let row_h = 22.0;
    let gap = 4.0;
    for (idx, sibling) in siblings.iter().enumerate() {
        let distance = match side {
            SiblingSide::Above => siblings.len() - idx,
            SiblingSide::Below => idx + 1,
        };
        let step_index = f32::from(u8::try_from(distance).unwrap_or(2));
        let y_center = match side {
            SiblingSide::Above => {
                current_rect.top() - gap - row_h * 0.5 - (step_index - 1.0) * (row_h + gap)
            }
            SiblingSide::Below => {
                current_rect.bottom() + gap + row_h * 0.5 + (step_index - 1.0) * (row_h + gap)
            }
        };
        let width_scale = if distance == 1 { 0.94 } else { 0.84 };
        let alpha = if distance == 1 { 0.82 } else { 0.42 };
        let rect = egui::Rect::from_center_size(
            egui::pos2(current_rect.center().x, y_center),
            egui::vec2(current_rect.width() * width_scale, row_h),
        );
        if distance == 1 {
            let (a, b) = match side {
                SiblingSide::Above => (
                    egui::pos2(current_rect.center().x, rect.bottom()),
                    egui::pos2(current_rect.center().x, current_rect.top()),
                ),
                SiblingSide::Below => (
                    egui::pos2(current_rect.center().x, current_rect.bottom()),
                    egui::pos2(current_rect.center().x, rect.top()),
                ),
            };
            painter.line_segment([a, b], egui::Stroke::new(1.0, palette.connector));
        }
        paint_node_box(
            painter,
            rect,
            sibling,
            NodeEmphasis::Faded(alpha),
            key_flash,
            palette,
        );
        if distance == 1 {
            let (id_salt, key) = match side {
                SiblingSide::Above => ("nav-sibling-k", NavKey::K),
                SiblingSide::Below => ("nav-sibling-j", NavKey::J),
            };
            let response = ui.interact(rect, ui.make_persistent_id(id_salt), egui::Sense::click());
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                events.push(NavMapEvent::Key(key));
            }
        }
    }
}

fn paint_current_card(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let stroke_w = if model.key_flash.is_some() { 1.6 } else { 1.25 };
    painter.rect(
        rect,
        7.0,
        palette.current_bg,
        egui::Stroke::new(stroke_w, palette.current_border),
        egui::StrokeKind::Inside,
    );

    let title_y = if model.view_carousel.is_some() {
        rect.top() + 15.0
    } else {
        rect.center().y
    };
    let title_text = match &model.current.detail {
        Some(detail) if model.view_carousel.is_none() => {
            format!("{}  ·  {detail}", model.current.title)
        }
        _ => model.current.title.clone(),
    };
    painter.text(
        egui::pos2(rect.center().x, title_y),
        egui::Align2::CENTER_CENTER,
        title_text,
        egui::FontId::proportional(13.5),
        palette.text_strong,
    );

    if let Some(carousel) = &model.view_carousel {
        let carousel_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.top() + 30.0),
            egui::pos2(rect.right() - 8.0, rect.bottom() - 6.0),
        );
        paint_view_carousel(
            ui,
            painter,
            carousel_rect,
            carousel,
            model.transition,
            model.key_flash,
            palette,
            events,
        );
    }
}

/// Draws the current view in front with recessed 3D-perspective peeks of the previous
/// and next `Tab` views, smoothly rotating during `TransitionKind::ViewSwitch`.
#[expect(
    clippy::too_many_arguments,
    reason = "draws the 3D carousel directly into the clipped painter using borrowed frame inputs"
)]
fn paint_view_carousel(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    carousel: &ViewCarousel,
    transition: Option<TransitionView>,
    key_flash: Option<KeyFlashView>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    // Signed rotation offset in -1.0..=1.0 during Tab / Shift+Tab switch.
    let rot_offset = match transition {
        Some(TransitionView {
            kind: TransitionKind::ViewSwitch(ViewStep::Next),
            eased,
        }) => 1.0 - eased,
        Some(TransitionView {
            kind: TransitionKind::ViewSwitch(ViewStep::Prev),
            eased,
        }) => -(1.0 - eased),
        _ => 0.0,
    };
    let center_w = (rect.width() * 0.44).clamp(84.0, 134.0);
    let peek_w = (rect.width() * 0.28).clamp(58.0, 92.0);
    let cy = rect.center().y;
    let cx = rect.center().x;
    let shift_x = rot_offset * 22.0;

    // Left recessed perspective card (previous view).
    if let Some(prev) = &carousel.prev {
        let prev_rect = egui::Rect::from_center_size(
            egui::pos2(
                cx - center_w * 0.56 - peek_w * 0.34 + shift_x * 0.6,
                cy + 1.0,
            ),
            egui::vec2(peek_w, rect.height() * 0.78),
        );
        paint_perspective_card(painter, prev_rect, prev, PerspectiveSide::Left, palette);
        let resp = ui.interact(
            prev_rect,
            ui.make_persistent_id("nav-view-prev"),
            egui::Sense::click(),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            events.push(NavMapEvent::Key(NavKey::ShiftTab));
        }
    }

    // Right recessed perspective card (next view + TAB keycap).
    if let Some(next) = &carousel.next {
        let next_rect = egui::Rect::from_center_size(
            egui::pos2(
                cx + center_w * 0.56 + peek_w * 0.34 + shift_x * 0.6,
                cy + 1.0,
            ),
            egui::vec2(peek_w, rect.height() * 0.78),
        );
        paint_perspective_card(painter, next_rect, next, PerspectiveSide::Right, palette);
        let resp = ui.interact(
            next_rect,
            ui.make_persistent_id("nav-view-next"),
            egui::Sense::click(),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            events.push(NavMapEvent::Key(NavKey::Tab));
        }
    }

    // Front active view card (drawn on top of the recessed side cards).
    let front_scale = 1.0 - rot_offset.abs() * 0.08;
    let front_rect = egui::Rect::from_center_size(
        egui::pos2(cx + shift_x, cy),
        egui::vec2(center_w * front_scale, rect.height() * front_scale),
    );
    let tab_glow =
        flash_strength(key_flash, NavKey::Tab).max(flash_strength(key_flash, NavKey::ShiftTab));
    let front_fill = lerp_color(
        rgba(48, 82, 130, 240.0 * palette.opacity),
        palette.accent,
        tab_glow * 0.35,
    );
    let front_stroke = lerp_color(palette.accent, palette.text_strong, tab_glow * 0.7);
    painter.rect(
        front_rect,
        5.0,
        front_fill,
        egui::Stroke::new(1.1 + 0.5 * tab_glow, front_stroke),
        egui::StrokeKind::Inside,
    );
    painter.text(
        egui::pos2(front_rect.left() + 8.0, front_rect.center().y),
        egui::Align2::LEFT_CENTER,
        &carousel.current,
        egui::FontId::proportional(11.0),
        palette.text_strong,
    );
    paint_keycap(
        painter,
        egui::pos2(front_rect.right() - 18.0, front_rect.center().y),
        NavKey::Tab,
        tab_glow,
        palette,
    );
}

#[derive(Clone, Copy)]
enum PerspectiveSide {
    Left,
    Right,
}

fn paint_perspective_card(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    side: PerspectiveSide,
    palette: &Palette,
) {
    // Taper the far vertical edge slightly to convey 3D perspective depth.
    let taper = 3.0;
    let pts = match side {
        PerspectiveSide::Left => vec![
            egui::pos2(rect.left(), rect.top() + taper),
            egui::pos2(rect.right(), rect.top()),
            egui::pos2(rect.right(), rect.bottom()),
            egui::pos2(rect.left(), rect.bottom() - taper),
        ],
        PerspectiveSide::Right => vec![
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.right(), rect.top() + taper),
            egui::pos2(rect.right(), rect.bottom() - taper),
            egui::pos2(rect.left(), rect.bottom()),
        ],
    };
    let alpha = match side {
        PerspectiveSide::Left => 0.45,
        PerspectiveSide::Right => 0.62,
    };
    painter.add(egui::Shape::convex_polygon(
        pts,
        Palette::faded(palette.node_bg, alpha),
        egui::Stroke::new(1.0, Palette::faded(palette.node_border, alpha)),
    ));
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(10.0),
        Palette::faded(palette.text_muted, alpha + 0.18),
    );
}

fn paint_right_child(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    zone: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
    events: &mut Vec<NavMapEvent>,
) {
    let mid_y = zone.center().y;
    if let Some(child) = &model.child {
        let child_rect = egui::Rect::from_center_size(
            egui::pos2(zone.center().x, mid_y),
            egui::vec2(zone.width(), 38.0),
        );
        paint_node_box(
            painter,
            child_rect,
            child,
            NodeEmphasis::Secondary,
            model.key_flash,
            palette,
        );
        let response = ui.interact(
            child_rect,
            ui.make_persistent_id("nav-child"),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            let key = child.key_hint.unwrap_or(NavKey::L);
            events.push(NavMapEvent::Key(key));
        }
    }
    if let Some((key, label)) = &model.extra_hint {
        let hint_y = if model.child.is_some() {
            mid_y + 34.0
        } else {
            mid_y
        };
        let hint_rect = egui::Rect::from_center_size(
            egui::pos2(zone.center().x, hint_y),
            egui::vec2(zone.width(), 28.0),
        );
        let hint_node = NavNodeLabel {
            title: label.clone(),
            detail: None,
            key_hint: Some(*key),
        };
        paint_node_box(
            painter,
            hint_rect,
            &hint_node,
            NodeEmphasis::Secondary,
            model.key_flash,
            palette,
        );
        let response = ui.interact(
            hint_rect,
            ui.make_persistent_id("nav-extra-hint"),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            events.push(NavMapEvent::Key(*key));
        }
    }
}

#[derive(Clone, Copy)]
enum NodeEmphasis {
    Secondary,
    Faded(f32),
}

fn paint_node_box(
    painter: &egui::Painter,
    rect: egui::Rect,
    node: &NavNodeLabel,
    emphasis: NodeEmphasis,
    key_flash: Option<KeyFlashView>,
    palette: &Palette,
) {
    let alpha = match emphasis {
        NodeEmphasis::Secondary => 0.92,
        NodeEmphasis::Faded(a) => a,
    };
    let glow = node.key_hint.map_or(0.0, |k| flash_strength(key_flash, k));
    let bg = lerp_color(
        Palette::faded(palette.node_bg, alpha),
        Palette::faded(palette.current_bg, 0.95),
        glow * 0.7,
    );
    let border = lerp_color(
        Palette::faded(palette.node_border, alpha),
        palette.accent,
        glow,
    );
    painter.rect(
        rect,
        6.0,
        bg,
        egui::Stroke::new(1.0 + 0.5 * glow, border),
        egui::StrokeKind::Inside,
    );

    let text_left = rect.left() + 8.0;
    let title_y = if node.detail.is_some() && rect.height() >= 32.0 {
        rect.top() + 12.0
    } else {
        rect.center().y
    };
    painter.text(
        egui::pos2(text_left, title_y),
        egui::Align2::LEFT_CENTER,
        &node.title,
        egui::FontId::proportional(11.5),
        Palette::faded(palette.text_strong, (alpha + glow * 0.3).min(1.0)),
    );
    if let Some(detail) = &node.detail
        && rect.height() >= 32.0
    {
        painter.text(
            egui::pos2(text_left, rect.bottom() - 10.0),
            egui::Align2::LEFT_CENTER,
            detail,
            egui::FontId::proportional(10.0),
            Palette::faded(palette.text_muted, alpha),
        );
    }
    if let Some(key) = node.key_hint {
        let cap_x = rect.right() - 14.0 - if key.badge().len() > 2 { 10.0 } else { 0.0 };
        paint_keycap(
            painter,
            egui::pos2(cap_x, rect.center().y),
            key,
            glow,
            palette,
        );
    }
}

fn paint_keycap(
    painter: &egui::Painter,
    center: egui::Pos2,
    key: NavKey,
    glow: f32,
    palette: &Palette,
) {
    let text = key.badge();
    let width = (f32::from(u8::try_from(text.len()).unwrap_or(5)) * 6.5 + 8.0).max(18.0);
    let rect = egui::Rect::from_center_size(center, egui::vec2(width, 16.0));
    let fill = lerp_color(palette.keycap_bg, palette.accent, glow * 0.85);
    let stroke = lerp_color(palette.keycap_border, palette.text_strong, glow);
    painter.rect(
        rect,
        4.0,
        fill,
        egui::Stroke::new(1.0 + 0.5 * glow, stroke),
        egui::StrokeKind::Inside,
    );
    if glow > 0.08 {
        painter.rect_stroke(
            rect.expand(1.5 + (1.0 - glow) * 2.5),
            5.0,
            egui::Stroke::new(1.0, Palette::faded(palette.accent, glow * 0.55)),
            egui::StrokeKind::Outside,
        );
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::monospace(9.5),
        lerp_color(palette.text_muted, palette.text_strong, 0.35 + 0.65 * glow),
    );
}

fn paint_edge_fades(
    painter: &egui::Painter,
    rect: egui::Rect,
    model: &NavMapModel<'_>,
    palette: &Palette,
) {
    let steps = 4u8;
    if model.overflow.top == EdgeOverflow::Clipped {
        let strip_h = 22.0;
        for step in 0..steps {
            let t = f32::from(step) / f32::from(steps);
            let slice_h = strip_h / f32::from(steps);
            let y0 = rect.top() + f32::from(step) * slice_h;
            let band = egui::Rect::from_min_size(
                egui::pos2(rect.left(), y0),
                egui::vec2(rect.width(), slice_h + 0.5),
            );
            painter.rect_filled(band, 0.0, Palette::faded(palette.card_bg, (1.0 - t) * 0.85));
        }
    }
    if model.overflow.bottom == EdgeOverflow::Clipped {
        let strip_h = 22.0;
        for step in 0..steps {
            let t = f32::from(step) / f32::from(steps);
            let slice_h = strip_h / f32::from(steps);
            let y1 = rect.bottom() - f32::from(step) * slice_h;
            let band = egui::Rect::from_min_max(
                egui::pos2(rect.left(), y1 - slice_h - 0.5),
                egui::pos2(rect.right(), y1),
            );
            painter.rect_filled(band, 0.0, Palette::faded(palette.card_bg, (1.0 - t) * 0.85));
        }
    }
    if model.overflow.left == EdgeOverflow::Clipped {
        let strip_w = 24.0;
        for step in 0..steps {
            let t = f32::from(step) / f32::from(steps);
            let slice_w = strip_w / f32::from(steps);
            let x0 = rect.left() + f32::from(step) * slice_w;
            let band = egui::Rect::from_min_size(
                egui::pos2(x0, rect.top()),
                egui::vec2(slice_w + 0.5, rect.height()),
            );
            painter.rect_filled(band, 0.0, Palette::faded(palette.card_bg, (1.0 - t) * 0.85));
        }
    }
    if model.overflow.right == EdgeOverflow::Clipped {
        let strip_w = 20.0;
        for step in 0..steps {
            let t = f32::from(step) / f32::from(steps);
            let slice_w = strip_w / f32::from(steps);
            let x1 = rect.right() - f32::from(step) * slice_w;
            let band = egui::Rect::from_min_max(
                egui::pos2(x1 - slice_w - 0.5, rect.top()),
                egui::pos2(x1, rect.bottom()),
            );
            painter.rect_filled(band, 0.0, Palette::faded(palette.card_bg, (1.0 - t) * 0.72));
        }
    }
}

fn flash_strength(flash: Option<KeyFlashView>, key: NavKey) -> f32 {
    match flash {
        Some(active) if active.key == key => active.intensity,
        _ => 0.0,
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, clamped_u8(a))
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

#[cfg(test)]
mod tests {
    use super::show;
    use crate::ui::nav::NavContext;
    use crate::ui::nav::NavKey;
    use crate::ui::nav::NavState;

    #[test]
    fn floating_map_paints_near_bottom_center_of_anchor() {
        let branches = vec!["add-vim-like-nav".to_owned(), "master".to_owned()];
        let files = ["src/a.rs", "src/main.rs", "src/z.rs"];
        let ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "add-vim-like-nav",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/main.rs"),
            hunk_count: 3,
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
            rect.bottom() > anchor.bottom() - 40.0 && rect.bottom() <= anchor.bottom(),
            "anchored near bottom edge: {rect:?}"
        );
    }
}
