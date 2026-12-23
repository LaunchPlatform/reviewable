//! Mini-map widget: renders one bar (unified/file) or two bars (split) with clickable hunks.

use super::model::HunkColorKind;
use super::model::LaidOutHunk;
use super::model::MIN_HUNK_HEIGHT;
use super::model::MinimapBarData;
use super::model::MinimapData;
use super::model::MinimapHunk;
use super::model::MinimapMode;
use super::model::fraction_for_y;
use super::model::layout_hunk_rects;
use super::model::layout_split_bars;
use super::model::minimap_content_height;
use super::model::rail_border;
use super::model::rail_ground;
use super::model::row_for_y;
use super::model::viewport_band;
use super::track::Track;
use crate::ui::appearance::Shade;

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

/// Colors for comment markers, hunk stripes and hover/active overlays.
const COLOR_COMMENT: egui::Color32 = egui::Color32::from_rgb(255, 193, 66);
const COLOR_COMMENT_HOVER: egui::Color32 = egui::Color32::from_rgb(255, 222, 143);
const COLOR_AGENT: egui::Color32 = egui::Color32::from_rgb(174, 137, 255);
const COLOR_AGENT_HOVER: egui::Color32 = egui::Color32::from_rgb(212, 191, 255);
const COLOR_ADD: egui::Color32 = egui::Color32::from_rgb(56, 186, 98);
const COLOR_ADD_HOVER: egui::Color32 = egui::Color32::from_rgb(92, 226, 134);
const COLOR_DELETE: egui::Color32 = egui::Color32::from_rgb(224, 78, 86);
const COLOR_DELETE_HOVER: egui::Color32 = egui::Color32::from_rgb(252, 118, 124);
const COLOR_CONTEXT_HUNK: egui::Color32 = egui::Color32::from_rgb(104, 134, 186);
const COLOR_CONTEXT_HUNK_HOVER: egui::Color32 = egui::Color32::from_rgb(144, 178, 232);
#[cfg(feature = "storybook")]
pub(in crate::ui) const SWATCHES: [(&str, egui::Color32); 10] = [
    ("Review comment", COLOR_COMMENT),
    ("Review hover", COLOR_COMMENT_HOVER),
    ("AI annotation", COLOR_AGENT),
    ("AI hover", COLOR_AGENT_HOVER),
    ("Addition", COLOR_ADD),
    ("Addition hover", COLOR_ADD_HOVER),
    ("Deletion", COLOR_DELETE),
    ("Deletion hover", COLOR_DELETE_HOVER),
    ("Context hunk", COLOR_CONTEXT_HUNK),
    ("Hunk hover", COLOR_CONTEXT_HUNK_HOVER),
];

/// Corner radius of a hunk band. The deletion mark uses the same radius.
const HUNK_CORNER_RADIUS: f32 = 1.5;
/// Glanceable unified deletion mark, drawn beside the green bar rather than on it.
const DELETION_SQUARE: f32 = 4.0;
/// Gap so the square sits outside the green bar.
const DELETION_SQUARE_GAP: f32 = 1.0;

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

fn color_active_stroke() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 185)
}

/// Total rail width in points for a resting `mode`.
pub(in crate::ui) fn widget_width(mode: MinimapMode) -> f32 {
    rail_width(mode.resting_reveal())
}

/// Rail width while the split bars are opening or closing.
///
/// `0.0` is the single bar. `1.0` is the resting pair. Above `1.0` the base
/// bar borrows a little of the change bar, matching the code panes.
pub(in crate::ui) fn rail_width(reveal: f32) -> f32 {
    let columns = bar_columns(reveal);
    OUTER_PAD_X * 2.0 + columns.left + columns.gap + columns.right
}

struct BarColumns {
    left: f32,
    gap: f32,
    right: f32,
}

