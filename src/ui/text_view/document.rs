//! The scrolled document: code rows interleaved with inline note blocks.

use super::PaintEnv;
use super::split_columns;
use super::wheel::CodeWheel;
use super::wheel::toolbar_scroll_offset;
use crate::ui::IdentHit;
use crate::ui::JUMP_SECS;

pub(super) fn review_layout(
    center_id: u64,
    kind: crate::ui::LayoutKind,
    path: &str,
    mapped: &crate::ui::viewer::MappedRows,
    lines: super::wrap::WrapLines<'_>,
    env: &mut PaintEnv<'_>,
) -> std::sync::Arc<crate::ui::viewer::ViewerLayout> {
    if env
        .code
        .viewer_layout
        .as_ref()
        .is_none_or(|cached| cached.key.center_id != center_id)
    {
        env.code.review_heights.clear();
        env.code.measuring_jump = None;
    }
    if let Some(target) = env.code.pending_minimap_scroll {
        env.code.measuring_jump = match target {
            crate::ui::PendingMinimapScroll::Comment(key)
                if !env.code.review_heights.contains_key(&key) =>
            {
                Some(key)
            }
            _ => None,
        };
    }
    let mut attachments = crate::ui::review::inline_attachments(
        path,
        env.review.comments,
        env.review.draft.as_ref(),
        env.review.threads,
    );
    attachments.extend_from_slice(&env.code.agent_blocks);
    for block in &mut attachments {
        block.measured_height_bits = env.code.review_heights.get(&block.key).map(|h| h.to_bits());
    }
    let wrap_key = env.wrap.key();
    let key = crate::ui::ViewerLayoutKey {
        center_id,
        kind,
        row_height_bits: env.metrics.row_h.to_bits(),
        wrap_mode: wrap_key.mode,
        wrap_pitch_bits: wrap_key.pitch_bits,
        wrap_full: wrap_key.full,
        wrap_left: wrap_key.left,
        wrap_right: wrap_key.right,
        attachments,
    };
    if let Some(cached) = &env.code.viewer_layout
        && cached.key == key
    {
        return std::sync::Arc::clone(&cached.layout);
    }
    // Keep the other endpoint for this document. Switching back reuses
    // measured wraps and note heights if all of the layout inputs match.
    if env
        .code
        .alternate_layout
        .as_ref()
        .is_some_and(|other| other.key == key)
    {
        std::mem::swap(&mut env.code.viewer_layout, &mut env.code.alternate_layout);
        if let Some(cached) = &env.code.viewer_layout {
            return std::sync::Arc::clone(&cached.layout);
        }
    }
    if env
        .code
        .viewer_layout
        .as_ref()
        .is_some_and(|prev| prev.key.center_id != center_id)
    {
        env.code.alternate_layout = None;
    } else if env
        .code
        .viewer_layout
        .as_ref()
        .is_some_and(|prev| prev.key.kind != kind)
    {
        env.code.alternate_layout = env.code.viewer_layout.take();
    }
    let plan = env.wrap;
    let layout = std::sync::Arc::new(crate::ui::viewer::layout_rows(
        mapped,
        &key.attachments,
        |row| plan.row_height(lines, row),
        crate::ui::viewer::review_block_height,
    ));
    env.code.viewer_layout = Some(crate::ui::CachedViewerLayout {
        key,
        layout: std::sync::Arc::clone(&layout),
    });
    layout
}

pub(super) fn review_target(
    layout: &crate::ui::viewer::ViewerLayout,
    env: &mut PaintEnv<'_>,
) -> Option<(f32, f32)> {
    if let Some(index) = env.review.threads.reveal.take()
        && let Some(strip) = layout.strip_for_key(u64::try_from(index).ok()?)
    {
        return Some((strip.y, strip.height));
    }
    if !*env.review.draft_scroll {
        return None;
    }
    let found = env
        .review
        .draft
        .as_ref()
        .and_then(|d| d.reply_to)
        .and_then(|i| layout.strip_for_key(u64::try_from(i).ok()?))
        .or_else(|| layout.strip_for_key(crate::ui::viewer::DRAFT_KEY))
        .map(|strip| {
            // The active reply editor sits at the bottom of a long thread.
            let height = strip.height.min(180.);
            (strip.y + strip.height - height, height)
        });
    if found.is_some() {
        *env.review.draft_scroll = false;
    }
    found
}

