//! Async-friendly mini-map model, pixel rasterization, and deterministic hunk layout geometry.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use crate::diff::DiffLayout;
use crate::diff::HunkRegion;
use crate::diff::LineKind;
use crate::diff::ParsedDiff;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
use crate::diff::hunk_regions_cancellable;
use crate::diff::hunk_scroll_row;
use crate::diff::unified_model_cancellable;
use crate::highlight::Highlighted;
use crate::highlight::TokenSpan;
use crate::ui::appearance::Shade;
use crate::ui::kit::narrow_f32;
use crate::ui::text_view::token_color;

/// Logical pixel width of the code-preview texture in single-bar mode (unified diff / file).
pub(super) const SINGLE_TEX_WIDTH: usize = 48;
/// Logical pixel width of each code-preview texture in split mode (base / change).
pub(super) const SPLIT_TEX_WIDTH: usize = 36;
/// Maximum vertical resolution of the rasterized code-preview texture.
const MAX_TEX_ROWS: usize = 1024;
/// Up to this many document rows, paint 2 texel rows per source row (code + 1px line gap).
const DOUBLE_HEIGHT_ROW_LIMIT: usize = 512;
/// Maximum screen points per source line so short files look like a crisp miniature preview.
pub(super) const MAX_MINI_ROW_HEIGHT: f32 = 3.0;
/// Minimum clickable screen height (in points) for every hunk marker.
pub(super) const MIN_HUNK_HEIGHT: f32 = 8.0;
/// Check the cooperative cancel flag every N rows during rasterization.
const CANCEL_STRIDE: usize = 64;

/// Foreground alpha (out of 255) when blending syntax token colors onto the line background.
const FG_BLEND_ALPHA: u16 = 188;

/// Background color of the mini-map track surface.
pub(super) const BG_SURFACE: egui::Color32 = egui::Color32::from_rgb(20, 23, 29);
/// Background color for empty padding rows in split diff mode.
const BG_SPLIT_PAD: egui::Color32 = egui::Color32::from_rgb(15, 17, 22);
/// Background tint for added diff lines in the miniature code bitmap.
const BG_ADDED: egui::Color32 = egui::Color32::from_rgb(24, 68, 42);
/// Background tint for removed diff lines in the miniature code bitmap.
const BG_REMOVED: egui::Color32 = egui::Color32::from_rgb(84, 32, 38);
/// Background tint for `@@` hunk header rows in the miniature code bitmap.
const BG_HUNK_HEADER: egui::Color32 = egui::Color32::from_rgb(32, 42, 60);
/// Subtle separator tint between lines when painting at 2 texels per row.
const GAP_DIM_ALPHA: u16 = 170;

/// Fallback foreground colors when syntax highlighting has not arrived or is unavailable.
const FG_CONTEXT: egui::Color32 = egui::Color32::from_rgb(142, 150, 164);
const FG_ADDED: egui::Color32 = egui::Color32::from_rgb(156, 214, 170);
const FG_REMOVED: egui::Color32 = egui::Color32::from_rgb(224, 156, 160);
const FG_HUNK_HEADER: egui::Color32 = egui::Color32::from_rgb(142, 164, 198);

pub(super) fn rail_ground(shade: Shade) -> egui::Color32 {
    bitmap_ground(shade)
}

pub(super) fn rail_border(shade: Shade) -> egui::Color32 {
    match shade {
        Shade::Dark => egui::Color32::from_rgb(44, 48, 58),
        Shade::Light => egui::Color32::from_rgb(214, 218, 224),
    }
}

fn bitmap_ground(shade: Shade) -> egui::Color32 {
    match shade {
        Shade::Dark => BG_SURFACE,
        Shade::Light => egui::Color32::from_rgb(244, 246, 248),
    }
}

/// Number of vertical bars painted by the mini-map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum MinimapMode {
    /// Unified diff or read-only file: one mini-map bar.
    Single,
    /// Split diff: two aligned mini-map bars (base on the left, change on the right).
    Split,
}

impl MinimapMode {
    /// `0.0` for one bar, `1.0` for the resting pair.
    pub(in crate::ui) fn resting_reveal(self) -> f32 {
        match self {
            Self::Single => 0.0,
            Self::Split => 1.0,
        }
    }
}

/// Visual color classification of one hunk on a mini-map bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum HunkColorKind {
    /// Pure addition hunk (green).
    Add,
    /// Pure deletion. Split mode paints this as removed rows on the left bar.
    /// Unified mode keeps `row_span` at 0 and paints a margin square instead.
    Delete,
    /// Unified replacement. The band covers the added rows the After pane shows.
    /// `removed` is a square just outside the top-left of that bar.
    Modified { added: usize, removed: usize },
    /// Context-only `@@` section with no added or removed lines.
    Context,
}

/// One clickable hunk entry placed on a mini-map bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct MinimapHunk {
    /// 0-based index among all hunks in the file.
    pub(in crate::ui) index: usize,
    /// Total number of hunks in the file.
    pub(in crate::ui) total_hunks: usize,
    /// 0-based starting row in the bar's painted row list.
    pub(in crate::ui) start_row: usize,
    /// Number of painted rows occupied by this hunk in this bar (`0` for omitted unified deletions).
    pub(in crate::ui) row_span: usize,
    /// Changed line count represented by this hunk.
    pub(in crate::ui) line_count: usize,
    /// Added line count in this hunk (for tooltips and ratios).
    pub(in crate::ui) added_lines: usize,
    /// Removed line count in this hunk (for tooltips and ratios).
    pub(in crate::ui) removed_lines: usize,
    /// Color category reflecting add/delete/mixed state.
    pub(in crate::ui) kind: HunkColorKind,
    /// Source line identifier matching [`crate::diff::HunkMark::anchor_line`] / `hunk_at`.
    pub(in crate::ui) target_line: u32,
    /// Source line shown in this bar's hover tooltip (side-specific in split mode).
    pub(in crate::ui) display_line: u32,
    /// 1-based viewport scroll row matching [`crate::diff::hunk_scroll_row`].
    pub(in crate::ui) target_row: u32,
    /// Highlighted line number on jump, matching [`crate::ui::app::events::hunk_reveal`].
    pub(in crate::ui) target_nav: Option<u32>,
}

/// Precomputed data for one vertical bar of the mini-map.
#[derive(Clone, Debug)]
pub(in crate::ui) struct MinimapBarData {
    /// Rasterized miniature code image (RGB line colors).
    pub(in crate::ui) image: Arc<egui::ColorImage>,
    /// Clickable hunk entries on this bar, ordered top to bottom.
    pub(in crate::ui) hunks: Vec<MinimapHunk>,
}

/// Complete asynchronously generated mini-map ready for painting.
#[derive(Clone, Debug)]
pub(in crate::ui) struct MinimapData {
    /// Monotonic revision used to upload GPU textures only when content changes.
    pub(in crate::ui) revision: u64,
    /// Single bar or dual split bars.
    pub(in crate::ui) mode: MinimapMode,
    /// Number of painted rows in the document this mini-map represents.
    pub(in crate::ui) total_rows: usize,
    /// One bar in [`MinimapMode::Single`]; `[left_base, right_change]` in [`MinimapMode::Split`].
    pub(in crate::ui) bars: Vec<MinimapBarData>,
}

/// Immutable, cheaply-cloned snapshot passed to the background mini-map thread.
#[derive(Clone, Debug)]
pub(in crate::ui) enum MinimapInput {
    Diff {
        parsed: Arc<ParsedDiff>,
        layout: DiffLayout,
        after_highlights: Option<Arc<Highlighted>>,
        before_highlights: Option<Arc<Highlighted>>,
    },
    File {
        lines: Arc<[String]>,
        colored: Option<Arc<Highlighted>>,
    },
}

/// Laid-out screen Y interval for one [`MinimapHunk`] on a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LaidOutHunk {
    pub(super) hunk_index: usize,
    pub(super) top: f32,
    pub(super) bottom: f32,
}