/// Base bar, gap, and change bar inside the rail.
///
/// A closed reveal gives the whole track to the change bar. Opening grows the
/// base bar and the gap, and narrows the change bar to its split width.
fn bar_columns(reveal: f32) -> BarColumns {
    let reveal = if reveal.is_finite() {
        reveal.max(0.0)
    } else {
        0.0
    };
    if reveal <= f32::EPSILON {
        return BarColumns {
            left: 0.0,
            gap: 0.0,
            right: SINGLE_BAR_WIDTH,
        };
    }
    if reveal <= 1.0 {
        return BarColumns {
            left: SPLIT_BAR_WIDTH * reveal,
            gap: SPLIT_BAR_GAP * reveal,
            right: SINGLE_BAR_WIDTH + (SPLIT_BAR_WIDTH - SINGLE_BAR_WIDTH) * reveal,
        };
    }
    let extra = SPLIT_BAR_WIDTH * (reveal - 1.0);
    let min_right = 12.0_f32.min(SPLIT_BAR_WIDTH);
    let room = (SPLIT_BAR_WIDTH - min_right).max(0.0);
    let grow = extra.min(room);
    BarColumns {
        left: SPLIT_BAR_WIDTH + grow,
        gap: SPLIT_BAR_GAP,
        right: SPLIT_BAR_WIDTH - grow,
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
    /// Number of comment slots before the top and bottom edges, including partial slots.
    pub(in crate::ui) comment_extent: [f32; 2],
    pub(in crate::ui) top_frac: f32,
    pub(in crate::ui) bottom_frac: f32,
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct MinimapProps<'a> {
    pub(in crate::ui) marks: Option<&'a crate::ui::marks::Hunks>,
    pub(in crate::ui) comments: &'a [crate::ui::viewer::ReviewAnchor],
    /// `0.0` is one bar. `1.0` is the resting split pair. The open curve may pass `1.0`.
    pub(in crate::ui) reveal: f32,
    pub(in crate::ui) data: Option<&'a MinimapData>,
    pub(in crate::ui) unified_to_split: Option<&'a [usize]>,
    pub(in crate::ui) alternate: Option<&'a MinimapData>,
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
        index: usize,
        line: u32,
        row: u32,
        nav: Option<u32>,
    },
    /// Center the inline thread, even when several share its code row.
    JumpToComment { row: u32, key: u64 },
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
    handles: [Vec<egui::TextureHandle>; 2],
}

impl std::fmt::Debug for MinimapTextureCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MinimapTextureCache")
            .field("revision", &self.revision)
            .field(
                "textures",
                &self.handles.iter().map(Vec::len).sum::<usize>(),
            )
            .finish()
    }
}

impl MinimapTextureCache {
    fn sync(&mut self, ui: &egui::Ui, data: &MinimapData) {
        if self.revision != Some(data.revision) {
            self.handles = Default::default();
            self.revision = Some(data.revision);
        }
        let handles = &mut self.handles[usize::from(data.mode == MinimapMode::Split)];
        if handles.len() == data.bars.len() {
            return;
        }
        handles.clear();
        let options = egui::TextureOptions {
            magnification: egui::TextureFilter::Linear,
            minification: egui::TextureFilter::Linear,
            wrap_mode: egui::TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        };
        let base_id = ui.make_persistent_id(("minimap-tex", data.revision));
        for (index, bar) in data.bars.iter().enumerate() {
            let name = format!("minimap-{base_id:?}-{index}");
            let handle = ui
                .ctx()
                .load_texture(name, std::sync::Arc::clone(&bar.image), options);
            handles.push(handle);
        }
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
    let width = rail_width(props.reveal).min(available.width());
    let rail_rect =
        egui::Rect::from_min_size(available.left_top(), egui::vec2(width, available.height()));
    let shade = Shade::current(ui);
    let painter = ui.painter_at(rail_rect);
    painter.rect_filled(rail_rect, 0.0, rail_ground(shade));
    painter.vline(
        rail_rect.left(),
        rail_rect.y_range(),
        egui::Stroke::new(1.0, rail_border(shade)),
    );

    let mut event = None;
    let track_top = rail_rect.top();
    let loading = props.load_state == MinimapLoadState::Loading;
    let header = egui::Rect::from_min_size(
        rail_rect.left_top(),
        egui::vec2(rail_rect.width(), rail_rect.height().min(18.)),
    );
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(rail_rect.left() + OUTER_PAD_X, track_top + 2.0),
        egui::pos2(rail_rect.right() - OUTER_PAD_X, rail_rect.bottom() - 2.0),
    );

    if loading && props.data.is_none() && paint_loading_slot(ui, header) {
        event = Some(MinimapEvent::Cancel);
    }
    let Some(data) = props.data else {
        ui.advance_cursor_after_rect(rail_rect);
        return event;
    };
    if data.total_rows == 0 || data.bars.is_empty() || track_rect.height() < 4.0 {
        ui.advance_cursor_after_rect(rail_rect);
        return event;
    }