#[derive(Clone, Copy, Default)]
pub(super) struct DocumentScroll {
    pub(super) jump: Option<crate::ui::ScrollRequest>,
    pub(super) draft: Option<(f32, f32)>,
    pub(super) minimap: Option<crate::ui::PendingMinimapScroll>,
    pub(super) total_rows: usize,
    pub(super) horizontal: HorizontalScroll,
}

/// Sideways scroll while lines wrap, or while they stay on one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum HorizontalScroll {
    #[default]
    Free,
    /// The line fits the pane. A leftover sideways offset is cleared.
    Start,
}

pub(super) fn paint_block_strip(
    ui: &mut egui::Ui,
    placed: &crate::ui::viewer::PlacedStrip,
    span: crate::ui::viewer::BlockSpan,
    key: u64,
    env: &mut PaintEnv<'_>,
    layout: crate::diff::DiffLayout,
) {
    let width = ui.available_width().max(1.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, placed.height));
    let visual = block_rect(
        rect,
        ui.clip_rect(),
        span,
        layout,
        env.split_ratio,
        env.split_reveal,
    );
    let focusing_reply = key != crate::ui::viewer::DRAFT_KEY && *env.review.draft_focus;
    let crate::ui::review::InlineMeasurement { height, animating } =
        crate::ui::review::paint_inline_block(ui, visual, key, &mut env.review);
    let resized = (height - visual.height()).abs() >= 1.;
    if env.code.measuring_jump == Some(key) {
        env.code.measuring_jump = None;
        if resized {
            env.code.pending_minimap_scroll = Some(crate::ui::PendingMinimapScroll::Comment(key));
        }
    }
    if resized {
        // The first scroll targeted the compact thread. Once this editor takes
        // focus, use its measured height on the next layout pass.
        if focusing_reply && !*env.review.draft_focus {
            *env.review.draft_scroll = true;
        }
        let inset = rect.height() - visual.height();
        env.code.review_heights.insert(key, height + inset);
        if animating {
            // Intermediate heights change every frame. Reuse the measurement
            // on the next tick instead of laying out the whole diff twice.
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_discard("inline review changed height");
        }
    }
}

fn block_rect(
    row: egui::Rect,
    viewport: egui::Rect,
    span: crate::ui::viewer::BlockSpan,
    layout: crate::diff::DiffLayout,
    ratio: f32,
    reveal: f32,
) -> egui::Rect {
    // Code can be wider than the scroll area. Keep annotations in the visible
    // columns while letting their full height scroll vertically with the row.
    let full = egui::Rect::from_x_y_ranges(viewport.x_range(), row.y_range());
    let crate::ui::viewer::BlockSpan::Pane(side) = span else {
        return inset_block(full);
    };
    if layout != crate::diff::DiffLayout::Split {
        return inset_block(full);
    }
    let (x, width) = block_column_at(full.width(), ratio, reveal, side);
    let column = egui::Rect::from_min_size(
        egui::pos2(full.left() + x, full.top()),
        egui::vec2(width, full.height()),
    );
    inset_block(column)
}

fn inset_block(rect: egui::Rect) -> egui::Rect {
    if rect.width() < 12.0 || rect.height() < 8.0 {
        return rect;
    }
    rect.shrink2(egui::vec2(2.0, 2.0))
}

/// Left edge and width of one pane inside a resting split row of `full` pixels.
#[cfg(test)]
pub(super) fn block_column(full: f32, ratio: f32, side: u8) -> (f32, f32) {
    block_column_at(full, ratio, 1.0, side)
}

fn block_column_at(full: f32, ratio: f32, reveal: f32, side: u8) -> (f32, f32) {
    let columns = split_columns(full, ratio, reveal);
    if side == 0 {
        (0.0, columns.left)
    } else {
        (columns.left + columns.gap, columns.right)
    }
}

pub(super) fn horizontal_scroll(plan: super::wrap::WrapPlan) -> HorizontalScroll {
    if plan.pins_horizontal() {
        HorizontalScroll::Start
    } else {
        HorizontalScroll::Free
    }
}