impl LaidOutHunk {
    pub(super) fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }
}

/// Builds a [`MinimapData`] off the UI thread, checking `cancel` cooperatively.
///
/// Returns `None` if cancelled before completion.
#[cfg(test)]
pub(in crate::ui) fn build_minimap(
    revision: u64,
    input: &MinimapInput,
    cancel: &AtomicBool,
) -> Option<MinimapData> {
    build_minimap_with_tick(revision, input, cancel, &mut || {}, Shade::Dark).map(|pair| pair.0)
}

/// Builds both layouts from the same hunk regions. Calls `on_tick` so the
/// caller can signal slow-progress state without polling on the UI thread.
pub(in crate::ui) fn build_minimap_with_tick<T>(
    revision: u64,
    input: &MinimapInput,
    cancel: &AtomicBool,
    on_tick: &mut T,
    shade: Shade,
) -> Option<(MinimapData, Option<MinimapData>)>
where
    T: FnMut(),
{
    if is_cancelled(cancel) {
        return None;
    }
    on_tick();
    match input {
        MinimapInput::Diff {
            parsed,
            layout,
            after_highlights,
            before_highlights,
        } => {
            let regions = hunk_regions_cancellable(&parsed.lines, cancel, on_tick)?;
            let new = after_highlights.as_deref();
            let unified = build_unified(revision, parsed, &regions, new, shade, cancel, on_tick)?;
            let split = build_split(
                revision,
                parsed,
                &regions,
                (new, before_highlights.as_deref()),
                shade,
                cancel,
                on_tick,
            )?;
            Some(match layout {
                DiffLayout::Unified => (unified, Some(split)),
                DiffLayout::Split => (split, Some(unified)),
            })
        }
        MinimapInput::File { lines, colored } => {
            build_file(revision, lines, colored.as_deref(), shade, cancel, on_tick)
                .map(|file| (file, None))
        }
    }
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn build_unified<T: FnMut()>(
    revision: u64,
    parsed: &ParsedDiff,
    regions: &[HunkRegion],
    after_highlights: Option<&Highlighted>,
    shade: Shade,
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<MinimapData> {
    let model = unified_model_cancellable(&parsed.lines, cancel, on_tick)?;
    let hunks = unified_hunks(regions, &model);
    let image = rasterize_rows(
        model.rows.len(),
        SINGLE_TEX_WIDTH,
        shade,
        cancel,
        on_tick,
        |row_idx| {
            let row = &model.rows[row_idx];
            let tokens = match row.kind {
                LineKind::Added | LineKind::Context => line_tokens(after_highlights, row.new_no),
                LineKind::HunkHeader | LineKind::Removed => &[],
            };
            RowVisual {
                kind: Some(row.kind),
                text: &row.text,
                tokens,
            }
        },
        |row_idx| {
            let row = &model.rows[row_idx];
            row.kind == LineKind::Added || !row.marks.is_empty()
        },
    )?;
    Some(MinimapData {
        revision,
        mode: MinimapMode::Single,
        total_rows: model.rows.len(),
        bars: vec![MinimapBarData {
            image: image.into(),
            hunks,
        }],
    })
}

fn build_split<T: FnMut()>(
    revision: u64,
    parsed: &ParsedDiff,
    regions: &[HunkRegion],
    sides: (Option<&Highlighted>, Option<&Highlighted>),
    shade: Shade,
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<MinimapData> {
    let (after_highlights, before_highlights) = sides;
    let (left_hunks, right_hunks) = split_hunks(regions);
    let left_image = rasterize_rows(
        parsed.rows.len(),
        SPLIT_TEX_WIDTH,
        shade,
        cancel,
        on_tick,
        |row_idx| {
            let row = &parsed.rows[row_idx];
            RowVisual {
                kind: row.left_kind,
                text: row.left_text.as_deref().unwrap_or(""),
                tokens: left_split_tokens(row, after_highlights, before_highlights),
            }
        },
        |row_idx| parsed.rows[row_idx].left_kind == Some(LineKind::Removed),
    )?;
    if is_cancelled(cancel) {
        return None;
    }
    on_tick();
    let right_image = rasterize_rows(
        parsed.rows.len(),
        SPLIT_TEX_WIDTH,
        shade,
        cancel,
        on_tick,
        |row_idx| {
            let row = &parsed.rows[row_idx];
            let is_hunk = matches!(row.left_kind, Some(LineKind::HunkHeader));
            RowVisual {
                kind: if is_hunk {
                    Some(LineKind::HunkHeader)
                } else {
                    row.right_kind
                },
                text: if is_hunk {
                    row.left_text.as_deref().unwrap_or("")
                } else {
                    row.right_text.as_deref().unwrap_or("")
                },
                tokens: if is_hunk {
                    &[]
                } else {
                    right_split_tokens(row, after_highlights)
                },
            }
        },
        |row_idx| parsed.rows[row_idx].right_kind == Some(LineKind::Added),
    )?;
    Some(MinimapData {
        revision,
        mode: MinimapMode::Split,
        total_rows: parsed.rows.len(),
        bars: vec![
            MinimapBarData {
                image: left_image.into(),
                hunks: left_hunks,
            },
            MinimapBarData {
                image: right_image.into(),
                hunks: right_hunks,
            },
        ],
    })
}

fn build_file<T: FnMut()>(
    revision: u64,
    lines: &[String],
    colored: Option<&Highlighted>,
    shade: Shade,
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<MinimapData> {
    let image = rasterize_rows(
        lines.len(),
        SINGLE_TEX_WIDTH,
        shade,
        cancel,
        on_tick,
        |row_idx| {
            let line_no = u32::try_from(row_idx).ok().map(|n| n.saturating_add(1));
            RowVisual {
                kind: Some(LineKind::Context),
                text: lines[row_idx].as_str(),
                tokens: line_tokens(colored, line_no),
            }
        },
        |_| false,
    )?;
    Some(MinimapData {
        revision,
        mode: MinimapMode::Single,
        total_rows: lines.len(),
        bars: vec![MinimapBarData {
            image: image.into(),
            hunks: Vec::new(),
        }],
    })
}

fn unified_hunks(regions: &[HunkRegion], model: &UnifiedModel) -> Vec<MinimapHunk> {
    let total_hunks = regions.len();
    regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            let (kind, row_span, line_count) = match (region.added_lines, region.removed_lines) {
                (added, removed) if added > 0 && removed > 0 => (
                    HunkColorKind::Modified { added, removed },
                    region.unified_len.max(1),
                    added.saturating_add(removed),
                ),
                (added, 0) if added > 0 => (
                    HunkColorKind::Add,
                    region.unified_len.max(added).max(1),
                    added,
                ),
                (0, removed) if removed > 0 => (HunkColorKind::Delete, 0, removed),
                _ => (HunkColorKind::Context, region.unified_len.max(1), 1),
            };
            let target_nav = model
                .rows
                .get(region.mark.unified_row)
                .and_then(|row| row.new_no);
            MinimapHunk {
                index,
                total_hunks,
                start_row: region.unified_start,
                row_span,
                line_count,
                added_lines: region.added_lines,
                removed_lines: region.removed_lines,
                kind,
                target_line: region.mark.anchor_line,
                display_line: region.mark.anchor_line,
                target_row: hunk_scroll_row(&region.mark, DiffLayout::Unified),
                target_nav,
            }
        })
        .collect()
}

fn split_hunks(regions: &[HunkRegion]) -> (Vec<MinimapHunk>, Vec<MinimapHunk>) {
    let total_hunks = regions.len();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        let target_row = hunk_scroll_row(&region.mark, DiffLayout::Split);
        let target_nav = Some(region.mark.anchor_line);
        if region.removed_lines > 0
            && let Some(start_row) = region.split_left_start
        {
            let span = region.split_left_len.max(region.removed_lines).max(1);
            left.push(MinimapHunk {
                index,
                total_hunks,
                start_row,
                row_span: span,
                line_count: region.removed_lines,
                added_lines: region.added_lines,
                removed_lines: region.removed_lines,
                kind: HunkColorKind::Delete,
                target_line: region.mark.anchor_line,
                display_line: region.split_left_line.unwrap_or(region.mark.anchor_line),
                target_row,
                target_nav,
            });
        }
        if region.added_lines > 0
            && let Some(start_row) = region.split_right_start
        {
            let span = region.split_right_len.max(region.added_lines).max(1);
            right.push(MinimapHunk {
                index,
                total_hunks,
                start_row,
                row_span: span,
                line_count: region.added_lines,
                added_lines: region.added_lines,
                removed_lines: region.removed_lines,
                kind: HunkColorKind::Add,
                target_line: region.mark.anchor_line,
                display_line: region.split_right_line.unwrap_or(region.mark.anchor_line),
                target_row,
                target_nav,
            });
        }
        if region.added_lines == 0 && region.removed_lines == 0 {
            let entry = MinimapHunk {
                index,
                total_hunks,
                start_row: region.mark.split_row,
                row_span: 1,
                line_count: 1,
                added_lines: 0,
                removed_lines: 0,
                kind: HunkColorKind::Context,
                target_line: region.mark.anchor_line,
                display_line: region.mark.anchor_line,
                target_row,
                target_nav,
            };
            left.push(entry.clone());
            right.push(entry);
        }
    }
    (left, right)
}

struct RowVisual<'a> {
    kind: Option<LineKind>,
    text: &'a str,
    tokens: &'a [TokenSpan],
}