    cache.sync(ui, data);
    if let Some(other) = props.alternate {
        cache.sync(ui, other);
    }
    let track_event = paint_minimap_content(ui, &painter, track_rect, props, data, cache);
    ui.advance_cursor_after_rect(rail_rect);
    if loading && paint_loading_slot(ui, header) {
        return Some(MinimapEvent::Cancel);
    }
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
    // Keep the two endpoint images in the same moving rectangle. In
    // particular, removed rows only occupy vertical space in Split.
    let unified = props
        .alternate
        .filter(|map| map.mode == MinimapMode::Single && props.reveal < 1.);
    let mix = if unified.is_some() {
        props.reveal.clamp(0., 1.)
    } else {
        1.
    };
    let height = |map: &MinimapData| minimap_content_height(map.total_rows, track_rect.height());
    let content_h = egui::lerp(height(unified.unwrap_or(data))..=height(data), mix);
    let track = Track::new(track_rect, content_h, data.total_rows, props.comments);
    let content_rect = track.full;
    let response = ui.interact(
        content_rect,
        ui.make_persistent_id("minimap-track"),
        egui::Sense::click_and_drag(),
    );
    let click_pos = response.interact_pointer_pos();
    let clicked = response.clicked();
    let decidedly_dragging = response.dragged()
        && ui
            .ctx()
            .input(|input| input.pointer.is_decidedly_dragging());
    let shade = Shade::current(ui);
    let mut hits = BarHits {
        border: rail_border(shade),
        hover: response.hover_pos(),
        click: click_pos.filter(|_| clicked && !decidedly_dragging),
        ..BarHits::default()
    };
    if let Some(single) = unified {
        hits.paint(painter, track, props, single, cache, 1. - mix);
    }
    hits.paint(painter, track, props, data, cache, mix);

    let viewport = props.viewport.map(|vp| MinimapViewport {
        top_frac: track.fraction(vp.top_frac, vp.comment_extent[0]),
        bottom_frac: track.fraction(vp.bottom_frac, vp.comment_extent[1]),
        ..vp
    });
    paint_viewport_lens(painter, content_rect, viewport, props.hunk_flash, shade);

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if let Some(anchor) = paint_comments(
        painter,
        track,
        props.reveal,
        data.bars.len(),
        hits.click.or(hits.hover),
    ) {
        response.on_hover_text(if crate::ui::context::is_note(anchor.key) {
            "Jump to AI annotation"
        } else {
            "Jump to review comment"
        });
        if clicked && !decidedly_dragging {
            return Some(MinimapEvent::JumpToComment {
                row: u32::try_from(anchor.rows_before.max(1)).ok()?,
                key: anchor.key,
            });
        }
    } else if let Some((side, hunk)) = hits.hovered {
        let mut tip = format_hunk_tooltip(side, hunk);
        if let Some(r) = props.marks.and_then(|m| m.get(hunk.index)) {
            tip.push_str(" · ");
            tip.push_str(r.label());
        }
        response.on_hover_text(tip);
    }
    let pointer_action = match (
        decidedly_dragging,
        clicked,
        click_pos.map(|pos| track.code_pos(pos)),
    ) {
        (true, _, Some(pos)) => TrackPointerAction::Dragged(pos),
        (false, true, Some(pos)) => TrackPointerAction::Clicked(pos),
        _ => TrackPointerAction::Idle,
    };
    if mix < 0.5
        && let Some(rows) = props.unified_to_split.filter(|rows| !rows.is_empty())
    {
        let event = resolve_track_event(hits.clicked, pointer_action, track.code, rows.len())?;
        return Some(split_event(event, rows, data.total_rows));
    }
    resolve_track_event(hits.clicked, pointer_action, track.code, data.total_rows)
}

fn paint_comments<'a>(
    painter: &egui::Painter,
    track: Track<'a>,
    reveal: f32,
    bar_count: usize,
    hit_pos: Option<egui::Pos2>,
) -> Option<&'a crate::ui::viewer::ReviewAnchor> {
    use crate::ui::viewer::BlockSpan;

    let mut slots = track.slots().peekable();
    slots.peek()?;
    let bars = bar_rects(track.full, reveal, bar_count);
    let mut hit = None;
    for (anchor, slot) in slots {
        let rect = match anchor.span {
            BlockSpan::Full => slot,
            BlockSpan::Pane(side) => {
                let Some(bar) = bars.get(usize::from(side)) else {
                    continue;
                };
                slot.intersect(*bar)
            }
        };
        if rect.width() < 1. {
            continue;
        }
        let hovered = hit_pos.is_some_and(|pos| rect.contains(pos));
        if hovered {
            hit = Some(anchor);
        }
        let inset = (rect.height() * 0.15).min(1.);
        let card = rect.shrink(inset.min(rect.width() * 0.2));
        let agent = crate::ui::context::is_note(anchor.key);
        let color = match (agent, hovered) {
            (true, false) => COLOR_AGENT,
            (true, true) => COLOR_AGENT_HOVER,
            (false, false) => COLOR_COMMENT,
            (false, true) => COLOR_COMMENT_HOVER,
        };
        painter.rect_filled(card, 2., color);
        if card.height() >= 5. && card.width() >= 14. {
            let ink = egui::Stroke::new(
                1.,
                if agent {
                    egui::Color32::from_rgb(49, 22, 99)
                } else {
                    egui::Color32::from_rgb(99, 59, 10)
                },
            );
            for (dy, width) in [(-1.5, 0.8), (1.5, 0.55)] {
                painter.hline(
                    card.left() + 3. ..=card.left() + card.width() * width,
                    card.center().y + dy,
                    ink,
                );
            }
        }
    }
    hit
}

