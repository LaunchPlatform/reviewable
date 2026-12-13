//! Mini-map widget: renders one bar (unified/file) or two bars (split) with clickable hunks.

use super::model::BG_SURFACE;
use super::model::HunkColorKind;
use super::model::LaidOutHunk;
use super::model::MIN_HUNK_HEIGHT;
use super::model::MinimapBarData;
use super::model::MinimapData;
use super::model::MinimapHunk;
use super::model::MinimapMode;
use super::model::fraction_for_y;
use super::model::layout_hunk_rects;
use super::model::minimap_content_height;
use super::model::row_for_y;
use super::model::viewport_band;

/// Width of one bar in single-bar mode (unified diff / read-only file).
const SINGLE_BAR_WIDTH: f32 = 52.0;
/// Width of each bar in split diff mode (left base + right change).
const SPLIT_BAR_WIDTH: f32 = 34.0;
/// Gap between the two bars in split mode.
const SPLIT_BAR_GAP: f32 = 4.0;
/// Horizontal padding on each side of the mini-map rail.
const OUTER_PAD_X: f32 = 3.0;
/// Width of the solid add/delete hunk color stripe on the left edge of each bar.
const HUNK_STRIPE_WIDTH: f32 = 5.0;
/// Gap between the hunk color stripe and the miniature code preview.
const HUNK_STRIPE_GAP: f32 = 2.0;
/// Minimum width reserved for the code viewport before hiding the mini-map.
pub(in crate::ui) const MIN_CODE_WIDTH: f32 = 160.0;

/// Colors for hunk stripes and hover/active overlays.
const COLOR_ADD: egui::Color32 = egui::Color32::from_rgb(56, 186, 98);
const COLOR_ADD_HOVER: egui::Color32 = egui::Color32::from_rgb(92, 226, 134);
const COLOR_DELETE: egui::Color32 = egui::Color32::from_rgb(224, 78, 86);
const COLOR_DELETE_HOVER: egui::Color32 = egui::Color32::from_rgb(252, 118, 124);
const COLOR_CONTEXT_HUNK: egui::Color32 = egui::Color32::from_rgb(104, 134, 186);
const COLOR_CONTEXT_HUNK_HOVER: egui::Color32 = egui::Color32::from_rgb(144, 178, 232);
const COLOR_RAIL_BORDER: egui::Color32 = egui::Color32::from_rgb(44, 48, 58);
/// Unified gutter chip, matching the `−N` mark beside a review line.
const COLOR_DELETION_CHIP: egui::Color32 = egui::Color32::from_rgb(92, 34, 40);
const COLOR_DELETION_CHIP_HOVER: egui::Color32 = egui::Color32::from_rgb(128, 46, 54);
const COLOR_DELETION_CHIP_TEXT: egui::Color32 = egui::Color32::from_rgb(255, 206, 206);
/// Tallest `−N` chip. Taller hunks keep the chip on the anchor row instead of stretching it.
const DELETION_CHIP_MAX_HEIGHT: f32 = 12.0;

fn color_add_wash() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(56, 186, 98, 40)
}

fn color_add_wash_hover() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(86, 224, 128, 86)
}

fn color_delete_wash() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(224, 78, 86, 40)
}

fn color_delete_wash_hover() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(252, 118, 124, 86)
}

fn color_context_wash() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(104, 134, 186, 36)
}

fn color_context_wash_hover() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(144, 178, 232, 76)
}

fn color_viewport_fill() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 20)
}

fn color_viewport_stroke() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 62)
}

fn color_active_stroke() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 185)
}

/// Total rail width in points for `mode`.
pub(in crate::ui) fn widget_width(mode: MinimapMode) -> f32 {
    match mode {
        MinimapMode::Single => OUTER_PAD_X * 2.0 + SINGLE_BAR_WIDTH,
        MinimapMode::Split => OUTER_PAD_X * 2.0 + SPLIT_BAR_WIDTH * 2.0 + SPLIT_BAR_GAP,
    }
}

/// Whether the background mini-map worker is currently showing inline progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum MinimapLoadState {
    #[default]
    Idle,
    Loading,
}