fn rasterize_rows<'a, F, C, T>(
    total_rows: usize,
    width: usize,
    shade: Shade,
    cancel: &AtomicBool,
    on_tick: &mut T,
    row_at: F,
    is_changed: C,
) -> Option<egui::ColorImage>
where
    F: Fn(usize) -> RowVisual<'a>,
    C: Fn(usize) -> bool,
    T: FnMut(),
{
    let ground = bitmap_ground(shade);
    if total_rows == 0 || width == 0 {
        return Some(egui::ColorImage::new([1, 1], vec![ground]));
    }
    let chars_per_col = if width >= SINGLE_TEX_WIDTH { 2 } else { 3 };
    if total_rows <= MAX_TEX_ROWS {
        let double = total_rows <= DOUBLE_HEIGHT_ROW_LIMIT;
        let tex_height = if double { total_rows * 2 } else { total_rows };
        let mut pixels = vec![ground; width * tex_height];
        for row_idx in 0..total_rows {
            if row_idx % CANCEL_STRIDE == 0 {
                if is_cancelled(cancel) {
                    return None;
                }
                on_tick();
            }
            let visual = row_at(row_idx);
            let y = if double { row_idx * 2 } else { row_idx };
            let offset = y * width;
            paint_pixel_row(
                &mut pixels[offset..offset + width],
                &visual,
                chars_per_col,
                shade,
            );
            if double {
                let gap_bg = gap_row_color(visual.kind, shade);
                let gap_offset = (y + 1) * width;
                pixels[gap_offset..gap_offset + width].fill(gap_bg);
            }
        }
        return Some(egui::ColorImage::new([width, tex_height], pixels));
    }

    // Downsample large files into MAX_TEX_ROWS vertical buckets, preserving changed rows.
    let mut pixels = vec![ground; width * MAX_TEX_ROWS];
    for py in 0..MAX_TEX_ROWS {
        if py % CANCEL_STRIDE == 0 {
            if is_cancelled(cancel) {
                return None;
            }
            on_tick();
        }
        let start = (py * total_rows) / MAX_TEX_ROWS;
        let end = (((py + 1) * total_rows) / MAX_TEX_ROWS)
            .max(start + 1)
            .min(total_rows);
        let chosen = pick_bucket_row(start, end, &row_at, &is_changed, cancel, on_tick)?;
        let visual = row_at(chosen);
        let offset = py * width;
        paint_pixel_row(
            &mut pixels[offset..offset + width],
            &visual,
            chars_per_col,
            shade,
        );
    }
    Some(egui::ColorImage::new([width, MAX_TEX_ROWS], pixels))
}

fn pick_bucket_row<'a, F, C, T>(
    start: usize,
    end: usize,
    row_at: &F,
    is_changed: &C,
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<usize>
where
    F: Fn(usize) -> RowVisual<'a>,
    C: Fn(usize) -> bool,
    T: FnMut(),
{
    let mut first_non_empty = None;
    for (step, row_idx) in (start..end).enumerate() {
        if step > 0 && step % CANCEL_STRIDE == 0 {
            if is_cancelled(cancel) {
                return None;
            }
            on_tick();
        }
        if is_changed(row_idx) {
            return Some(row_idx);
        }
        if first_non_empty.is_none() && !row_at(row_idx).text.trim().is_empty() {
            first_non_empty = Some(row_idx);
        }
    }
    Some(first_non_empty.unwrap_or(start))
}

fn paint_pixel_row(
    dest: &mut [egui::Color32],
    visual: &RowVisual<'_>,
    chars_per_col: usize,
    shade: Shade,
) {
    let width = dest.len();
    let bg = row_bg_color(visual.kind, shade);
    let fallback_fg = row_fallback_fg(visual.kind, shade);
    dest.fill(bg);

    let max_visual_col = width.saturating_mul(chars_per_col);
    let mut visual_col = 0usize;
    let mut tok_idx = 0usize;
    let tokens = visual.tokens;

    for (byte_idx, ch) in visual.text.char_indices() {
        if visual_col >= max_visual_col {
            break;
        }
        if ch == '\t' {
            visual_col = visual_col.saturating_add(4);
            continue;
        }
        if !ch.is_whitespace() {
            let byte_u32 = u32::try_from(byte_idx).unwrap_or(u32::MAX);
            while tok_idx < tokens.len() && tokens[tok_idx].end <= byte_u32 {
                tok_idx += 1;
            }
            let fg = if let Some(tok) = tokens.get(tok_idx)
                && tok.start <= byte_u32
                && byte_u32 < tok.end
            {
                token_color(tok.kind, shade)
            } else {
                fallback_fg
            };
            let px_col = visual_col / chars_per_col;
            if let Some(pixel) = dest.get_mut(px_col) {
                *pixel = blend_color(bg, fg, FG_BLEND_ALPHA);
            }
        }
        visual_col = visual_col.saturating_add(1);
    }
}

fn row_bg_color(kind: Option<LineKind>, shade: Shade) -> egui::Color32 {
    match shade {
        Shade::Dark => match kind {
            Some(LineKind::Added) => BG_ADDED,
            Some(LineKind::Removed) => BG_REMOVED,
            Some(LineKind::HunkHeader) => BG_HUNK_HEADER,
            Some(LineKind::Context) => BG_SURFACE,
            None => BG_SPLIT_PAD,
        },
        Shade::Light => match kind {
            Some(LineKind::Added) => egui::Color32::from_rgb(220, 248, 228),
            Some(LineKind::Removed) => egui::Color32::from_rgb(255, 232, 230),
            Some(LineKind::HunkHeader) => egui::Color32::from_rgb(226, 236, 252),
            Some(LineKind::Context) => bitmap_ground(shade),
            None => egui::Color32::from_rgb(236, 238, 242),
        },
    }
}

fn gap_row_color(kind: Option<LineKind>, shade: Shade) -> egui::Color32 {
    let base = row_bg_color(kind, shade);
    blend_color(bitmap_ground(shade), base, GAP_DIM_ALPHA)
}