pub(super) fn scroll_document(
    ui: &mut egui::Ui,
    salt: &str,
    layout: &crate::ui::viewer::ViewerLayout,
    scroll: DocumentScroll,
    wheel: CodeWheel,
    mut draw: impl FnMut(&mut egui::Ui, &crate::ui::viewer::PlacedStrip) -> Option<IdentHit>,
) -> (Option<IdentHit>, Option<egui::Rect>, Option<egui::Vec2>) {
    if layout.strips.is_empty() {
        return (None, None, None);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    // `.id_salt` stores `IdSalt::new(salt)`, and `Id::with` hashes that salt
    // again. Load with the same double hash so the offset we set is this area.
    let scroll_id = ui.make_persistent_id(egui::IdSalt::new(salt));
    let mut area = egui::ScrollArea::both()
        .id_salt(salt)
        .auto_shrink([false, false]);
    if scroll.horizontal == HorizontalScroll::Start {
        let y = egui::scroll_area::State::load(ui.ctx(), scroll_id)
            .map_or(0.0, |state| state.unclamped_offset().y);
        area = area.scroll_offset(egui::vec2(0.0, y));
    }
    let instant = scroll.jump.is_some_and(|req| req.motion.instant());
    let overlays: Vec<egui::Rect> = wheel
        .hover_bar
        .into_iter()
        .chain(wheel.sticky.into_iter().flatten())
        .collect();
    if instant && let Some(req) = scroll.jump {
        // Drop a leftover ease on this scroll area, then open at the row.
        let offset = land_scroll_offset(ui, scroll_id, layout, req, scroll.horizontal);
        ui.ctx().data_mut(|data| {
            data.remove::<egui::scroll_area::State>(scroll_id);
        });
        area = area.scroll_offset(offset);
        ui.ctx().input_mut(|input| {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
        });
    } else if let Some(crate::ui::PendingMinimapScroll::Fraction(fraction)) = scroll.minimap {
        let viewport_h = wheel
            .prior_viewport
            .map_or_else(|| ui.available_height(), |rect| rect.height())
            .max(1.0);
        let max_y = (layout.height - viewport_h).max(0.0);
        let doc_y = document_y_for_fraction(layout, scroll.total_rows, fraction);
        let target_y = (doc_y - viewport_h * 0.5).clamp(0.0, max_y);
        let current_x = if scroll.horizontal == HorizontalScroll::Start {
            0.0
        } else {
            egui::scroll_area::State::load(ui.ctx(), scroll_id)
                .map_or(0.0, |state| state.unclamped_offset().x)
        };
        area = area
            .animated(false)
            .scroll_offset(egui::vec2(current_x, target_y));
    } else if let Some(mut next) =
        toolbar_scroll_offset(ui, scroll_id, &overlays, wheel.prior_viewport)
    {
        if scroll.horizontal == HorizontalScroll::Start {
            next.x = 0.0;
        }
        area = area.scroll_offset(next);
        ui.ctx().input_mut(|input| {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
        });
    }
    let mut hit = None;
    let output = area.show_viewport(ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_height(layout.height);
        let range = visible_strips(&layout.strips, viewport);
        if range.is_empty() {
            return;
        }
        let first = &layout.strips[range.start];
        let last = &layout.strips[range.end - 1];
        let y_min = ui.max_rect().top() + first.y;
        let y_max = ui.max_rect().top() + last.y + last.height;
        let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.skip_ahead_auto_ids(range.start);
            let origin = ui.max_rect().top() - first.y;
            if let Some((y, height)) = scroll.draft {
                ease_to_y(ui, origin, y, height, crate::ui::ScrollPolicy::IfOffscreen);
            } else if !instant {
                if let Some(placed) = minimap_target(layout, scroll.minimap) {
                    ease_to_y(
                        ui,
                        origin,
                        placed.y,
                        placed.height,
                        crate::ui::ScrollPolicy::Center,
                    );
                } else if let Some(req) = scroll.jump {
                    ease_to_code_range(ui, layout, req, origin);
                }
            }
            for placed in &layout.strips[range] {
                if let Some(next) = draw(ui, placed) {
                    hit = Some(next);
                }
            }
        });
    });
    (
        hit,
        Some(output.inner_rect),
        Some(output.state.unclamped_offset()),
    )
}

pub(super) fn remember_scroll(
    code: &mut crate::ui::CodeState,
    viewport: Option<egui::Rect>,
    offset: Option<egui::Vec2>,
) {
    code.viewport = viewport;
    if let Some(offset) = offset {
        code.frame.scrolled = code.scroll_offset.is_some_and(|prev| prev != offset);
        code.scroll_offset = Some(offset);
    }
}