/// Scroll state of the adjacent code viewport in fractional code-row coordinates (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct MinimapViewport {
    pub(in crate::ui) top_frac: f32,
    pub(in crate::ui) bottom_frac: f32,
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct MinimapProps<'a> {
    pub(in crate::ui) mode: MinimapMode,
    pub(in crate::ui) data: Option<&'a MinimapData>,
    pub(in crate::ui) load_state: MinimapLoadState,
    pub(in crate::ui) viewport: Option<MinimapViewport>,
    pub(in crate::ui) active_hunk_line: u32,
    /// Arrival brightness (`0.0..=1.0`) for `active_hunk_line`. Zero leaves the stripe at rest.
    pub(in crate::ui) hunk_flash: f32,
}

/// User actions emitted by [`show`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) enum MinimapEvent {
    /// Clicked a hunk block in the mini-map: jump to that hunk.
    JumpToHunk {
        line: u32,
        row: u32,
        nav: Option<u32>,
    },
    /// Clicked outside a hunk: ease scroll to this 1-based viewport row.
    ScrollToRow(u32),
    /// Dragged vertically on the mini-map rail: scrub directly to this fraction (`0.0..=1.0`).
    ScrubFraction(f32),
    /// Clicked the inline cancel button while mini-map generation is in progress.
    Cancel,
}

/// Per-host texture cache so each completed [`MinimapData`] uploads to the GPU once.
#[derive(Default)]
pub(in crate::ui) struct MinimapTextureCache {
    revision: Option<u64>,
    handles: Vec<egui::TextureHandle>,
}

impl std::fmt::Debug for MinimapTextureCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MinimapTextureCache")
            .field("revision", &self.revision)
            .field("textures", &self.handles.len())
            .finish()
    }
}

impl MinimapTextureCache {
    fn sync(&mut self, ui: &egui::Ui, data: &MinimapData) {
        if self.revision == Some(data.revision) && self.handles.len() == data.bars.len() {
            return;
        }
        self.handles.clear();
        let options = egui::TextureOptions {
            magnification: egui::TextureFilter::Linear,
            minification: egui::TextureFilter::Linear,
            wrap_mode: egui::TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        };
        let base_id = ui.make_persistent_id(("minimap-tex", data.revision));
        for (index, bar) in data.bars.iter().enumerate() {
            let name = format!("minimap-{base_id:?}-{index}");
            let handle = ui.ctx().load_texture(name, bar.image.clone(), options);
            self.handles.push(handle);
        }
        self.revision = Some(data.revision);
    }
}

/// Paints the code mini-map inside `ui.available_rect_before_wrap()` and returns any user action.
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    props: &MinimapProps<'_>,
    cache: &mut MinimapTextureCache,
) -> Option<MinimapEvent> {
    let available = ui.available_rect_before_wrap();
    if available.width() < 8.0 || available.height() < 8.0 {
        return None;
    }
    let width = widget_width(props.mode).min(available.width());
    let rail_rect =
        egui::Rect::from_min_size(available.left_top(), egui::vec2(width, available.height()));
    let painter = ui.painter_at(rail_rect);
    painter.rect_filled(rail_rect, 0.0, BG_SURFACE);
    painter.vline(
        rail_rect.left(),
        rail_rect.y_range(),
        egui::Stroke::new(1.0, COLOR_RAIL_BORDER),
    );

    let mut event = None;
    let mut track_top = rail_rect.top();
    if props.load_state == MinimapLoadState::Loading {
        let header_h = 18.0f32.min(rail_rect.height());
        let header_rect = egui::Rect::from_min_size(
            rail_rect.left_top(),
            egui::vec2(rail_rect.width(), header_h),
        );
        if paint_loading_slot(ui, header_rect) {
            event = Some(MinimapEvent::Cancel);
        }
        track_top = header_rect.bottom();
    }

    let track_rect = egui::Rect::from_min_max(
        egui::pos2(rail_rect.left() + OUTER_PAD_X, track_top + 2.0),
        egui::pos2(rail_rect.right() - OUTER_PAD_X, rail_rect.bottom() - 2.0),
    );

    let Some(data) = props.data else {
        ui.advance_cursor_after_rect(rail_rect);
        return event;
    };
    if data.total_rows == 0 || data.bars.is_empty() || track_rect.height() < 4.0 {
        ui.advance_cursor_after_rect(rail_rect);
        return event;
    }

    cache.sync(ui, data);
    let track_event = paint_minimap_content(ui, &painter, track_rect, props, data, cache);
    ui.advance_cursor_after_rect(rail_rect);
    event.or(track_event)
}

