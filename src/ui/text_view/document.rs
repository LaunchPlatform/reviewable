//! The scrolled document: code rows interleaved with inline note blocks.

use super::PaintEnv;
use super::ROW_H;
use super::split_columns;
use super::wheel::CodeWheel;
use super::wheel::toolbar_scroll_offset;
use crate::ui::IdentHit;
use crate::ui::JUMP_SECS;

pub(super) fn note_layout(
    center_id: u64,
    kind: crate::ui::LayoutKind,
    path: &str,
    mapped: &crate::ui::viewer::MappedRows,
    lines: super::wrap::WrapLines<'_>,
    gaps: Option<(&[crate::diff::SplitRow], f32)>,
    env: &mut PaintEnv<'_>,
) -> std::sync::Arc<crate::ui::viewer::ViewerLayout> {
    let attachments =
        crate::ui::notes::inline_attachments(path, env.notes.notes, env.notes.draft.as_ref());
    let wrap_key = env.wrap.key();
    let gap_collapse = gaps.map_or(0, |(rows, reveal)| {
        super::gap_close::collapse_key(rows, reveal)
    });
    let key = crate::ui::ViewerLayoutKey {
        center_id,
        kind,
        row_height_bits: ROW_H.to_bits(),
        wrap_mode: wrap_key.mode,
        wrap_pitch_bits: wrap_key.pitch_bits,
        wrap_full: wrap_key.full,
        wrap_left: wrap_key.left,
        wrap_right: wrap_key.right,
        gap_collapse,
        attachments,
    };
    if let Some(cached) = &env.code.viewer_layout
        && cached.key == key
    {
        return std::sync::Arc::clone(&cached.layout);
    }
    let plan = env.wrap;
    let layout = std::sync::Arc::new(if gap_collapse == 0 {
        crate::ui::viewer::layout_rows(
            mapped,
            &key.attachments,
            |row| plan.row_height(lines, row),
            crate::ui::viewer::review_block_height,
        )
    } else {
        let (rows, reveal) = gaps.expect("a collapse key is set only when split rows are present");
        crate::ui::viewer::layout_rows(
            mapped,
            &key.attachments,
            |row| {
                let full = plan.row_height(lines, row);
                super::gap_close::row_height_at(rows, reveal, row, full)
            },
            crate::ui::viewer::review_block_height,
        )
    });
    env.code.viewer_layout = Some(crate::ui::CachedViewerLayout {
        key,
        layout: std::sync::Arc::clone(&layout),
    });
    layout
}

pub(super) fn draft_target(
    layout: &crate::ui::viewer::ViewerLayout,
    env: &mut PaintEnv<'_>,
) -> Option<(f32, f32)> {
    if !*env.notes.draft_scroll {
        return None;
    }
    let found = layout
        .strip_for_key(crate::ui::viewer::DRAFT_KEY)
        .map(|strip| (strip.y, strip.height));
    if found.is_some() {
        *env.notes.draft_scroll = false;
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
    /// Scroll Y after deletion gaps changed height. Keeps the same line at
    /// the top of the viewport. A land replaces this.
    pub(super) gap_y: Option<f32>,
}

/// Sideways scroll while lines wrap, or while they stay on one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum HorizontalScroll {
    #[default]
    Free,
    /// The line fits the pane. A leftover sideways offset is cleared.
    Start,
}