fn row_fallback_fg(kind: Option<LineKind>, shade: Shade) -> egui::Color32 {
    match shade {
        Shade::Dark => match kind {
            Some(LineKind::Added) => FG_ADDED,
            Some(LineKind::Removed) => FG_REMOVED,
            Some(LineKind::HunkHeader) => FG_HUNK_HEADER,
            Some(LineKind::Context) | None => FG_CONTEXT,
        },
        Shade::Light => match kind {
            Some(LineKind::Added) => egui::Color32::from_rgb(20, 90, 48),
            Some(LineKind::Removed) => egui::Color32::from_rgb(140, 40, 48),
            Some(LineKind::HunkHeader) => egui::Color32::from_rgb(40, 64, 120),
            Some(LineKind::Context) | None => egui::Color32::from_rgb(36, 41, 46),
        },
    }
}

fn blend_color(bg: egui::Color32, fg: egui::Color32, alpha: u16) -> egui::Color32 {
    let a = alpha.min(255);
    let inv = 255 - a;
    let mix = |b: u8, f: u8| -> u8 {
        let sum = u16::from(b) * inv + u16::from(f) * a + 127;
        u8::try_from(sum / 255).unwrap_or(u8::MAX)
    };
    egui::Color32::from_rgb(
        mix(bg.r(), fg.r()),
        mix(bg.g(), fg.g()),
        mix(bg.b(), fg.b()),
    )
}

use crate::ui::text_view::line_tokens;

fn left_split_tokens<'a>(
    row: &SplitRow,
    after_highlights: Option<&'a Highlighted>,
    before_highlights: Option<&'a Highlighted>,
) -> &'a [TokenSpan] {
    match row.left_kind {
        Some(LineKind::Removed) => line_tokens(before_highlights, row.left_no),
        Some(LineKind::Context) => before_highlights.map_or_else(
            || line_tokens(after_highlights, row.right_no),
            |hl| line_tokens(Some(hl), row.left_no),
        ),
        _ => &[],
    }
}

fn right_split_tokens<'a>(
    row: &SplitRow,
    after_highlights: Option<&'a Highlighted>,
) -> &'a [TokenSpan] {
    match row.right_kind {
        Some(LineKind::Added | LineKind::Context) => line_tokens(after_highlights, row.right_no),
        _ => &[],
    }
}

/// Converts a row count into `f32` without capping at `u16::MAX`.
pub(super) fn rows_f32(count: usize) -> f32 {
    narrow_f32(f64::from(u32::try_from(count).unwrap_or(u32::MAX)))
}

/// Height occupied by the mini-map content inside a rail of `track_height` points.
///
/// Short files cap per-line height at [`MAX_MINI_ROW_HEIGHT`] so they render as a crisp
/// miniature preview at the top while staying at least [`MIN_HUNK_HEIGHT`] tall so
/// 1–2 line and fully-deleted files remain clickable; longer files fill the entire rail.
pub(super) fn minimap_content_height(total_rows: usize, track_height: f32) -> f32 {
    if total_rows == 0 || track_height <= 0.0 {
        return 0.0;
    }
    let natural = rows_f32(total_rows) * MAX_MINI_ROW_HEIGHT;
    natural.max(MIN_HUNK_HEIGHT).min(track_height)
}

fn natural_hunk_height(hunk: &MinimapHunk, row_px: f32, effective_min: f32) -> f32 {
    // Unified deletions are a margin square on one review row, not a block of omitted lines.
    if matches!(hunk.kind, HunkColorKind::Delete) && hunk.row_span == 0 {
        return effective_min;
    }
    rows_f32(hunk.row_span) * row_px
}

struct BandPlan {
    heights: Vec<f32>,
    effective_min: f32,
}

/// Clickable band heights for one bar. Short bands grow to `min_height` unless the
/// track cannot hold that many minima, in which case every band stays at least
/// `effective_min`.
fn plan_bands(
    hunks: &[MinimapHunk],
    total_rows: usize,
    content_height: f32,
    min_height: f32,
) -> BandPlan {
    if hunks.is_empty() || total_rows == 0 || content_height <= 0.0 {
        return BandPlan {
            heights: Vec::new(),
            effective_min: 0.0,
        };
    }
    let count_f = rows_f32(hunks.len()).max(1.0);
    let effective_min = min_height.min(content_height / count_f);
    let row_px = content_height / rows_f32(total_rows).max(1.0);
    let mut heights: Vec<f32> = hunks
        .iter()
        .map(|hunk| {
            let natural = natural_hunk_height(hunk, row_px, effective_min);
            natural.max(effective_min).min(content_height)
        })
        .collect();

    // If the minima already fill the track, scale only the excess above `effective_min`.
    let total_h: f32 = heights.iter().sum();
    if total_h > content_height {
        let base_total = effective_min * count_f;
        let spare_avail = (content_height - base_total).max(0.0);
        let spare_wanted = (total_h - base_total).max(0.0);
        if spare_avail > 0.0 && spare_wanted > f32::EPSILON {
            let scale = (spare_avail / spare_wanted).clamp(0.0, 1.0);
            for height in &mut heights {
                *height = effective_min + (*height - effective_min).max(0.0) * scale;
            }
        } else {
            let uniform = content_height / count_f;
            heights.fill(uniform);
        }
    }
    BandPlan {
        heights,
        effective_min,
    }
}

/// Lays out every hunk on one mini-map bar with proportional height, a clickable minimum,
/// and non-overlapping screen intervals clamped inside `[content_top, content_top + content_height]`.
///
/// The single bar centers a short hunk on its line. Split bars use [`layout_split_bars`]
/// so a 3-line deletion and a 10-line addition that share a row flash from the same Y
/// without giving up the clickable minimum.
pub(super) fn layout_hunk_rects(
    hunks: &[MinimapHunk],
    total_rows: usize,
    content_top: f32,
    content_height: f32,
    min_height: f32,
) -> Vec<LaidOutHunk> {
    if hunks.is_empty() || total_rows == 0 || content_height <= 0.0 {
        return Vec::new();
    }
    let content_bottom = content_top + content_height;
    let row_px = content_height / rows_f32(total_rows).max(1.0);
    let plan = plan_bands(hunks, total_rows, content_height, min_height);

    // Place each hunk on its lines, centered when the clickable minimum is taller
    // than the span. The single bar has no paired column to stay aligned with.
    let mut laid: Vec<LaidOutHunk> = hunks
        .iter()
        .zip(&plan.heights)
        .enumerate()
        .map(|(hunk_index, (hunk, &height))| {
            let natural_top = content_top + rows_f32(hunk.start_row.min(total_rows)) * row_px;
            let natural_span_h = rows_f32(hunk.row_span) * row_px;
            let ideal_top = if height > natural_span_h {
                natural_top + (natural_span_h - height) * 0.5
            } else {
                natural_top
            };
            let max_top = (content_bottom - height).max(content_top);
            let top = ideal_top.clamp(content_top, max_top);
            LaidOutHunk {
                hunk_index,
                top,
                bottom: top + height,
            }
        })
        .collect();

    // Forward pass: resolve overlaps downward.
    for idx in 1..laid.len() {
        let prev_bottom = laid[idx - 1].bottom;
        if laid[idx].top < prev_bottom {
            let height = laid[idx].height();
            laid[idx].top = prev_bottom;
            laid[idx].bottom = prev_bottom + height;
        }
    }

    // Backward pass: pull back inside `content_bottom` without introducing overlaps.
    if let Some(last) = laid.last_mut()
        && last.bottom > content_bottom
    {
        let height = last.height();
        last.bottom = content_bottom;
        last.top = (content_bottom - height).max(content_top);
        for idx in (0..laid.len().saturating_sub(1)).rev() {
            let next_top = laid[idx + 1].top;
            if laid[idx].bottom > next_top {
                let height = laid[idx].height();
                laid[idx].bottom = next_top;
                laid[idx].top = (next_top - height).max(content_top);
            }
        }
    }

    laid
}