fn paint_minimap_content(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    track_rect: egui::Rect,
    props: &MinimapProps<'_>,
    data: &MinimapData,
    cache: &MinimapTextureCache,
) -> Option<MinimapEvent> {
    let content_h = minimap_content_height(data.total_rows, track_rect.height());
    let content_rect = egui::Rect::from_min_size(
        track_rect.left_top(),
        egui::vec2(track_rect.width(), content_h),
    );

    let bar_rects = split_bar_rects(content_rect, data.bars.len());
    if data.bars.len() == 2 {
        let divider_x = f32::midpoint(bar_rects[0].right(), bar_rects[1].left());
        painter.vline(
            divider_x,
            content_rect.y_range(),
            egui::Stroke::new(1.0, COLOR_RAIL_BORDER),
        );
    }

    let response = ui.interact(
        content_rect,
        ui.make_persistent_id("minimap-track"),
        egui::Sense::click_and_drag(),
    );
    let hover_pos = response.hover_pos();
    let click_pos = response.interact_pointer_pos();
    let clicked = response.clicked();
    let decidedly_dragging = response.dragged()
        && ui
            .ctx()
            .input(|input| input.pointer.is_decidedly_dragging());

    let mut hovered_hunk: Option<(usize, &MinimapHunk)> = None;
    let mut clicked_hunk: Option<&MinimapHunk> = None;

    for (bar_index, (bar_rect, bar)) in bar_rects.iter().zip(&data.bars).enumerate() {
        let laid = layout_hunk_rects(
            &bar.hunks,
            data.total_rows,
            bar_rect.top(),
            bar_rect.height(),
            MIN_HUNK_HEIGHT,
        );
        if let Some(pos) = hover_pos
            && bar_rect.contains(pos)
            && let Some(found) = hunk_at_y(&laid, &bar.hunks, pos.y)
        {
            hovered_hunk = Some((bar_index, found));
        }
        if clicked
            && !decidedly_dragging
            && let Some(pos) = click_pos
            && bar_rect.contains(pos)
            && let Some(found) = hunk_at_y(&laid, &bar.hunks, pos.y)
        {
            clicked_hunk = Some(found);
        }
        paint_bar(
            painter,
            *bar_rect,
            bar,
            cache.handles.get(bar_index),
            &laid,
            hovered_hunk
                .filter(|(idx, _)| *idx == bar_index)
                .map(|(_, hunk)| hunk.index),
            HunkArrival {
                line: props.active_hunk_line,
                flash: props.hunk_flash,
            },
        );
    }

    paint_viewport_lens(painter, content_rect, props.viewport, props.hunk_flash);

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if let Some((bar_index, hunk)) = hovered_hunk {
        let side_label = if data.bars.len() == 2 {
            if bar_index == 0 {
                "Base · "
            } else {
                "Change · "
            }
        } else {
            ""
        };
        response.on_hover_text(format_hunk_tooltip(side_label, hunk));
    }

    let pointer_action = match (decidedly_dragging, clicked, click_pos) {
        (true, _, Some(pos)) => TrackPointerAction::Dragged(pos),
        (false, true, Some(pos)) => TrackPointerAction::Clicked(pos),
        _ => TrackPointerAction::Idle,
    };
    resolve_track_event(clicked_hunk, pointer_action, content_rect, data.total_rows)
}

#[derive(Clone, Copy)]
enum TrackPointerAction {
    Idle,
    Clicked(egui::Pos2),
    Dragged(egui::Pos2),
}