// When the unified layer dominates, map its pointer back to painted rows.
fn split_event(event: MinimapEvent, rows: &[usize], count: usize) -> MinimapEvent {
    match event {
        MinimapEvent::ScrollToRow(row) => {
            let i = crate::idx(row.saturating_sub(1)).min(rows.len() - 1);
            MinimapEvent::ScrollToRow(u32::try_from(rows[i] + 1).unwrap_or(u32::MAX))
        }
        MinimapEvent::ScrubFraction(f) if f < 1. => {
            let exact = f * crate::count_f32(rows.len());
            let row = rows
                .get(crate::ui::kit::clamped_usize(exact))
                .copied()
                .unwrap_or(count);
            MinimapEvent::ScrubFraction(
                ((crate::count_f32(row) + exact.fract()) / crate::count_f32(count)).min(1.),
            )
        }
        other => other,
    }
}

#[derive(Default)]
struct BarHits<'a> {
    border: egui::Color32,
    hover: Option<egui::Pos2>,
    click: Option<egui::Pos2>,
    hovered: Option<(&'static str, &'a MinimapHunk)>,
    clicked: Option<&'a MinimapHunk>,
}

impl<'a> BarHits<'a> {
    fn paint(
        &mut self,
        painter: &egui::Painter,
        track: Track<'_>,
        props: &MinimapProps<'a>,
        data: &'a MinimapData,
        cache: &MinimapTextureCache,
        opacity: f32,
    ) {
        if opacity <= 0. {
            return;
        }
        let mut painter = painter.clone();
        painter.multiply_opacity(opacity);
        let content = track.full;
        let rects = bar_rects(content, props.reveal, data.bars.len());
        if rects.len() == 2 && rects[0].width() > 0.5 {
            let x = f32::midpoint(rects[0].right(), rects[1].left());
            painter.vline(x, content.y_range(), egui::Stroke::new(1., self.border));
        }
        let laid = laid_bar_rects(data, track.code);
        let split = data.mode == MinimapMode::Split;
        let handles = &cache.handles[usize::from(split)];
        let arrival = HunkArrival {
            marks: props.marks,
            line: props.active_hunk_line,
            flash: props.hunk_flash,
        };
        for (i, ((rect, bar), bands)) in rects.iter().zip(&data.bars).zip(laid).enumerate() {
            if rect.width() < 1. {
                continue;
            }
            let bands = track.bands(bands, &bar.hunks);
            let hit = |pos: egui::Pos2| {
                if rect.contains(pos) && (opacity >= 0.5 || (split && i == 0)) {
                    hunk_at_y(&bands, &bar.hunks, pos.y)
                } else {
                    None
                }
            };
            let hover = self.hover.and_then(hit);
            if let Some(hunk) = hover {
                let label = if !split {
                    ""
                } else if i == 0 {
                    "Base · "
                } else {
                    "Change · "
                };
                self.hovered = Some((label, hunk));
            }
            if let Some(hunk) = self.click.and_then(hit) {
                self.clicked = if data.mode == MinimapMode::Single
                    && props.data.is_some_and(|d| d.mode == MinimapMode::Split)
                {
                    props.data.and_then(|map| {
                        map.bars.iter().find_map(|b| {
                            let j = b
                                .hunks
                                .binary_search_by_key(&hunk.index, |h| h.index)
                                .ok()?;
                            b.hunks.get(j)
                        })
                    })
                } else {
                    Some(hunk)
                };
            }
            paint_bar(
                &painter,
                *rect,
                bar,
                handles.get(i).map(|tex| (tex, track)),
                &bands,
                hover.map(|h| h.index),
                arrival,
            );
        }
    }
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
            index: hunk.index,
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
    shade: Shade,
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
    let (ink, highlight) = match shade {
        Shade::Dark => (
            egui::Color32::WHITE,
            egui::Color32::from_rgba_unmultiplied(255, 244, 214, 212),
        ),
        Shade::Light => (
            egui::Color32::BLACK,
            egui::Color32::from_rgba_unmultiplied(102, 61, 0, 212),
        ),
    };
    let fill = ink
        .gamma_multiply_u8(36)
        .lerp_to_gamma(ink.gamma_multiply_u8(66), flash);
    let stroke = ink.gamma_multiply_u8(100).lerp_to_gamma(highlight, flash);
    painter.rect_filled(lens_rect, 2.0, fill);
    painter.rect_stroke(
        lens_rect,
        2.0,
        egui::Stroke::new(1.0 + flash, stroke),
        egui::StrokeKind::Inside,
    );
}