pub(super) fn paint_loose_notes(
    ui: &mut egui::Ui,
    center_id: u64,
    path: &str,
    env: &mut PaintEnv<'_>,
) {
    let mapped = crate::ui::viewer::map_file(0);
    let layout = note_layout(
        center_id,
        crate::ui::LayoutKind::LooseNotes,
        path,
        &mapped,
        super::wrap::WrapLines::None,
        None,
        env,
    );
    if layout.strips.is_empty() {
        return;
    }
    let scroll_target = draft_target(&layout, env);
    let salt = format!("notes:{}:{path}", env.tab_id);
    let (_hit, viewport, offset) = scroll_document(
        ui,
        &salt,
        &layout,
        DocumentScroll {
            draft: scroll_target,
            ..DocumentScroll::default()
        },
        CodeWheel {
            hover_bar: env.hover_bar,
            sticky: [None, None],
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| {
            if let crate::ui::viewer::Strip::Block { key, span, .. } = placed.strip {
                paint_block_strip(ui, placed, span, key, env, crate::diff::DiffLayout::Unified);
            }
            None
        },
    );
    remember_scroll(env.code, viewport, offset);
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
    let visual = block_rect(rect, span, layout, env.split_ratio, env.split_reveal);
    crate::ui::notes::paint_inline_block(ui, visual, key, &mut env.notes);
}

fn block_rect(
    full: egui::Rect,
    span: crate::ui::viewer::BlockSpan,
    layout: crate::diff::DiffLayout,
    ratio: f32,
    reveal: f32,
) -> egui::Rect {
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
    let instant = scroll.jump.is_some_and(|req| req.motion.instant());
    let area = aim_document_scroll(ui, salt, scroll_id, layout, scroll, &wheel);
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
                if let Some(crate::ui::PendingMinimapScroll::Row(row)) = scroll.minimap {
                    center_code_row(ui, layout, row, origin);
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

fn aim_document_scroll(
    ui: &mut egui::Ui,
    salt: &str,
    scroll_id: egui::Id,
    layout: &crate::ui::viewer::ViewerLayout,
    scroll: DocumentScroll,
    wheel: &CodeWheel,
) -> egui::ScrollArea {
    let mut area = egui::ScrollArea::both()
        .id_salt(salt)
        .auto_shrink([false, false]);
    if scroll.horizontal == HorizontalScroll::Start {
        let y = egui::scroll_area::State::load(ui.ctx(), scroll_id)
            .map_or(0.0, |state| state.unclamped_offset().y);
        area = area.scroll_offset(egui::vec2(0.0, y));
    }
    let instant = scroll.jump.is_some_and(|req| req.motion.instant());
    let gap_y = scroll.gap_y.filter(|y| y.is_finite());
    let overlays: Vec<egui::Rect> = wheel
        .hover_bar
        .into_iter()
        .chain(wheel.sticky.into_iter().flatten())
        .collect();
    if instant && let Some(req) = scroll.jump {
        // Drop a leftover ease on this scroll area, then open at the row.
        let carried = gap_y.filter(|_| {
            matches!(
                req.motion,
                crate::ui::ScrollMotion::Hold | crate::ui::ScrollMotion::Land { from_top: None }
            )
        });
        let offset = land_scroll_offset(ui, scroll_id, layout, req, scroll.horizontal, carried);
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
        let current_x = scroll_x(ui, scroll_id, scroll.horizontal);
        area = area
            .animated(false)
            .scroll_offset(egui::vec2(current_x, target_y));
    } else if let Some(y) = gap_y {
        let current_x = scroll_x(ui, scroll_id, scroll.horizontal);
        // A jump started while the rows were still full height stored a pixel
        // target on this scroll area. The rows keep shrinking, so that target
        // is a dead position and would pull the column back down.
        ui.ctx().data_mut(|data| {
            data.remove::<egui::scroll_area::State>(scroll_id);
        });
        area = area.scroll_offset(egui::vec2(current_x, y));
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
    area
}

fn scroll_x(ui: &egui::Ui, scroll_id: egui::Id, horizontal: HorizontalScroll) -> f32 {
    if horizontal == HorizontalScroll::Start {
        0.0
    } else {
        egui::scroll_area::State::load(ui.ctx(), scroll_id)
            .map_or(0.0, |state| state.unclamped_offset().x)
    }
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
        crate::ui::viewer::Strip::Block { after_row, .. } => {
            (after_row.map_or(0, |row| row.saturating_add(1)), 1)
        }
    }
}

fn find_code_strip(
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
/// ignoring the height of interleaved inline review note blocks.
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
        crate::ui::viewer::Strip::Block { after_row, .. } => {
            after_row.map_or(0.0, |row| rows_f32(row.saturating_add(1)))
        }
    };
    (row_pos / rows_f32(total_rows).max(1.0)).clamp(0.0, 1.0)
}

/// Maps a fractional code-row position (`0.0..=1.0`) back to its document Y pixel offset,
/// accounting for any interleaved inline review note blocks above that row.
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
    let target_row = clamped_usize(floor).min(max_idx);
    let rem = (exact - floor).clamp(0.0, 1.0);
    find_code_strip(layout, target_row).map_or(clamped * layout.height, |placed| {
        placed.y + rem * placed.height
    })
}

fn rows_f32(count: usize) -> f32 {
    crate::ui::kit::narrow_f32(f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to finite 0.0..=u32::MAX before narrowing to usize"
)]
fn clamped_usize(value: f32) -> usize {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let capped = f64::from(value).floor().min(f64::from(u32::MAX));
    crate::idx(capped as u32)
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
    carried_y: Option<f32>,
) -> egui::Vec2 {
    let mut current = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        .map_or(egui::Vec2::ZERO, |state| state.unclamped_offset());
    let x = if horizontal == HorizontalScroll::Start {
        0.0
    } else {
        current.x
    };
    // The unified scroll area does not have the split offset. A hold, or a
    // land that checks whether the row is already visible, starts from the
    // offset the close just computed.
    if let Some(y) = carried_y.filter(|y| y.is_finite()) {
        current.y = y;
    }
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

fn center_code_row(
    ui: &mut egui::Ui,
    layout: &crate::ui::viewer::ViewerLayout,
    line: u32,
    origin: f32,
) {
    let row = crate::idx(line.saturating_sub(1));
    if let Some(placed) = find_code_strip(layout, row) {
        ease_to_y(
            ui,
            origin,
            placed.y,
            placed.height,
            crate::ui::ScrollPolicy::Center,
        );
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
pub(super) fn note_line_band(row: egui::Rect, text_x: f32) -> egui::Rect {
    let right = row.right().max(text_x);
    egui::Rect::from_min_max(row.left_top(), egui::pos2(right, row.bottom()))
}