fn resolve_track_event(
    clicked_hunk: Option<&MinimapHunk>,
    action: TrackPointerAction,
    content_rect: egui::Rect,
    total_rows: usize,
) -> Option<MinimapEvent> {
    if let Some(hunk) = clicked_hunk {
        return Some(MinimapEvent::JumpToHunk {
            line: hunk.target_line,
            row: hunk.target_row,
            nav: hunk.target_nav,
        });
    }
    match action {
        TrackPointerAction::Idle => None,
        TrackPointerAction::Dragged(pos) => Some(MinimapEvent::ScrubFraction(fraction_for_y(
            pos.y,
            content_rect.top(),
            content_rect.height(),
        ))),
        TrackPointerAction::Clicked(pos) => {
            row_for_y(pos.y, content_rect.top(), content_rect.height(), total_rows)
                .map(MinimapEvent::ScrollToRow)
        }
    }
}

fn paint_viewport_lens(
    painter: &egui::Painter,
    content_rect: egui::Rect,
    viewport: Option<MinimapViewport>,
    flash: f32,
) {
    let Some(vp) = viewport else {
        return;
    };
    let Some((lens_top, lens_bottom)) = viewport_band(
        vp.top_frac,
        vp.bottom_frac,
        content_rect.top(),
        content_rect.height(),
    ) else {
        return;
    };
    let lens_rect = egui::Rect::from_min_max(
        egui::pos2(content_rect.left(), lens_top),
        egui::pos2(content_rect.right(), lens_bottom),
    );
    let flash = flash.clamp(0.0, 1.0);
    let fill = if flash <= 0.0 {
        color_viewport_fill()
    } else {
        egui::Color32::from_rgba_unmultiplied(
            255,
            255,
            255,
            crate::ui::kit::clamped_u8(20.0 + flash * 46.0),
        )
    };
    let stroke = if flash <= 0.0 {
        color_viewport_stroke()
    } else {
        egui::Color32::from_rgba_unmultiplied(
            255,
            244,
            214,
            crate::ui::kit::clamped_u8(62.0 + flash * 150.0),
        )
    };
    painter.rect_filled(lens_rect, 2.0, fill);
    painter.rect_stroke(
        lens_rect,
        2.0,
        egui::Stroke::new(1.0 + flash, stroke),
        egui::StrokeKind::Inside,
    );
}

fn split_bar_rects(content_rect: egui::Rect, bar_count: usize) -> Vec<egui::Rect> {
    if bar_count <= 1 {
        return vec![content_rect];
    }
    let gap = SPLIT_BAR_GAP.min((content_rect.width() - 4.0).max(0.0));
    let each_w = ((content_rect.width() - gap) * 0.5).max(1.0);
    let left = egui::Rect::from_min_size(
        content_rect.left_top(),
        egui::vec2(each_w, content_rect.height()),
    );
    let right = egui::Rect::from_min_size(
        egui::pos2(left.right() + gap, content_rect.top()),
        egui::vec2(
            (content_rect.right() - (left.right() + gap)).max(1.0),
            content_rect.height(),
        ),
    );
    vec![left, right]
}

fn hunk_at_y<'a>(
    laid: &[LaidOutHunk],
    hunks: &'a [MinimapHunk],
    y: f32,
) -> Option<&'a MinimapHunk> {
    laid.iter()
        .find(|item| y >= item.top && y <= item.bottom)
        .and_then(|item| hunks.get(item.hunk_index))
}

#[derive(Clone, Copy)]
struct HunkArrival {
    line: u32,
    flash: f32,
}