fn visible_strips(
    strips: &[crate::ui::viewer::PlacedStrip],
    viewport: egui::Rect,
) -> std::ops::Range<usize> {
    if strips.is_empty() {
        return 0..0;
    }
    let start = strips
        .partition_point(|strip| strip.y + strip.height <= viewport.min.y)
        .saturating_sub(1);
    let end = strips
        .partition_point(|strip| strip.y < viewport.max.y)
        .saturating_add(1)
        .min(strips.len());
    start.min(end)..end
}

fn strip_sort_key(strip: crate::ui::viewer::Strip) -> (usize, u8) {
    match strip {
        crate::ui::viewer::Strip::Code { row, .. } => (row.saturating_add(1), 0),
        crate::ui::viewer::Strip::Block { rows_before, .. } => (rows_before, 1),
    }
}

pub(super) fn find_code_strip(
    layout: &crate::ui::viewer::ViewerLayout,
    target_row: usize,
) -> Option<&crate::ui::viewer::PlacedStrip> {
    let key = (target_row.saturating_add(1), 0);
    let idx = layout
        .strips
        .partition_point(|placed| strip_sort_key(placed.strip) < key);
    if let Some(placed) = layout.strips.get(idx)
        && matches!(
            placed.strip,
            crate::ui::viewer::Strip::Code { row, .. } if row == target_row
        )
    {
        return Some(placed);
    }
    layout
        .strips
        .iter()
        .rev()
        .find(|placed| matches!(placed.strip, crate::ui::viewer::Strip::Code { .. }))
}

/// Maps a document Y pixel coordinate into fractional code-row space (`0.0..=1.0`),
/// ignoring the height of interleaved inline review comment blocks.
pub(super) fn code_row_fraction_at_y(
    layout: &crate::ui::viewer::ViewerLayout,
    total_rows: usize,
    y: f32,
) -> f32 {
    if total_rows == 0 || layout.strips.is_empty() || layout.height <= 0.0 {
        return 0.0;
    }
    if y <= 0.0 {
        return 0.0;
    }
    if y >= layout.height {
        return 1.0;
    }
    let idx = layout
        .strips
        .partition_point(|strip| strip.y + strip.height <= y)
        .min(layout.strips.len() - 1);
    let placed = &layout.strips[idx];
    let row_pos = match placed.strip {
        crate::ui::viewer::Strip::Code { row, .. } => {
            let within = ((y - placed.y) / placed.height.max(1.0)).clamp(0.0, 1.0);
            rows_f32(row) + within
        }
        crate::ui::viewer::Strip::Block { rows_before, .. } => rows_f32(rows_before),
    };
    (row_pos / rows_f32(total_rows).max(1.0)).clamp(0.0, 1.0)
}

/// Maps a fractional code-row position (`0.0..=1.0`) back to its document Y pixel offset,
/// accounting for any interleaved inline review comment blocks above that row.
pub(super) fn document_y_for_fraction(
    layout: &crate::ui::viewer::ViewerLayout,
    total_rows: usize,
    fraction: f32,
) -> f32 {
    if total_rows == 0 || layout.strips.is_empty() {
        return 0.0;
    }
    let clamped = fraction.clamp(0.0, 1.0);
    if clamped <= 0.0 {
        return 0.0;
    }
    if clamped >= 1.0 {
        return layout.height;
    }
    let exact = clamped * rows_f32(total_rows);
    let floor = exact.floor();
    let max_idx = total_rows.saturating_sub(1);
    let target_row = crate::ui::kit::clamped_usize(floor).min(max_idx);
    let rem = (exact - floor).clamp(0.0, 1.0);
    find_code_strip(layout, target_row).map_or(clamped * layout.height, |placed| {
        placed.y + rem * placed.height
    })
}