struct SplitSlot {
    side: usize,
    hunk_index: usize,
    start_row: usize,
    height: f32,
    effective_min: f32,
    top: f32,
    bottom: f32,
}

/// Lays out the base and change bars together.
///
/// A paired replacement shares one start row and not one span. Centering each
/// bar on its own span lifts the shorter side. Clipping each bar at the next
/// start row keeps the tops aligned but shrinks a one-line edit on a long file
/// to a fraction of a pixel, so the hit test misses it.
///
/// Regions are walked once. A region is pushed down by the most room either bar
/// needs in order to keep the previous band's height, and that same push is
/// added on both bars. The track is fit by one shared pull from the clickable
/// minimum, not from the taller natural span, so a 10-line side does not lift
/// the 3-line side. Anything still past the track is clipped at the bottom.
pub(super) fn layout_split_bars(
    left: &[MinimapHunk],
    right: &[MinimapHunk],
    total_rows: usize,
    content_top: f32,
    content_height: f32,
    min_height: f32,
) -> (Vec<LaidOutHunk>, Vec<LaidOutHunk>) {
    if total_rows == 0 || content_height <= 0.0 {
        return (Vec::new(), Vec::new());
    }
    let content_bottom = content_top + content_height;
    let row_px = content_height / rows_f32(total_rows).max(1.0);
    let left_plan = plan_bands(left, total_rows, content_height, min_height);
    let right_plan = plan_bands(right, total_rows, content_height, min_height);
    let row_top = |start_row: usize| content_top + rows_f32(start_row.min(total_rows)) * row_px;

    let mut by_region: BTreeMap<usize, Vec<SplitSlot>> = BTreeMap::new();
    push_split_slots(&mut by_region, 0, left, &left_plan);
    push_split_slots(&mut by_region, 1, right, &right_plan);
    let mut groups: Vec<Vec<SplitSlot>> = by_region.into_values().collect();

    let mut prev_bottom = [content_top, content_top];
    for group in &mut groups {
        let push = group.iter().fold(0.0_f32, |push, slot| {
            push.max(prev_bottom[slot.side] - row_top(slot.start_row))
        });
        let push = push.max(0.0);
        for slot in group {
            let top = row_top(slot.start_row) + push;
            slot.top = top;
            slot.bottom = top + slot.height;
            prev_bottom[slot.side] = slot.bottom;
        }
    }

    let mut limit = content_bottom;
    for group in groups.iter_mut().rev() {
        let pull = group.iter().fold(0.0_f32, |pull, slot| {
            let need = slot.height.min(slot.effective_min);
            pull.max((slot.top + need - limit).max(0.0))
        });
        let mut next_limit = content_bottom;
        for slot in group {
            slot.top = (slot.top - pull).max(content_top);
            let bottom = (slot.top + slot.height).min(content_bottom).min(limit);
            slot.bottom = bottom.max(slot.top);
            next_limit = next_limit.min(slot.top);
        }
        limit = next_limit;
    }

    let mut left_laid = Vec::with_capacity(left.len());
    let mut right_laid = Vec::with_capacity(right.len());
    for group in groups {
        for slot in group {
            let laid = LaidOutHunk {
                hunk_index: slot.hunk_index,
                top: slot.top,
                bottom: slot.bottom,
            };
            if slot.side == 0 {
                left_laid.push(laid);
            } else {
                right_laid.push(laid);
            }
        }
    }
    left_laid.sort_by_key(|item| item.hunk_index);
    right_laid.sort_by_key(|item| item.hunk_index);
    (left_laid, right_laid)
}

fn push_split_slots(
    by_region: &mut BTreeMap<usize, Vec<SplitSlot>>,
    side: usize,
    hunks: &[MinimapHunk],
    plan: &BandPlan,
) {
    for (hunk_index, (hunk, &height)) in hunks.iter().zip(&plan.heights).enumerate() {
        by_region.entry(hunk.index).or_default().push(SplitSlot {
            side,
            hunk_index,
            start_row: hunk.start_row,
            height,
            effective_min: plan.effective_min,
            top: 0.0,
            bottom: 0.0,
        });
    }
}

/// Maps a screen Y position inside the mini-map content area to a 1-based viewport row.
pub(super) fn row_for_y(
    y: f32,
    content_top: f32,
    content_height: f32,
    total_rows: usize,
) -> Option<u32> {
    if total_rows == 0 || content_height <= 0.0 {
        return None;
    }
    let fraction = ((y - content_top) / content_height).clamp(0.0, 1.0);
    let max_idx = u32::try_from(total_rows.saturating_sub(1)).unwrap_or(u32::MAX);
    let idx = clamped_u32(fraction * rows_f32(total_rows));
    Some(idx.min(max_idx).saturating_add(1))
}

/// Maps a screen Y position inside the mini-map content area to a document fraction in `0.0..=1.0`.
pub(super) fn fraction_for_y(y: f32, content_top: f32, content_height: f32) -> f32 {
    if content_height <= 0.0 {
        return 0.0;
    }
    ((y - content_top) / content_height).clamp(0.0, 1.0)
}