fn paint_bar(
    painter: &egui::Painter,
    bar_rect: egui::Rect,
    bar: &MinimapBarData,
    texture: Option<&egui::TextureHandle>,
    laid: &[LaidOutHunk],
    hovered_hunk_index: Option<usize>,
    arrival: HunkArrival,
) {
    let stripe_w = if bar.hunks.is_empty() {
        0.0
    } else {
        HUNK_STRIPE_WIDTH.min((bar_rect.width() * 0.35).max(2.0))
    };
    let code_left = if bar.hunks.is_empty() {
        bar_rect.left()
    } else {
        (bar_rect.left() + stripe_w + HUNK_STRIPE_GAP).min(bar_rect.right())
    };
    let code_rect = egui::Rect::from_min_max(
        egui::pos2(code_left, bar_rect.top()),
        bar_rect.right_bottom(),
    );

    if let Some(tex) = texture
        && code_rect.width() >= 1.0
        && code_rect.height() >= 1.0
    {
        painter.image(
            tex.id(),
            code_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }

    for item in laid {
        let Some(hunk) = bar.hunks.get(item.hunk_index) else {
            continue;
        };
        let hunk_rect = egui::Rect::from_min_max(
            egui::pos2(bar_rect.left(), item.top),
            egui::pos2(bar_rect.right(), item.bottom),
        );
        let stripe_rect = egui::Rect::from_min_max(
            egui::pos2(bar_rect.left(), item.top),
            egui::pos2(bar_rect.left() + stripe_w, item.bottom),
        );
        let state = if hovered_hunk_index == Some(hunk.index) {
            HunkVisualState::Hovered
        } else if arrival.flash > 0.01 && arrival.line > 0 && arrival.line == hunk.target_line {
            HunkVisualState::Arrived(arrival.flash)
        } else {
            HunkVisualState::Normal
        };
        match unified_margin_deletion(hunk) {
            Some(MarginDeletion::Pure { removed }) => {
                let chip_rect = paint_deletion_chip(painter, hunk_rect, removed, state);
                paint_hunk_emphasis(painter, chip_rect, chip_rect, state);
            }
            Some(MarginDeletion::Replacement { removed }) => {
                paint_hunk_band(painter, hunk_rect, stripe_rect, hunk.kind, state);
                let slot = deletion_chip_slot(hunk_rect);
                paint_deletion_chip(painter, slot, removed, state);
            }
            None => paint_hunk_band(painter, hunk_rect, stripe_rect, hunk.kind, state),
        }
    }
}

/// Unified deletion drawn as a `−N` gutter chip rather than as removed rows.
#[derive(Clone, Copy)]
enum MarginDeletion {
    /// Chip on the first added row. The band below it is those additions.
    Replacement { removed: usize },
    /// No added rows. The chip is the whole mark, on the review line that follows the gap.
    Pure { removed: usize },
}

fn unified_margin_deletion(hunk: &MinimapHunk) -> Option<MarginDeletion> {
    match hunk.kind {
        HunkColorKind::Modified { removed, .. } if removed > 0 => {
            Some(MarginDeletion::Replacement { removed })
        }
        HunkColorKind::Delete if hunk.row_span == 0 && hunk.removed_lines > 0 => {
            Some(MarginDeletion::Pure {
                removed: hunk.removed_lines,
            })
        }
        HunkColorKind::Add
        | HunkColorKind::Delete
        | HunkColorKind::Context
        | HunkColorKind::Modified { .. } => None,
    }
}

fn deletion_chip_slot(hunk_rect: egui::Rect) -> egui::Rect {
    let height = hunk_rect.height().min(DELETION_CHIP_MAX_HEIGHT);
    egui::Rect::from_min_size(hunk_rect.left_top(), egui::vec2(hunk_rect.width(), height))
}

fn paint_deletion_chip(
    painter: &egui::Painter,
    slot: egui::Rect,
    count: usize,
    state: HunkVisualState,
) -> egui::Rect {
    let font_size = (slot.height() - 2.0).clamp(6.0, 8.0);
    let galley = painter.layout(
        format!("\u{2212}{count}"),
        egui::FontId::monospace(font_size),
        COLOR_DELETION_CHIP_TEXT,
        slot.width(),
    );
    let chip_w = (galley.rect.width() + 6.0).min(slot.width());
    let chip = egui::Rect::from_min_size(slot.left_top(), egui::vec2(chip_w, slot.height()));
    let bg = if matches!(state, HunkVisualState::Hovered) {
        COLOR_DELETION_CHIP_HOVER
    } else {
        COLOR_DELETION_CHIP
    };
    painter.rect_filled(chip, 3.0, bg);
    let text_pos = egui::pos2(
        chip.left() + 3.0,
        chip.center().y - galley.rect.height() * 0.5,
    );
    painter
        .with_clip_rect(chip)
        .galley(text_pos, galley, COLOR_DELETION_CHIP_TEXT);
    chip
}

#[derive(Clone, Copy)]
enum HunkVisualState {
    Normal,
    Arrived(f32),
    Hovered,
}

fn paint_hunk_band(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    stripe_rect: egui::Rect,
    kind: HunkColorKind,
    state: HunkVisualState,
) {
    let highlighted = matches!(state, HunkVisualState::Hovered);
    match kind {
        HunkColorKind::Add | HunkColorKind::Modified { .. } => {
            let stripe = if highlighted {
                COLOR_ADD_HOVER
            } else {
                COLOR_ADD
            };
            let wash = if highlighted {
                color_add_wash_hover()
            } else {
                color_add_wash()
            };
            painter.rect_filled(full_rect, 1.5, wash);
            painter.rect_filled(stripe_rect, 1.5, stripe);
        }
        HunkColorKind::Delete => {
            let stripe = if highlighted {
                COLOR_DELETE_HOVER
            } else {
                COLOR_DELETE
            };
            let wash = if highlighted {
                color_delete_wash_hover()
            } else {
                color_delete_wash()
            };
            painter.rect_filled(full_rect, 1.5, wash);
            painter.rect_filled(stripe_rect, 1.5, stripe);
        }
        HunkColorKind::Context => {
            let stripe = if highlighted {
                COLOR_CONTEXT_HUNK_HOVER
            } else {
                COLOR_CONTEXT_HUNK
            };
            let wash = if highlighted {
                color_context_wash_hover()
            } else {
                color_context_wash()
            };
            painter.rect_filled(full_rect, 1.5, wash);
            painter.rect_filled(stripe_rect, 1.5, stripe);
        }
    }
    paint_hunk_emphasis(painter, full_rect, stripe_rect, state);
}

fn paint_hunk_emphasis(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    stripe_rect: egui::Rect,
    state: HunkVisualState,
) {
    match state {
        HunkVisualState::Hovered => {
            painter.rect_stroke(
                full_rect,
                1.5,
                egui::Stroke::new(1.0, color_active_stroke()),
                egui::StrokeKind::Inside,
            );
        }
        HunkVisualState::Arrived(level) => {
            paint_hunk_arrival(painter, full_rect, stripe_rect, level);
        }
        HunkVisualState::Normal => {}
    }
}

fn paint_hunk_arrival(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    stripe_rect: egui::Rect,
    level: f32,
) {
    let level = level.clamp(0.0, 1.0);
    if level <= 0.0 {
        return;
    }
    let wash_a = crate::ui::kit::clamped_u8(level * 110.0);
    painter.rect_filled(
        full_rect,
        1.5,
        egui::Color32::from_rgba_unmultiplied(255, 236, 186, wash_a),
    );
    let stripe_a = crate::ui::kit::clamped_u8(level * 170.0);
    painter.rect_filled(
        stripe_rect,
        1.5,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, stripe_a),
    );
    let stroke_a = crate::ui::kit::clamped_u8(level * 230.0);
    painter.rect_stroke(
        full_rect,
        1.5,
        egui::Stroke::new(
            1.0 + level,
            egui::Color32::from_rgba_unmultiplied(255, 244, 210, stroke_a),
        ),
        egui::StrokeKind::Inside,
    );
}