fn rows_f32(count: usize) -> f32 {
    crate::ui::kit::narrow_f32(f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
}

fn ease_to_code_range(
    ui: &mut egui::Ui,
    layout: &crate::ui::viewer::ViewerLayout,
    req: crate::ui::ScrollRequest,
    origin: f32,
) {
    let Some((top_y, height)) = code_span(layout, req) else {
        return;
    };
    ease_to_y(ui, origin, top_y, height, req.policy);
}

/// Document y and height of the requested code span.
fn code_span(
    layout: &crate::ui::viewer::ViewerLayout,
    req: crate::ui::ScrollRequest,
) -> Option<(f32, f32)> {
    let start_row = crate::idx(req.line.saturating_sub(1));
    let end_row = crate::idx(req.end_line.max(req.line).saturating_sub(1));
    let find_row = |target: usize| {
        layout
            .strips
            .iter()
            .find(|placed| {
                matches!(placed.strip, crate::ui::viewer::Strip::Code { row, .. } if row == target)
            })
            .or_else(|| {
                layout.strips.iter().rev().find(|placed| {
                    matches!(placed.strip, crate::ui::viewer::Strip::Code { .. })
                })
            })
    };
    let first = find_row(start_row)?;
    let last = if end_row > start_row {
        find_row(end_row).unwrap_or(first)
    } else {
        first
    };
    let top_y = first.y;
    let height = (last.y + last.height - top_y).max(first.height);
    if req.inner <= 0.0 {
        return Some((top_y, height));
    }
    let bottom = top_y + height;
    let y = (top_y + req.inner).min(bottom);
    let slice = super::ROW_H.min((bottom - y).max(1.0));
    Some((y, slice))
}

/// Scroll offset that shows `req` on this frame.
///
/// `Land::from_top` keeps the row where it sat in the previous layout. Without
/// that measurement, the same rules as [`ease_to_y`] choose the offset, and
/// the caller applies it immediately instead of easing.
fn land_scroll_offset(
    ui: &egui::Ui,
    scroll_id: egui::Id,
    layout: &crate::ui::viewer::ViewerLayout,
    req: crate::ui::ScrollRequest,
    horizontal: HorizontalScroll,
) -> egui::Vec2 {
    let current = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        .map_or(egui::Vec2::ZERO, |state| state.unclamped_offset());
    let x = if horizontal == HorizontalScroll::Start {
        0.0
    } else {
        current.x
    };
    let from_top = match req.motion {
        crate::ui::ScrollMotion::Hold => return egui::vec2(x, current.y),
        crate::ui::ScrollMotion::Land { from_top } => from_top,
        crate::ui::ScrollMotion::Ease => None,
    };
    let Some((y, height)) = code_span(layout, req) else {
        return egui::vec2(x, current.y);
    };
    let viewport_h = ui.available_height().max(1.0);
    let max_offset = (layout.height - viewport_h).max(0.0);
    let target_y = if let Some(from_top) = from_top {
        (y - from_top).clamp(0.0, max_offset)
    } else if span_already_placed(current.y, viewport_h, y, height, req.policy) {
        current.y
    } else {
        placed_offset(y, height, viewport_h, max_offset)
    };
    egui::vec2(x, target_y)
}

fn span_already_placed(
    scroll_y: f32,
    viewport_h: f32,
    y: f32,
    height: f32,
    policy: crate::ui::ScrollPolicy,
) -> bool {
    let top = scroll_y;
    let bottom = scroll_y + viewport_h;
    let span_bottom = y + height;
    let taller_than_view = height >= viewport_h;
    match policy {
        crate::ui::ScrollPolicy::IfOffscreen => {
            if taller_than_view {
                y >= top - 1.0 && y < bottom
            } else {
                y >= top - 1.0 && span_bottom <= bottom + 1.0
            }
        }
        crate::ui::ScrollPolicy::Center => false,
        crate::ui::ScrollPolicy::AvoidBottom(clearance) => {
            let safe_bottom = (bottom - clearance).max(top + viewport_h * 0.5);
            y >= top - 1.0 && span_bottom <= safe_bottom + 1.0
        }
    }
}

fn placed_offset(y: f32, height: f32, viewport_h: f32, max_offset: f32) -> f32 {
    if height >= viewport_h {
        let pad = (viewport_h * 0.08).min(32.0);
        (y - pad).clamp(0.0, max_offset)
    } else {
        (y + height * 0.5 - viewport_h * 0.5).clamp(0.0, max_offset)
    }
}

fn minimap_target(
    layout: &crate::ui::viewer::ViewerLayout,
    pending: Option<crate::ui::PendingMinimapScroll>,
) -> Option<&crate::ui::viewer::PlacedStrip> {
    use crate::ui::PendingMinimapScroll;
    match pending? {
        PendingMinimapScroll::Comment(key) => layout.strip_for_key(key),
        PendingMinimapScroll::Row(line) => {
            find_code_strip(layout, crate::idx(line.saturating_sub(1)))
        }
        PendingMinimapScroll::Fraction(_) => None,
    }
}

/// Scroll toward a document span `[y, y + height]` over [`JUMP_SECS`],
/// respecting [`crate::ui::ScrollPolicy`].
///
/// Spans shorter than the viewport center their midpoint vertically on screen;
/// spans taller than the viewport align near the top of the span with a small
/// context margin so the beginning of a large hunk stays visible.
fn ease_to_y(ui: &mut egui::Ui, origin: f32, y: f32, height: f32, policy: crate::ui::ScrollPolicy) {
    let top = origin + y;
    let clip = ui.clip_rect();
    let rect = egui::Rect::from_min_max(
        egui::pos2(clip.left(), top),
        egui::pos2(clip.right(), top + height),
    );
    let taller_than_view = height >= clip.height();
    let keep_position = match policy {
        crate::ui::ScrollPolicy::IfOffscreen => {
            if taller_than_view {
                rect.top() >= clip.top() - 1.0 && rect.top() < clip.bottom()
            } else {
                rect.top() >= clip.top() - 1.0 && rect.bottom() <= clip.bottom() + 1.0
            }
        }
        crate::ui::ScrollPolicy::Center => false,
        crate::ui::ScrollPolicy::AvoidBottom(clearance) => {
            let safe_bottom = (clip.bottom() - clearance).max(clip.center().y);
            rect.top() >= clip.top() - 1.0 && rect.bottom() <= safe_bottom + 1.0
        }
    };
    if keep_position {
        return;
    }
    let (target, align) = if taller_than_view {
        let pad = (clip.height() * 0.08).min(32.0);
        let top_padded = (top - pad).max(origin);
        (
            egui::Rect::from_min_max(
                egui::pos2(clip.left(), top_padded),
                egui::pos2(clip.right(), top_padded + clip.height()),
            ),
            egui::Align::TOP,
        )
    } else {
        (rect, egui::Align::Center)
    };
    ui.scroll_to_rect_animation(
        target,
        Some(align),
        egui::style::ScrollAnimation::duration(JUMP_SECS),
    );
}

/// 0-based index for a 1-based viewport row. The argument is a row, not a
/// source line, so callers must not pass `line` from a diff hunk.
///
/// The document scroller finds the placed code strip instead. Hunk tests still
/// check this row map.
#[cfg(test)]
pub(super) fn scrolled_row(row: u32, rows: usize) -> Option<usize> {
    if rows == 0 {
        return None;
    }
    Some(crate::idx(row.saturating_sub(1)).min(rows - 1))
}

/// Review-note highlight for one code row.
///
/// `text_x` is where the source glyphs start. The band does not stop there.
/// It runs from the left edge of the pane to the right edge, and it is exactly
/// one row tall so the next selected line meets it with no gap.
pub(super) fn review_line_band(row: egui::Rect, text_x: f32) -> egui::Rect {
    let right = row.right().max(text_x);
    egui::Rect::from_min_max(row.left_top(), egui::pos2(right, row.bottom()))
}

#[test]
fn long_lines_keep_review_blocks_in_the_visible_pane_while_scrolling() {
    use crate::diff::DiffLayout;
    use crate::ui::viewer::BlockSpan;
    use egui::Rect;
    let viewport = Rect::from_x_y_ranges(56.0..=1870.0, 0.0..=600.0);
    for offset in [0.0, 1030.0, 4186.0] {
        let row = Rect::from_x_y_ranges((56.0 - offset)..=(6056.0 - offset), -60.0..=120.0);
        let unified = block_rect(
            row,
            viewport,
            BlockSpan::Full,
            DiffLayout::Unified,
            0.5,
            1.0,
        );
        assert_eq!(unified, Rect::from_x_y_ranges(58.0..=1868.0, -58.0..=118.0));
        let split = |side| {
            block_rect(
                row,
                viewport,
                BlockSpan::Pane(side),
                DiffLayout::Split,
                0.35,
                1.0,
            )
        };
        let (left, right) = (split(0), split(1));
        assert_eq!(left.left(), unified.left());
        assert!((right.right() - unified.right()).abs() < 0.01);
        assert!(left.right() < right.left());
        assert!((left.right() - (viewport.left() + viewport.width() * 0.35)).abs() < 15.0);
    }
}