/// Computes the screen Y interval of the visible viewport lens over the mini-map from
/// code-row fractions in `0.0..=1.0`.
pub(super) fn viewport_band(
    top_frac: f32,
    bottom_frac: f32,
    content_top: f32,
    content_height: f32,
) -> Option<(f32, f32)> {
    if content_height <= 0.0 || !top_frac.is_finite() || !bottom_frac.is_finite() {
        return None;
    }
    let top_clamped = top_frac.clamp(0.0, 1.0);
    let bottom_clamped = bottom_frac.clamp(top_clamped, 1.0);
    let min_lens = 12.0f32.min(content_height);
    let mut top = content_top + top_clamped * content_height;
    let mut bottom = content_top + bottom_clamped * content_height;
    if bottom - top < min_lens {
        let mid = f32::midpoint(top, bottom);
        top = (mid - min_lens * 0.5).clamp(content_top, content_top + content_height - min_lens);
        bottom = top + min_lens;
    }
    Some((top, bottom))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to finite 0.0..=u32::MAX before narrowing to u32"
)]
fn clamped_u32(value: f32) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let capped = f64::from(value).floor().min(f64::from(u32::MAX));
    capped as u32
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::diff::DiffLayout;
    use crate::diff::parse_unified;

    use super::BG_ADDED;
    use super::BG_REMOVED;
    use super::BG_SURFACE;
    use super::HunkColorKind;
    use super::MIN_HUNK_HEIGHT;
    use super::MinimapHunk;
    use super::MinimapInput;
    use super::MinimapMode;
    use super::build_minimap;
    use super::layout_hunk_rects;
    use super::layout_split_bars;
    use super::minimap_content_height;
    use super::row_for_y;
    use super::viewport_band;

    fn sample_diff() -> Arc<crate::diff::ParsedDiff> {
        let diff = "\
@@ -1,12 +1,14 @@
 fn main() {
     let a = 1;
+    let added_one = 10;
+    let added_two = 20;
     let b = 2;
-    let gone_one = 3;
-    let gone_two = 4;
-    let gone_three = 5;
     let c = 6;
-    let old_val = 7;
+    let new_val = 8;
+    let extra_val = 9;
+    let extra_two = 10;
     let d = 11;
 }
";
        Arc::new(parse_unified(diff))
    }

    #[test]
    fn unified_minimap_includes_all_hunks_with_add_delete_and_mixed_colors() {
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            1,
            &MinimapInput::Diff {
                parsed: sample_diff(),
                layout: DiffLayout::Unified,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("minimap builds");
        assert_eq!(data.mode, MinimapMode::Single);
        assert_eq!(data.bars.len(), 1);
        let hunks = &data.bars[0].hunks;
        assert_eq!(hunks.len(), 3);
        assert_eq!(hunks[0].kind, HunkColorKind::Add);
        assert_eq!(hunks[0].line_count, 2);
        assert_eq!(hunks[0].row_span, 2);
        assert_eq!(hunks[1].kind, HunkColorKind::Delete);
        assert_eq!(hunks[1].line_count, 3);
        assert_eq!(hunks[1].row_span, 0);
        assert_eq!(
            hunks[2].kind,
            HunkColorKind::Modified {
                added: 3,
                removed: 1,
            }
        );
        assert_eq!(hunks[2].line_count, 4);
        assert_eq!(hunks[2].row_span, 3);
    }

    #[test]
    fn split_minimap_turns_into_two_bars_with_deletes_on_left_and_adds_on_right() {
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            2,
            &MinimapInput::Diff {
                parsed: sample_diff(),
                layout: DiffLayout::Split,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("split minimap builds");
        assert_eq!(data.mode, MinimapMode::Split);
        assert_eq!(data.bars.len(), 2);

        let left_hunks = &data.bars[0].hunks;
        let right_hunks = &data.bars[1].hunks;
        // Left bar has the pure-delete hunk (3 lines) and the delete side of the replace hunk (1 line).
        assert_eq!(left_hunks.len(), 2);
        assert!(left_hunks.iter().all(|h| h.kind == HunkColorKind::Delete));
        assert_eq!(left_hunks[0].line_count, 3);
        assert_eq!(left_hunks[1].line_count, 1);

        // Right bar has the pure-add hunk (2 lines) and the add side of the replace hunk (3 lines).
        assert_eq!(right_hunks.len(), 2);
        assert!(right_hunks.iter().all(|h| h.kind == HunkColorKind::Add));
        assert_eq!(right_hunks[0].line_count, 2);
        assert_eq!(right_hunks[1].line_count, 3);

        // Replacement hunk shares the same start_row on both bars, while each bar's
        // display_line reflects its own side (Base old_no vs Change new_no).
        assert_eq!(left_hunks[1].start_row, right_hunks[1].start_row);
        assert_eq!(left_hunks[1].display_line, 8);
        assert_eq!(right_hunks[1].display_line, 7);
    }

    #[test]
    fn split_uneven_replacement_stays_top_aligned_when_min_height_expands_the_short_side() {
        // 200 context lines, then -3/+10, then 190 context lines.
        // Split rows: 200 + max(3, 10) + 190 = 400. At a 600px track that is
        // 1.5px per row, so 3 lines (4.5px) grow to the 8px minimum and 10
        // lines (15px) do not.
        let mut diff = String::from("@@ -1,393 +1,400 @@\n");
        for i in 0..200 {
            let _ = writeln!(diff, " head {i}");
        }
        for i in 0..3 {
            let _ = writeln!(diff, "-old {i}");
        }
        for i in 0..10 {
            let _ = writeln!(diff, "+new {i}");
        }
        for i in 0..190 {
            let _ = writeln!(diff, " tail {i}");
        }
        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            9,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Split,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("split minimap builds");
        let left = &data.bars[0].hunks;
        let right = &data.bars[1].hunks;
        assert_eq!(left.len(), 1);
        assert_eq!(right.len(), 1);
        assert_eq!(left[0].row_span, 3);
        assert_eq!(right[0].row_span, 10);
        assert_eq!(left[0].start_row, right[0].start_row);
        assert_eq!(data.total_rows, 400);

        let content_h = minimap_content_height(data.total_rows, 600.0);
        assert!((content_h - 600.0).abs() < 0.01);
        let row_px = content_h / super::rows_f32(data.total_rows);
        assert!(
            super::rows_f32(left[0].row_span) * row_px < MIN_HUNK_HEIGHT,
            "the short side must be under the clickable minimum"
        );
        assert!(
            super::rows_f32(right[0].row_span) * row_px > MIN_HUNK_HEIGHT,
            "the long side must keep its natural height"
        );

        let natural_top = super::rows_f32(left[0].start_row) * row_px;
        let (left_start, right_start) = layout_split_bars(
            left,
            right,
            data.total_rows,
            0.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        assert!((left_start[0].top - natural_top).abs() < 0.05);
        assert!((right_start[0].top - natural_top).abs() < 0.05);
        assert!((left_start[0].top - right_start[0].top).abs() < 0.05);
        assert!((left_start[0].height() - MIN_HUNK_HEIGHT).abs() < 0.05);
        assert!((right_start[0].height() - 10.0 * row_px).abs() < 0.05);

        // Centering each bar on its own span is the offset the arrival flash showed.
        let centered = |hunks: &[MinimapHunk]| {
            layout_hunk_rects(hunks, data.total_rows, 0.0, content_h, MIN_HUNK_HEIGHT)
        };
        let offset = (centered(left)[0].top - centered(right)[0].top).abs();
        assert!(
            offset > 1.0,
            "centered layout should still separate the pair, offset={offset}"
        );
    }

    #[test]
    fn split_min_height_yields_instead_of_sliding_the_paired_hunk() {
        let hunk = |index, start_row, row_span| MinimapHunk {
            index,
            total_hunks: 2,
            start_row,
            row_span,
            line_count: row_span,
            added_lines: row_span,
            removed_lines: row_span,
            kind: HunkColorKind::Delete,
            target_line: 1,
            display_line: 1,
            target_row: 1,
            target_nav: Some(1),
        };
        // 1.5px per row. A 1-line band expands to 8px and would cover the
        // replacement four rows later if that band were clipped. Both bars
        // take the same push so the 8px target survives and the pair stays aligned.
        let left = [hunk(0, 40, 1), hunk(1, 44, 3)];
        let right = [hunk(1, 44, 10)];
        let total_rows = 400;
        let content_h = 600.0;
        let row_px = content_h / super::rows_f32(total_rows);
        let (left_laid, right_laid) =
            layout_split_bars(&left, &right, total_rows, 0.0, content_h, MIN_HUNK_HEIGHT);
        let pushed_pair = super::rows_f32(40) * row_px + MIN_HUNK_HEIGHT;
        assert!((left_laid[0].height() - MIN_HUNK_HEIGHT).abs() < 0.05);
        assert!((left_laid[0].bottom - left_laid[1].top).abs() < 0.05);
        assert!((left_laid[1].top - pushed_pair).abs() < 0.05);
        assert!((right_laid[0].top - pushed_pair).abs() < 0.05);
        assert!((right_laid[0].height() - 10.0 * row_px).abs() < 0.05);

        // Near the bottom, pull both bars up by the clickable minimum. The
        // 10-line side must not drag the 3-line side further up.
        let end = total_rows - 4;
        let (left_end, right_end) = layout_split_bars(
            &[hunk(0, end, 3)],
            &[hunk(0, end, 10)],
            total_rows,
            0.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        let fitted = content_h - MIN_HUNK_HEIGHT;
        assert!((left_end[0].top - fitted).abs() < 0.05);
        assert!((right_end[0].top - fitted).abs() < 0.05);
        assert!((left_end[0].height() - MIN_HUNK_HEIGHT).abs() < 0.05);
        assert!(right_end[0].height() + 0.05 >= MIN_HUNK_HEIGHT);
        assert!(right_end[0].bottom <= content_h + 0.01);
        assert!(right_end[0].height() + 0.05 < 10.0 * row_px);
    }

    #[test]
    fn split_close_hunks_on_a_long_file_stay_clickable_and_aligned() {
        let hunk = |index, start_row, row_span| MinimapHunk {
            index,
            total_hunks: 2,
            start_row,
            row_span,
            line_count: row_span,
            added_lines: row_span,
            removed_lines: 0,
            kind: HunkColorKind::Add,
            target_line: 1,
            display_line: 1,
            target_row: 1,
            target_nav: Some(1),
        };
        // 0.3px per row. Two edits two rows apart, and a -3/+10 with one
        // context line after the block, used to be clipped below 1px.
        let total_rows = 2000;
        let content_h = 600.0;
        let (left, right) = layout_split_bars(
            &[hunk(0, 100, 1), hunk(1, 102, 1)],
            &[hunk(0, 100, 1), hunk(1, 102, 1)],
            total_rows,
            0.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        assert!(left[0].height() + 0.05 >= MIN_HUNK_HEIGHT);
        assert!(left[1].height() + 0.05 >= MIN_HUNK_HEIGHT);
        assert!((left[0].top - right[0].top).abs() < 0.05);
        assert!((left[1].top - right[1].top).abs() < 0.05);
        assert!(left[0].bottom <= left[1].top + 0.01);

        let (left, right) = layout_split_bars(
            &[hunk(0, 200, 3), hunk(1, 211, 1)],
            &[hunk(0, 200, 10), hunk(1, 211, 1)],
            total_rows,
            0.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        assert!((left[0].top - right[0].top).abs() < 0.05);
        assert!((left[1].top - right[1].top).abs() < 0.05);
        assert!(left[0].height() + 0.05 >= MIN_HUNK_HEIGHT);
        assert!(right[0].height() + 0.05 >= MIN_HUNK_HEIGHT);
        assert!(left[0].bottom <= left[1].top + 0.01);

        let end = total_rows - 2;
        let (left, right) = layout_split_bars(
            &[hunk(0, end, 1)],
            &[hunk(0, end, 2)],
            total_rows,
            0.0,
            content_h,
            MIN_HUNK_HEIGHT,
        );
        let fitted = content_h - MIN_HUNK_HEIGHT;
        assert!((left[0].top - fitted).abs() < 0.05);
        assert!((right[0].top - fitted).abs() < 0.05);
        assert!((left[0].height() - MIN_HUNK_HEIGHT).abs() < 0.05);
        assert!((right[0].height() - MIN_HUNK_HEIGHT).abs() < 0.05);
    }

    #[test]
    fn bitmap_reflects_syntax_and_diff_line_colors() {
        let diff = "\
@@ -1,3 +1,3 @@
 fn keep() {}
-let old = 1;
+let new = 2;
";
        let parsed = Arc::new(parse_unified(diff));
        let new_hl = crate::highlight::highlight_source("lib.rs", "fn keep() {}\nlet new = 2;\n")
            .map(Arc::new);
        let old_hl = crate::highlight::highlight_source("lib.rs", "fn keep() {}\nlet old = 1;\n")
            .map(Arc::new);
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            3,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Split,
                after_highlights: new_hl,
                before_highlights: old_hl,
            },
            &cancel,
        )
        .expect("split minimap builds");

        let left_img = &data.bars[0].image;
        let right_img = &data.bars[1].image;
        let w = left_img.size[0];
        // Row 1 is at texel row 2 (double height mode for <= 512 rows).
        // Trailing whitespace past the code text keeps the diff background color.
        assert_eq!(left_img.pixels[2 * w + (w - 1)], BG_REMOVED);
        assert_eq!(right_img.pixels[2 * w + (w - 1)], BG_ADDED);
        // Leading token pixels are colored differently from the plain row background.
        assert_ne!(left_img.pixels[2 * w], BG_REMOVED);
        assert_ne!(right_img.pixels[2 * w], BG_ADDED);
        // Row 0 is context: trailing pixel is surface, leading keyword pixel is colored.
        assert_eq!(left_img.pixels[w - 1], BG_SURFACE);
        assert_ne!(left_img.pixels[0], BG_SURFACE);
    }

    #[test]
    fn light_shade_paints_light_diff_backgrounds() {
        let diff = "\
@@ -1,3 +1,3 @@
 fn keep() {}
-let old = 1;
+let new = 2;
";
        let parsed = Arc::new(parse_unified(diff));
        let cancel = AtomicBool::new(false);
        let (data, _) = super::build_minimap_with_tick(
            3,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Split,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
            &mut || {},
            crate::ui::appearance::Shade::Light,
        )
        .expect("split minimap builds");
        let left_img = &data.bars[0].image;
        let right_img = &data.bars[1].image;
        let w = left_img.size[0];
        let removed = left_img.pixels[2 * w + (w - 1)];
        let added = right_img.pixels[2 * w + (w - 1)];
        let context = left_img.pixels[w - 1];
        assert_ne!(removed, BG_REMOVED);
        assert_ne!(added, BG_ADDED);
        assert_ne!(context, BG_SURFACE);
        assert!(
            removed.r() > 200 && removed.g() > 180,
            "removed ground should be light red, got {removed:?}"
        );
        assert!(
            added.g() > added.r() && added.g() > 200,
            "added ground should be light green, got {added:?}"
        );
        assert!(
            context.r() > 200 && context.g() > 200 && context.b() > 200,
            "context ground should be light, got {context:?}"
        );
    }

    #[test]
    fn cancelled_minimap_returns_none() {
        let cancel = AtomicBool::new(true);
        let result = build_minimap(
            1,
            &MinimapInput::Diff {
                parsed: sample_diff(),
                layout: DiffLayout::Unified,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        );
        assert!(result.is_none());
    }

    #[test]
    fn large_file_downsamples_and_preserves_hunk_minimum_clickable_height() {
        let mut diff = String::from("@@ -1,2000 +1,2022 @@\n");
        for i in 0..500 {
            let _ = writeln!(diff, " line {i}");
        }
        // Small 1-line addition hunk.
        diff.push_str("+let tiny = 1;\n");
        for i in 500..1500 {
            let _ = writeln!(diff, " line {i}");
        }
        // Large 21-line addition hunk.
        for j in 0..21 {
            let _ = writeln!(diff, "+let big_{j} = {j};");
        }
        for i in 1500..2000 {
            let _ = writeln!(diff, " line {i}");
        }

        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            4,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Unified,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("large diff minimap builds");

        assert!(data.bars[0].image.size[1] <= super::MAX_TEX_ROWS);
        let hunks = &data.bars[0].hunks;
        assert_eq!(hunks.len(), 2);

        let content_h = minimap_content_height(data.total_rows, 600.0);
        assert!((content_h - 600.0).abs() < 0.01);
        let laid = layout_hunk_rects(hunks, data.total_rows, 0.0, content_h, MIN_HUNK_HEIGHT);
        assert_eq!(laid.len(), 2);
        // Tiny 1-line hunk gets at least MIN_HUNK_HEIGHT so it stays clickable.
        assert!(laid[0].height() >= MIN_HUNK_HEIGHT - 0.01);
        // 21-line hunk in 2022 rows is ~6.2px natural, also >= MIN_HUNK_HEIGHT.
        assert!(laid[1].height() >= MIN_HUNK_HEIGHT - 0.01);
        assert!(laid[0].bottom <= laid[1].top + 0.01);
    }

    #[test]
    fn hunk_height_scales_with_line_count_above_minimum() {
        let make_hunk = |index, start_row, line_count| MinimapHunk {
            index,
            total_hunks: 2,
            start_row,
            row_span: line_count,
            line_count,
            added_lines: line_count,
            removed_lines: 0,
            kind: HunkColorKind::Add,
            target_line: u32::try_from(start_row + 1).unwrap(),
            display_line: u32::try_from(start_row + 1).unwrap(),
            target_row: u32::try_from(start_row + 1).unwrap(),
            target_nav: Some(u32::try_from(start_row + 1).unwrap()),
        };
        let hunks = [make_hunk(0, 10, 1), make_hunk(1, 50, 40)];
        let laid = layout_hunk_rects(&hunks, 200, 0.0, 600.0, MIN_HUNK_HEIGHT);
        assert_eq!(laid.len(), 2);
        assert!((laid[0].height() - MIN_HUNK_HEIGHT).abs() < 0.01);
        // 40 / 200 * 600 = 120px, much taller than the 1-line hunk.
        assert!((laid[1].height() - 120.0).abs() < 0.01);
        assert!(laid[1].height() > laid[0].height() * 10.0);
    }

    #[test]
    fn unified_large_pure_deletion_stays_bounded_and_preserves_following_hunk_position() {
        let mut diff = String::from("@@ -1,130 +1,32 @@\n");
        for i in 0..10 {
            let _ = writeln!(diff, " before {i}");
        }
        // 100 deleted lines omitted from UnifiedModel::rows.
        for i in 0..100 {
            let _ = writeln!(diff, "-gone {i}");
        }
        for i in 0..20 {
            let _ = writeln!(diff, " after {i}");
        }
        diff.push_str("+tail add 1\n+tail add 2\n");

        let parsed = Arc::new(parse_unified(&diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            7,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Unified,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("unified minimap builds");
        let hunks = &data.bars[0].hunks;
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].kind, HunkColorKind::Delete);
        assert_eq!(hunks[0].row_span, 0);

        let content_h = minimap_content_height(data.total_rows, 300.0);
        let laid = layout_hunk_rects(hunks, data.total_rows, 0.0, content_h, MIN_HUNK_HEIGHT);
        // A large omitted deletion is one margin square, so it stays at the clickable
        // minimum instead of growing into a block over the following context lines.
        assert!((laid[0].height() - MIN_HUNK_HEIGHT).abs() < 0.01);
        // Following hunk stays aligned with its actual row near the bottom of the file.
        let row_px = content_h / super::rows_f32(data.total_rows);
        let expected_tail_top = super::rows_f32(hunks[1].start_row) * row_px;
        assert!(
            (laid[1].top - expected_tail_top).abs() <= MIN_HUNK_HEIGHT,
            "tail hunk drifted from actual row: top={} expected={expected_tail_top}",
            laid[1].top
        );
    }

    #[test]
    fn crowded_adjacent_hunks_never_overlap_or_overflow_track() {
        let hunks: Vec<MinimapHunk> = (0..120)
            .map(|i| MinimapHunk {
                index: i,
                total_hunks: 120,
                start_row: i * 2,
                row_span: 1,
                line_count: 1,
                added_lines: 1,
                removed_lines: 0,
                kind: HunkColorKind::Add,
                target_line: u32::try_from(i * 2 + 1).unwrap(),
                display_line: u32::try_from(i * 2 + 1).unwrap(),
                target_row: u32::try_from(i * 2 + 1).unwrap(),
                target_nav: Some(u32::try_from(i * 2 + 1).unwrap()),
            })
            .collect();
        let laid = layout_hunk_rects(&hunks, 300, 10.0, 400.0, MIN_HUNK_HEIGHT);
        assert_eq!(laid.len(), 120);
        for item in &laid {
            assert!(item.top >= 10.0 - 0.01);
            assert!(item.bottom <= 410.0 + 0.01);
            assert!(item.height() >= 1.0);
        }
        for pair in laid.windows(2) {
            assert!(
                pair[0].bottom <= pair[1].top + 0.05,
                "hunks overlapped: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn ultra_crowded_hunks_exceeding_pixel_height_never_collapse_to_zero() {
        let hunks: Vec<MinimapHunk> = (0..150)
            .map(|i| MinimapHunk {
                index: i,
                total_hunks: 150,
                start_row: i * 3,
                row_span: if i % 10 == 0 { 20 } else { 1 },
                line_count: if i % 10 == 0 { 20 } else { 1 },
                added_lines: if i % 10 == 0 { 20 } else { 1 },
                removed_lines: 0,
                kind: HunkColorKind::Add,
                target_line: u32::try_from(i * 3 + 1).unwrap(),
                display_line: u32::try_from(i * 3 + 1).unwrap(),
                target_row: u32::try_from(i * 3 + 1).unwrap(),
                target_nav: Some(u32::try_from(i * 3 + 1).unwrap()),
            })
            .collect();
        let laid = layout_hunk_rects(&hunks, 600, 10.0, 100.0, MIN_HUNK_HEIGHT);
        assert_eq!(laid.len(), 150);
        for item in &laid {
            assert!(item.top >= 10.0 - 0.01);
            assert!(item.bottom <= 110.0 + 0.01);
            assert!(
                item.height() > 0.5,
                "early hunk collapsed to zero height: {item:?}"
            );
        }
        for pair in laid.windows(2) {
            assert!(pair[0].bottom <= pair[1].top + 0.05);
        }
    }

    #[test]
    fn short_and_fully_deleted_files_keep_minimum_clickable_content_height() {
        assert!((minimap_content_height(1, 400.0) - MIN_HUNK_HEIGHT).abs() < 0.01);
        assert!((minimap_content_height(2, 400.0) - MIN_HUNK_HEIGHT).abs() < 0.01);
        assert!((minimap_content_height(1, 5.0) - 5.0).abs() < 0.01);
    }

    #[test]
    fn unified_replacement_hunk_stays_the_height_of_the_added_rows() {
        let hunks = [MinimapHunk {
            index: 0,
            total_hunks: 1,
            start_row: 20,
            row_span: 4,
            line_count: 44,
            added_lines: 4,
            removed_lines: 40,
            kind: HunkColorKind::Modified {
                added: 4,
                removed: 40,
            },
            target_line: 21,
            display_line: 21,
            target_row: 21,
            target_nav: Some(21),
        }];
        let laid = layout_hunk_rects(&hunks, 200, 0.0, 600.0, MIN_HUNK_HEIGHT);
        assert_eq!(laid.len(), 1);
        // 4 / 200 * 600 = 12. The 40 deleted lines do not add height above the additions.
        assert!((laid[0].height() - 12.0).abs() < 0.01);
    }

    #[test]
    fn unified_deletion_stays_a_context_row_with_a_margin_chip() {
        let diff = "\
@@ -1,2 +1,1 @@
-deleted line
 unindented_code();
";
        let parsed = Arc::new(parse_unified(diff));
        let cancel = AtomicBool::new(false);
        let data = build_minimap(
            8,
            &MinimapInput::Diff {
                parsed,
                layout: DiffLayout::Unified,
                after_highlights: None,
                before_highlights: None,
            },
            &cancel,
        )
        .expect("minimap builds");
        let hunks = &data.bars[0].hunks;
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].kind, HunkColorKind::Delete);
        assert_eq!(hunks[0].removed_lines, 1);
        assert_eq!(hunks[0].row_span, 0);
        let img = &data.bars[0].image;
        let width = img.size[0];
        // The After line that carries the deletion square stays a context row.
        assert_eq!(img.pixels[width - 1], BG_SURFACE);
        assert_ne!(img.pixels[0], BG_REMOVED);
    }

    #[test]
    fn row_for_y_and_viewport_band_clamp_within_track() {
        assert_eq!(row_for_y(0.0, 0.0, 500.0, 100), Some(1));
        assert_eq!(row_for_y(500.0, 0.0, 500.0, 100), Some(100));
        assert_eq!(row_for_y(250.0, 0.0, 500.0, 100), Some(51));
        assert_eq!(row_for_y(0.0, 0.0, 500.0, 0), None);

        let (top, bottom) = viewport_band(0.25, 0.35, 10.0, 400.0).unwrap();
        assert!((top - 110.0).abs() < 0.01);
        assert!((bottom - 150.0).abs() < 0.01);
    }

    #[test]
    fn file_minimap_builds_single_bar_with_no_hunks() {
        let lines: Arc<[String]> = Arc::from(["fn alpha() {}".to_owned(), "let x = 1;".to_owned()]);
        let colored =
            crate::highlight::highlight_source("a.rs", "fn alpha() {}\nlet x = 1;").map(Arc::new);
        let cancel = AtomicBool::new(false);
        let data = build_minimap(5, &MinimapInput::File { lines, colored }, &cancel)
            .expect("file minimap builds");
        assert_eq!(data.mode, MinimapMode::Single);
        assert_eq!(data.total_rows, 2);
        assert_eq!(data.bars.len(), 1);
        assert_eq!(data.bars[0].hunks.len(), 0);
    }
}