fn paint_loading_slot(ui: &mut egui::Ui, rect: egui::Rect) -> bool {
    let mut cancelled = false;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("minimap-loading")
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    child.add_space(3.0);
    crate::ui::progress::paint_spinner(&mut child, 10.0);
    let cancel_size = egui::vec2(14.0, 14.0);
    let (btn_rect, btn_resp) = child.allocate_exact_size(cancel_size, egui::Sense::click());
    let btn_resp = btn_resp
        .on_hover_text("Cancel mini-map generation")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if child.is_rect_visible(btn_rect) {
        let color = if btn_resp.hovered() {
            child.visuals().strong_text_color()
        } else {
            child.visuals().weak_text_color()
        };
        let (glyph, mut font) =
            crate::ui::kit::phosphor_icon("x").unwrap_or(('×', egui::FontId::proportional(11.0)));
        font.size = 11.0;
        child.painter().text(
            btn_rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph.to_string(),
            font,
            color,
        );
    }
    if btn_resp.clicked() {
        cancelled = true;
    }
    cancelled
}

fn format_hunk_tooltip(side_prefix: &str, hunk: &MinimapHunk) -> String {
    let ordinal = hunk.index + 1;
    let total = hunk.total_hunks;
    let delta = match hunk.kind {
        HunkColorKind::Add => format!("+{}", hunk.added_lines),
        HunkColorKind::Delete => format!("\u{2212}{}", hunk.removed_lines),
        HunkColorKind::Modified { added, removed } => format!("+{added} \u{2212}{removed}"),
        HunkColorKind::Context => "context".to_owned(),
    };
    format!(
        "{side_prefix}Hunk {ordinal} / {total} · {delta} · line {}",
        hunk.display_line
    )
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::diff::DiffLayout;
    use crate::diff::parse_unified;

    use super::MinimapEvent;
    use super::MinimapLoadState;
    use super::MinimapMode;
    use super::MinimapProps;
    use super::MinimapTextureCache;
    use super::MinimapViewport;
    use super::OUTER_PAD_X;
    use super::SPLIT_BAR_GAP;
    use super::SPLIT_BAR_WIDTH;
    use super::show;
    use super::widget_width;
    use crate::ui::minimap::model::MIN_HUNK_HEIGHT;
    use crate::ui::minimap::model::MinimapInput;
    use crate::ui::minimap::model::build_minimap;
    use crate::ui::minimap::model::layout_hunk_rects;
    use crate::ui::minimap::model::minimap_content_height;

    fn click_events(pos: egui::Pos2) -> Vec<egui::Event> {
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

    fn run_click(
        props: &MinimapProps<'_>,
        screen: egui::Rect,
        pos: egui::Pos2,
    ) -> Option<MinimapEvent> {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        let mut cache = MinimapTextureCache::default();
        // Frame 0 registers layout; frame 1 delivers the click.
        let out0 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.1),
                ..Default::default()
            },
            |ui| {
                let _ = show(ui, props, &mut cache);
            },
        );
        out0.drop_without_applying_deltas();

        let mut emitted = None;
        let out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.2),
                events: click_events(pos),
                ..Default::default()
            },
            |ui| {
                emitted = show(ui, props, &mut cache);
            },
        );
        out1.drop_without_applying_deltas();
        emitted
    }

    #[test]
    fn clicking_tiny_hunk_in_large_unified_diff_jumps_to_that_hunk() {
        let mut diff = String::from("@@ -1,1200 +1,1201 @@\n");
        for i in 0..600 {
            let _ = writeln!(diff, " line {i}");
        }
        diff.push_str("+let marker = 42;\n");
        for i in 600..1200 {
            let _ = writeln!(diff, " line {i}");
        }
        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            1,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Unified,
                new_side: None,
                old_side: None,
            },
            &cancel,
        )
        .expect("builds");
        let hunk = &data.bars[0].hunks[0];
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(widget_width(MinimapMode::Single), 600.0),
        );
        let content_h = minimap_content_height(data.total_rows, 600.0 - 4.0);
        let laid = layout_hunk_rects(
            &data.bars[0].hunks,
            data.total_rows,
            2.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        assert!(laid[0].height() >= MIN_HUNK_HEIGHT - 0.01);
        let click_pos = egui::pos2(
            screen.center().x,
            f32::midpoint(laid[0].top, laid[0].bottom),
        );

        let props = MinimapProps {
            mode: MinimapMode::Single,
            data: Some(&data),
            load_state: MinimapLoadState::Idle,
            viewport: Some(MinimapViewport {
                top_frac: 0.0,
                bottom_frac: 0.03,
            }),
            active_hunk_line: 0,
            hunk_flash: 0.0,
        };
        let event = run_click(&props, screen, click_pos);
        assert_eq!(
            event,
            Some(MinimapEvent::JumpToHunk {
                line: hunk.target_line,
                row: hunk.target_row,
                nav: hunk.target_nav,
            })
        );
    }

    #[test]
    fn clicking_left_delete_or_right_add_bar_in_split_mode_jumps_to_respective_hunk() {
        let mut diff = String::from("@@ -1,40 +1,40 @@\n");
        for i in 0..8 {
            let _ = writeln!(diff, " head {i}");
        }
        diff.push_str("-deleted_a\n-deleted_b\n");
        for i in 0..20 {
            let _ = writeln!(diff, " mid {i}");
        }
        diff.push_str("+added_a\n+added_b\n");
        for i in 0..10 {
            let _ = writeln!(diff, " tail {i}");
        }
        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            2,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Split,
                new_side: None,
                old_side: None,
            },
            &cancel,
        )
        .expect("builds");
        let left_hunk = &data.bars[0].hunks[0];
        let right_hunk = &data.bars[1].hunks[0];

        let width = widget_width(MinimapMode::Split);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0));
        let content_h = minimap_content_height(data.total_rows, 400.0 - 4.0);
        let left_laid = layout_hunk_rects(
            &data.bars[0].hunks,
            data.total_rows,
            2.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        let right_laid = layout_hunk_rects(
            &data.bars[1].hunks,
            data.total_rows,
            2.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );

        let props = MinimapProps {
            mode: MinimapMode::Split,
            data: Some(&data),
            load_state: MinimapLoadState::Idle,
            viewport: None,
            active_hunk_line: 0,
            hunk_flash: 0.0,
        };

        let left_x = OUTER_PAD_X + SPLIT_BAR_WIDTH * 0.5;
        let left_click = egui::pos2(left_x, f32::midpoint(left_laid[0].top, left_laid[0].bottom));
        assert_eq!(
            run_click(&props, screen, left_click),
            Some(MinimapEvent::JumpToHunk {
                line: left_hunk.target_line,
                row: left_hunk.target_row,
                nav: left_hunk.target_nav,
            })
        );

        let right_x = OUTER_PAD_X + SPLIT_BAR_WIDTH + SPLIT_BAR_GAP + SPLIT_BAR_WIDTH * 0.5;
        let right_click = egui::pos2(
            right_x,
            f32::midpoint(right_laid[0].top, right_laid[0].bottom),
        );
        assert_eq!(
            run_click(&props, screen, right_click),
            Some(MinimapEvent::JumpToHunk {
                line: right_hunk.target_line,
                row: right_hunk.target_row,
                nav: right_hunk.target_nav,
            })
        );
    }

    #[test]
    fn clicking_outside_hunk_emits_scroll_to_row() {
        let mut diff = String::from("@@ -1,100 +1,101 @@\n");
        diff.push_str("+first_line_change\n");
        for i in 0..100 {
            let _ = writeln!(diff, " line {i}");
        }
        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            3,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Unified,
                new_side: None,
                old_side: None,
            },
            &cancel,
        )
        .expect("builds");
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(widget_width(MinimapMode::Single), 500.0),
        );
        let props = MinimapProps {
            mode: MinimapMode::Single,
            data: Some(&data),
            load_state: MinimapLoadState::Idle,
            viewport: None,
            active_hunk_line: 0,
            hunk_flash: 0.0,
        };
        let content_h = minimap_content_height(data.total_rows, 500.0 - 4.0);
        let click_pos = egui::pos2(screen.center().x, 2.0 + content_h * 0.8);
        let event = run_click(&props, screen, click_pos);
        assert!(
            matches!(event, Some(MinimapEvent::ScrollToRow(row)) if row > 70),
            "expected ScrollToRow near bottom, got {event:?}"
        );
    }

    #[test]
    fn loading_state_renders_and_supports_cancel() {
        let width = widget_width(MinimapMode::Single);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 300.0));
        let props = MinimapProps {
            mode: MinimapMode::Single,
            data: None,
            load_state: MinimapLoadState::Loading,
            viewport: None,
            active_hunk_line: 0,
            hunk_flash: 0.0,
        };
        // Cancel icon sits immediately to the right of the 10px spinner inside the 18px top slot.
        let event = run_click(&props, screen, egui::pos2(24.0, 9.0));
        assert_eq!(event, Some(MinimapEvent::Cancel));
    }
}