/// One laid-out band list per bar. Split bars share a push so a short edit stays
/// clickable and the two arrival flashes start on the same row.
fn laid_bar_rects(data: &MinimapData, content_rect: egui::Rect) -> Vec<Vec<LaidOutHunk>> {
    if data.mode == MinimapMode::Split && data.bars.len() >= 2 {
        let (left, right) = layout_split_bars(
            &data.bars[0].hunks,
            &data.bars[1].hunks,
            data.total_rows,
            content_rect.top(),
            content_rect.height(),
            MIN_HUNK_HEIGHT,
        );
        return vec![left, right];
    }
    data.bars
        .iter()
        .map(|bar| {
            layout_hunk_rects(
                &bar.hunks,
                data.total_rows,
                content_rect.top(),
                content_rect.height(),
                MIN_HUNK_HEIGHT,
            )
        })
        .collect()
}

fn bar_rects(content_rect: egui::Rect, reveal: f32, bar_count: usize) -> Vec<egui::Rect> {
    let columns = bar_columns(reveal);
    let natural = (columns.left + columns.gap + columns.right).max(1.0);
    let scale = content_rect.width() / natural;
    let left_w = columns.left * scale;
    let gap = columns.gap * scale;
    let right = egui::Rect::from_min_size(
        egui::pos2(content_rect.left() + left_w + gap, content_rect.top()),
        egui::vec2(
            (content_rect.width() - left_w - gap).max(0.0),
            content_rect.height(),
        ),
    );
    if bar_count <= 1 {
        return vec![right];
    }
    let left = egui::Rect::from_min_size(
        content_rect.left_top(),
        egui::vec2(left_w, content_rect.height()),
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
struct HunkArrival<'a> {
    marks: Option<&'a crate::ui::marks::Hunks>,
    line: u32,
    flash: f32,
}

fn paint_bar(
    painter: &egui::Painter,
    bar_rect: egui::Rect,
    bar: &MinimapBarData,
    texture: Option<(&egui::TextureHandle, Track<'_>)>,
    laid: &[LaidOutHunk],
    hovered_hunk_index: Option<usize>,
    arrival: HunkArrival<'_>,
) {
    let painter = &painter.with_clip_rect(bar_rect);
    let gutter = deletion_gutter(&bar.hunks);
    let stripe_w = if bar.hunks.is_empty() {
        0.0
    } else {
        HUNK_STRIPE_WIDTH.min((bar_rect.width() * 0.35).max(2.0))
    };
    let stripe_left = (bar_rect.left() + gutter).min(bar_rect.right());
    let code_left = if bar.hunks.is_empty() {
        bar_rect.left()
    } else {
        (stripe_left + stripe_w + HUNK_STRIPE_GAP).min(bar_rect.right())
    };
    let code_rect = egui::Rect::from_min_max(
        egui::pos2(code_left, bar_rect.top()),
        bar_rect.right_bottom(),
    );

    if let Some((tex, track)) = texture
        && code_rect.width() >= 1.0
        && code_rect.height() >= 1.0
    {
        track.image(painter, code_rect, tex.id());
    }

    let mut previous = None;
    for item in laid {
        let Some(hunk) = bar.hunks.get(item.hunk_index) else {
            continue;
        };
        let band_rect = egui::Rect::from_min_max(
            egui::pos2(stripe_left, item.top),
            egui::pos2(bar_rect.right(), item.bottom),
        );
        let stripe_rect = egui::Rect::from_min_max(
            egui::pos2(stripe_left, item.top),
            egui::pos2(stripe_left + stripe_w, item.bottom),
        );
        let state = if hovered_hunk_index == Some(hunk.index) {
            HunkVisualState::Hovered
        } else if arrival.flash > 0.01 && arrival.line > 0 && arrival.line == hunk.target_line {
            HunkVisualState::Arrived(arrival.flash)
        } else {
            HunkVisualState::Normal
        };
        let painter = &painter.with_clip_rect(egui::Rect::from_x_y_ranges(
            bar_rect.x_range(),
            item.top..=item.bottom,
        ));
        let continuation = previous == Some(item.hunk_index);
        previous = Some(item.hunk_index);
        match unified_margin_deletion(hunk) {
            Some(MarginDeletion::Pure) => {
                let square = paint_deletion_square(painter, stripe_left, item.top, state);
                paint_hunk_emphasis(painter, square, square, state);
            }
            Some(MarginDeletion::Replacement) => {
                paint_hunk_band(painter, band_rect, stripe_rect, hunk.kind, state);
                if !continuation {
                    paint_deletion_square(painter, stripe_left, item.top, state);
                }
            }
            None => paint_hunk_band(painter, band_rect, stripe_rect, hunk.kind, state),
        }
        if let Some(r) = arrival.marks.and_then(|m| m.get(hunk.index)) {
            // The miniature code texture stays dark in both themes.
            let color = r.color(egui::Theme::Dark);
            let x = bar_rect.right() - 4.;
            let rect = egui::Rect::from_min_max(
                egui::pos2(x - 3., item.top),
                egui::pos2(x + 3., item.bottom),
            );
            painter.rect_filled(rect, 1., color);
            if rect.height() >= 13. {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    r.symbol(),
                    egui::FontId::proportional(10.),
                    egui::Color32::BLACK,
                );
            }
        }
    }
}

/// Unified deletion drawn as a square beside the green bar, not as removed rows.
#[derive(Clone, Copy)]
enum MarginDeletion {
    /// Square at the top-left of the added-line bar, outside that bar.
    Replacement,
    /// No added rows. The square sits on the review line that follows the gap.
    Pure,
}

fn unified_margin_deletion(hunk: &MinimapHunk) -> Option<MarginDeletion> {
    match hunk.kind {
        HunkColorKind::Modified { removed, .. } if removed > 0 => Some(MarginDeletion::Replacement),
        HunkColorKind::Delete if hunk.row_span == 0 && hunk.removed_lines > 0 => {
            Some(MarginDeletion::Pure)
        }
        HunkColorKind::Add
        | HunkColorKind::Delete
        | HunkColorKind::Context
        | HunkColorKind::Modified { .. } => None,
    }
}

fn deletion_gutter(hunks: &[MinimapHunk]) -> f32 {
    let needs_mark = hunks
        .iter()
        .any(|hunk| unified_margin_deletion(hunk).is_some());
    if needs_mark {
        DELETION_SQUARE + DELETION_SQUARE_GAP
    } else {
        0.0
    }
}

fn paint_deletion_square(
    painter: &egui::Painter,
    green_left: f32,
    green_top: f32,
    state: HunkVisualState,
) -> egui::Rect {
    let square = egui::Rect::from_min_size(
        egui::pos2(
            green_left - DELETION_SQUARE_GAP - DELETION_SQUARE,
            green_top,
        ),
        egui::vec2(DELETION_SQUARE, DELETION_SQUARE),
    );
    let color = if matches!(state, HunkVisualState::Hovered) {
        COLOR_DELETE_HOVER
    } else {
        COLOR_DELETE
    };
    painter.rect_filled(square, HUNK_CORNER_RADIUS, color);
    square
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
            painter.rect_filled(full_rect, HUNK_CORNER_RADIUS, wash);
            painter.rect_filled(stripe_rect, HUNK_CORNER_RADIUS, stripe);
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
            painter.rect_filled(full_rect, HUNK_CORNER_RADIUS, wash);
            painter.rect_filled(stripe_rect, HUNK_CORNER_RADIUS, stripe);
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
            painter.rect_filled(full_rect, HUNK_CORNER_RADIUS, wash);
            painter.rect_filled(stripe_rect, HUNK_CORNER_RADIUS, stripe);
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
                HUNK_CORNER_RADIUS,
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
        HUNK_CORNER_RADIUS,
        egui::Color32::from_rgba_unmultiplied(255, 236, 186, wash_a),
    );
    let stripe_a = crate::ui::kit::clamped_u8(level * 170.0);
    painter.rect_filled(
        stripe_rect,
        HUNK_CORNER_RADIUS,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, stripe_a),
    );
    let stroke_a = crate::ui::kit::clamped_u8(level * 230.0);
    painter.rect_stroke(
        full_rect,
        HUNK_CORNER_RADIUS,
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
    use super::SINGLE_BAR_WIDTH;
    use super::SPLIT_BAR_GAP;
    use super::SPLIT_BAR_WIDTH;
    use super::bar_columns;
    use super::bar_rects;
    use super::rail_width;
    use super::show;
    use super::widget_width;
    use crate::ui::minimap::model::MIN_HUNK_HEIGHT;
    use crate::ui::minimap::model::MinimapInput;
    use crate::ui::minimap::model::build_minimap;
    use crate::ui::minimap::model::layout_hunk_rects;
    use crate::ui::minimap::model::layout_split_bars;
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
    fn viewport_stays_visible_after_the_flash_fades() {
        fn luminance(color: egui::Color32) -> f32 {
            let rgb = egui::Rgba::from(color);
            0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
        }

        use crate::ui::appearance::Shade;
        let ctx = egui::Context::default();

        let contrast = |shade, flash| {
            let ground = super::rail_ground(shade);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::paint_viewport_lens(
                    ui.painter(),
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(40., 400.)),
                    Some(MinimapViewport {
                        comment_extent: [0.; 2],
                        top_frac: 0.25,
                        bottom_frac: 0.5,
                    }),
                    flash,
                    shade,
                );
            });
            // Composite the lens over an unchanged line, in paint order.
            let mut inside = ground;
            let mut edge = ground;
            for shape in &output.shapes {
                if let egui::Shape::Rect(rect) = &shape.shape
                    && rect.rect.contains(egui::pos2(20., 150.))
                {
                    inside = inside.blend(rect.fill);
                    edge = edge.blend(rect.fill).blend(rect.stroke.color);
                }
            }
            output.drop_without_applying_deltas();
            let ratio = |color| {
                let a = luminance(color) + 0.05;
                let b = luminance(ground) + 0.05;
                a.max(b) / a.min(b)
            };
            (ratio(inside), ratio(edge))
        };

        for shade in [Shade::Dark, Shade::Light] {
            let (fill, outline) = contrast(shade, 0.);
            assert!(
                outline >= 3.,
                "{shade:?} idle outline contrast is only {outline}:1"
            );
            assert!(
                fill > 1. && fill < outline,
                "{shade:?} fill should be subtler than the outline"
            );
            let (mid_fill, mid_outline) = contrast(shade, 0.5);
            let (peak_fill, peak_outline) = contrast(shade, 1.);
            assert!(fill < mid_fill && mid_fill < peak_fill);
            assert!(outline < mid_outline && mid_outline < peak_outline);
        }
    }

    #[test]
    fn unified_pointer_tracks_review_rows_during_close() {
        let rows = [0, 1, 4, 5];
        assert_eq!(
            super::split_event(MinimapEvent::ScrollToRow(3), &rows, 6),
            MinimapEvent::ScrollToRow(5)
        );
        assert_eq!(
            super::split_event(MinimapEvent::ScrubFraction(0.5), &rows, 6),
            MinimapEvent::ScrubFraction(4. / 6.)
        );
    }

    #[test]
    fn bar_columns_follow_the_split_reveal() {
        let closed = bar_columns(0.0);
        assert_eq!(closed.left, 0.0);
        assert_eq!(closed.gap, 0.0);
        assert_eq!(closed.right, SINGLE_BAR_WIDTH);
        assert!((rail_width(0.0) - widget_width(MinimapMode::Single)).abs() < 0.01);

        let mid = bar_columns(0.5);
        assert!((mid.left - SPLIT_BAR_WIDTH * 0.5).abs() < 0.01);
        assert!((mid.gap - SPLIT_BAR_GAP * 0.5).abs() < 0.01);
        let mid_right = SINGLE_BAR_WIDTH + (SPLIT_BAR_WIDTH - SINGLE_BAR_WIDTH) * 0.5;
        assert!((mid.right - mid_right).abs() < 0.01);
        let sum = mid.left + mid.gap + mid.right;
        let grown =
            SINGLE_BAR_WIDTH + (SPLIT_BAR_WIDTH * 2.0 + SPLIT_BAR_GAP - SINGLE_BAR_WIDTH) * 0.5;
        assert!((sum - grown).abs() < 0.01);

        let open = bar_columns(1.0);
        assert!((open.left - SPLIT_BAR_WIDTH).abs() < 0.01);
        assert!((open.right - SPLIT_BAR_WIDTH).abs() < 0.01);
        assert!((open.gap - SPLIT_BAR_GAP).abs() < 0.01);
        assert!((rail_width(1.0) - widget_width(MinimapMode::Split)).abs() < 0.01);

        let over = bar_columns(1.07);
        assert!(over.left > open.left);
        assert!(over.right < open.right);
        assert!(over.right >= 12.0);
        assert!((over.gap - open.gap).abs() < 0.01);
        let open_sum = open.left + open.gap + open.right;
        let over_sum = over.left + over.gap + over.right;
        assert!(
            (open_sum - over_sum).abs() < 0.01,
            "the overshoot borrows inside the same track"
        );

        let track = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(sum, 80.0));
        let one = bar_rects(track, 0.5, 1);
        assert_eq!(one.len(), 1);
        assert!(
            one[0].left() > mid.left,
            "one bar stays in the change column while the base slot opens"
        );
        let two = bar_rects(track, 0.5, 2);
        assert!(two[0].width() > 8.0);
        assert!(two[1].left() > two[0].right());
        let shut = bar_rects(track, 0.0, 2);
        assert!(shut[0].width() < 1.0);
        assert!((shut[1].width() - track.width()).abs() < 0.5);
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
            marks: None,
            comments: &[],
            alternate: None,
            unified_to_split: None,
            reveal: MinimapMode::Single.resting_reveal(),
            data: Some(&data),
            load_state: MinimapLoadState::Idle,
            viewport: Some(MinimapViewport {
                comment_extent: [0.; 2],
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
                index: hunk.index,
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
        let (left_laid, right_laid) = layout_split_bars(
            &data.bars[0].hunks,
            &data.bars[1].hunks,
            data.total_rows,
            2.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );

        let props = MinimapProps {
            marks: None,
            comments: &[],
            alternate: None,
            unified_to_split: None,
            reveal: MinimapMode::Split.resting_reveal(),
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
                index: left_hunk.index,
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
                index: right_hunk.index,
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
            marks: None,
            comments: &[],
            alternate: None,
            unified_to_split: None,
            reveal: MinimapMode::Single.resting_reveal(),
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
    fn file_comments_get_separate_clickable_slots_below_the_same_row() {
        check_comment_slots(11);
    }

    #[test]
    fn file_discussions_get_clickable_slots_before_the_first_row() {
        check_comment_slots(0);
    }

    fn check_comment_slots(rows_before: usize) {
        use crate::ui::viewer::{BlockSpan, ReviewAnchor};

        let data = build_minimap(
            1,
            &MinimapInput::File {
                lines: vec![String::new(); 100].into(),
                colored: None,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        let keys = [0, crate::ui::context::FIRST];
        let comments = keys.map(|key| ReviewAnchor {
            strip_index: 0,
            key,
            rows_before,
            span: BlockSpan::Full,
        });
        let props = MinimapProps {
            marks: None,
            comments: &comments,
            alternate: None,
            unified_to_split: None,
            reveal: 0.,
            data: Some(&data),
            load_state: MinimapLoadState::Idle,
            viewport: Some(super::MinimapViewport {
                comment_extent: [0., 2.],
                top_frac: 0.,
                bottom_frac: 1.,
            }),
            active_hunk_line: 0,
            hunk_flash: 0.,
        };
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(widget_width(MinimapMode::Single), 104.),
        );
        let ctx = egui::Context::default();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let _ = show(ui, &props, &mut MinimapTextureCache::default());
            },
        );
        let markers: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == super::COLOR_COMMENT || rect.fill == super::COLOR_AGENT =>
                {
                    Some((rect.fill, rect.rect.center()))
                }
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        assert_eq!(markers.len(), 2);
        assert_ne!(
            markers[0].0, markers[1].0,
            "AI marker must be distinct from the review comment"
        );
        let centers = [markers[0].1, markers[1].1];
        if rows_before == 0 {
            assert!(
                (centers[0].y - 7.).abs() < 0.01,
                "first slot starts at the top of the rail"
            );
        } else {
            assert!(
                centers[0].y > 2. + 11. * 0.84,
                "first comment should follow the code row"
            );
        }
        assert!(
            centers[1].y - centers[0].y >= 8.,
            "same-row threads must not overlap"
        );
        assert!((centers[0].x - screen.center().x).abs() < 0.01);
        for (key, center) in keys.into_iter().zip(centers) {
            assert_eq!(
                run_click(&props, screen, center),
                Some(MinimapEvent::JumpToComment {
                    row: u32::try_from(rows_before.max(1)).unwrap(),
                    key
                })
            );
        }
        assert_eq!(
            run_click(&props, screen, egui::pos2(screen.center().x, 64.5)),
            Some(MinimapEvent::ScrollToRow(54))
        );
    }

    #[test]
    fn loading_state_renders_and_supports_cancel() {
        let width = widget_width(MinimapMode::Single);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 300.0));
        let props = MinimapProps {
            marks: None,
            comments: &[],
            alternate: None,
            unified_to_split: None,
            reveal: MinimapMode::Single.resting_reveal(),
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
