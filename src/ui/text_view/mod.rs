//! Diff and file text: selection, scroll, syntax color, and the hunk bar.

use super::Center;
use super::Cmd;
use super::CodeState;
use super::DiffMode;
use super::FileHighlights;
use super::IdentHit;
use super::Session;
use crate::diff::LineKind;
use crate::diff::ParsedDiff;
use crate::diff::SplitRow;
use crate::diff::UnifiedRow;
use crate::highlight::Highlighted;
use crate::highlight::TokenSpan;
use crate::symbols::SymbolIndex;
use deletions::deletion_gutter_extra;
use deletions::paint_deletion_marks;
use deletions::show_deletion_frame;
use document::code_row_fraction_at_y;
use document::draft_target;
use document::note_layout;
use document::paint_block_strip;
use document::paint_loose_notes;
use document::remember_scroll;
use document::scroll_document;
use pointer::PointerFrame;
use pointer::pointer_frame;
use row::paint_row;
use wheel::CodeWheel;

mod cells;
mod deletions;
mod document;
mod gap_close;
mod hover;
mod idents;
mod input;
mod pointer;
mod row;
mod selection;
mod sticky;
#[cfg(test)]
mod tests;
mod wheel;
mod wrap;

pub(super) use cells::PaneFrame;
#[cfg(test)]
pub(super) use cells::line_at;
pub(super) use cells::painted_cells;
pub(super) use hover::DragState;
pub(super) use hover::HoverAnchor;
pub(super) use hover::HoverHit;
pub(super) use hover::ScrollActivity;
pub(super) use hover::ToolbarState;
pub(super) use hover::anchored_underline;
pub(super) use hover::finish_hover;
pub(super) use hover::relocated_token;
pub(super) use hover::settle_hover;
pub(super) use hover::toolbar_underline_name;
pub(in crate::ui) use idents::column_byte;
#[cfg(test)]
pub(super) use pointer::ClickKind;
#[cfg(test)]
pub(super) use pointer::JumpModifier;
pub(super) use pointer::ctrl_or_cmd;
#[cfg(test)]
pub(super) use pointer::jump_modifiers;
#[cfg(test)]
pub(super) use pointer::pointer_wants_jump;
pub(in crate::ui) use row::code_job;
pub(in crate::ui) use row::token_color;
#[cfg(test)]
pub(super) use selection::range_text;
pub(super) use selection::selected_text;
pub(super) use selection::selection_nonempty;
#[cfg(test)]
pub(super) use selection::span_selection;
pub(super) use wrap::CodeWrap;
pub(in crate::ui) use wrap::LineWrap;
pub(in crate::ui) use wrap::wrap_scroll_offset;

pub(super) const ROW_H: f32 = 18.0;
pub(super) const GUTTER_W: f32 = 68.0;
pub(super) const CODE_SIZE: f32 = 13.0;
pub(super) const SPLIT_GAP: f32 = 6.0;
/// Gutter marks (`+`, `-`, the line number) start this far from the pane edge.
const GUTTER_MARK_X: f32 = 4.0;
/// Soft halo of the Zen split-pane frame, painted outside the pane.
const FOCUS_GLOW: f32 = 4.0;
/// Bright line of that frame.
const FOCUS_LINE: f32 = 2.0;
pub(super) const HOVER_PAD: f32 = 6.0;

/// Whole code rows fitting inside `viewport`, or `None` when not yet measured.
///
/// `placed` is the last document layout and its vertical scroll. Wrapped rows
/// are taller than [`ROW_H`], so a page step counts those strips.
pub(in crate::ui) fn visible_line_count(
    viewport: Option<egui::Rect>,
    placed: Option<(&super::viewer::ViewerLayout, f32)>,
) -> Option<u32> {
    let rect = viewport?;
    if let Some((layout, scroll_y)) = placed {
        let count = source_rows_in_view(layout, scroll_y, rect.height());
        if count > 0 {
            return Some(count);
        }
    }
    let lines = super::kit::floor_u32(rect.height() / ROW_H);
    (lines > 0).then_some(lines)
}

fn source_rows_in_view(layout: &super::viewer::ViewerLayout, scroll_y: f32, height: f32) -> u32 {
    let bottom = scroll_y + height;
    let mut count = 0u32;
    for placed in &layout.strips {
        let strip_bottom = placed.y + placed.height;
        if strip_bottom <= scroll_y || placed.y >= bottom {
            continue;
        }
        if matches!(placed.strip, super::viewer::Strip::Code { .. }) {
            count = count.saturating_add(1);
        }
    }
    count
}

pub(super) struct PaintEnv<'a> {
    code: &'a mut CodeState,
    pointer: PointerFrame,
    line: Option<u32>,
    line_side: Option<u8>,
    index: Option<&'a SymbolIndex>,
    tab_id: u64,
    occurrence: Option<&'a str>,
    /// Resolved names of the hovered symbol, in the open file.
    symbol_marks: &'a [crate::symbols::SymbolMark],
    /// Kept marks. A range that is also hovered keeps this color.
    pin_washes: &'a [super::PinWash],
    /// Pins in this review, so the menu can clear one or all of them.
    pins: &'a [super::SymbolPin],
    gutter_span: Option<(u8, u32, u32)>,
    /// 0..1 extra brightness on the current-line border. 1 is a fresh arrival
    /// or the middle of a jump. 0 is the quieter resting outline.
    pulse: f32,
    /// Optional `(side, line, intensity)` border that flashes and fades out after switching layouts.
    nav_line_pulse: Option<(Option<u8>, u32, f32)>,
    /// Optional active split-diff pane (`Some(0)` left/base, `Some(1)` right/review) whose border
    /// is highlighted during Zen split navigation.
    nav_split_focus: Option<u8>,
    scroll: Option<crate::ui::ScrollRequest>,
    split_ratio: f32,
    /// `0.0` hides the left pane. `1.0` is the resting split. The open stops there.
    split_reveal: f32,
    divider_drag: SplitDividerState,
    divider: &'a mut Option<egui::Rect>,
    track: &'a mut Option<egui::Rect>,
    find_hits: &'a [super::find::TextHit],
    find_active: Option<usize>,
    find_frame: &'a mut Option<PaneFrame>,
    /// Extra gutter width reserved for deletion marks. Zero in split and file view.
    gutter_extra: f32,
    open_deletion: &'a mut Option<usize>,
    deletion_popup: &'a mut Option<egui::Rect>,
    notes: super::notes::NoteUi<'a>,
    /// Hover toolbar from the previous frame. A wheel over it still scrolls the code.
    hover_bar: Option<egui::Rect>,
    /// Find bar painted this frame. Pins start below it.
    find_bar: Option<egui::Rect>,
    /// Code viewport from the previous frame, used to recognize the scrollbars.
    prior_viewport: Option<egui::Rect>,
    minimap: Option<&'a super::minimap::MinimapData>,
    minimap_load_state: super::minimap::MinimapLoadState,
    active_hunk_line: u32,
    /// `0.0..=1.0` arrival highlight on `active_hunk_line`. Zero means the flash has faded.
    hunk_flash: f32,
    chrome: CenterChrome,
    line_wrap: LineWrap,
    wrap: wrap::WrapPlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SplitDividerState {
    Idle,
    Dragging,
}

/// Chrome above the code rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CenterChrome {
    /// Path, view buttons, notes, and the hunk bar.
    Full,
    /// Diff or file rows alone. Zen Fullscreen uses this.
    Code,
}

pub(super) struct CenterPaint<'a> {
    pub(super) session: Option<&'a Session>,
    pub(super) mode: &'a mut DiffMode,
    pub(super) scroll: Option<crate::ui::ScrollRequest>,
    pub(super) pulse: f32,
    pub(super) nav_line_pulse: Option<(Option<u8>, u32, f32)>,
    pub(super) nav_split_focus: Option<u8>,
    pub(super) code: &'a mut CodeState,
    pub(super) split_ratio: f32,
    pub(super) divider_drag: SplitDividerState,
    pub(super) divider: &'a mut Option<egui::Rect>,
    pub(super) track: &'a mut Option<egui::Rect>,
    pub(super) cmds: &'a mut Vec<Cmd>,
    pub(super) tab_id: u64,
    pub(super) occurrence: Option<&'a str>,
    pub(super) symbol_marks: &'a [crate::symbols::SymbolMark],
    pub(super) pin_washes: &'a [super::PinWash],
    pub(super) pins: &'a [super::SymbolPin],
    pub(super) gutter_span: Option<(u8, u32, u32)>,
    pub(super) hunk_at: u32,
    pub(super) hunk_index: Option<usize>,
    pub(super) note_count: usize,
    pub(super) find_hits: &'a [super::find::TextHit],
    pub(super) find_active: Option<usize>,
    pub(super) find_frame: &'a mut Option<PaneFrame>,
    pub(super) open_deletion: &'a mut Option<usize>,
    pub(super) deletion_popup: &'a mut Option<egui::Rect>,
    pub(super) notes: super::notes::NoteUi<'a>,
    /// Hover toolbar rect. The wheel over it belongs to the code scroll.
    pub(super) hover_bar: Option<egui::Rect>,
    /// Find bar painted this frame, so pins sit below it.
    pub(super) find_bar: Option<egui::Rect>,
    pub(super) minimap_load_state: super::minimap::MinimapLoadState,
    pub(super) hunk_flash: f32,
    /// Hunk source line the mini-map flash is lighting. Ignored when `hunk_flash` is zero.
    pub(super) minimap_flash_line: u32,
    pub(super) chrome: CenterChrome,
    pub(super) line_wrap: LineWrap,
}

pub(super) struct Span<'a> {
    kind: Option<LineKind>,
    no: Option<u32>,
    text: &'a str,
    nav_line: Option<u32>,
    tokens: &'a [TokenSpan],
}

#[derive(Clone, Copy)]
pub(super) enum HighlightSide {
    Old,
    New,
}

fn paint_center_header(
    ui: &mut egui::Ui,
    center: &Center,
    mode: &mut DiffMode,
    note_count: usize,
    cmds: &mut Vec<Cmd>,
) {
    ui.horizontal_wrapped(|ui| match center {
        Center::Diff { path, fallback, .. } => {
            ui.monospace(path);
            ui.label("diff");
            if *fallback {
                ui.label("Loaded with git.");
            }
            ui.selectable_value(mode, DiffMode::Unified, "Unified");
            ui.selectable_value(mode, DiffMode::Split, "Split");
            if ui.button("Note on this file").clicked() {
                cmds.push(Cmd::FileNote);
            }
        }
        Center::File {
            path, truncated, ..
        } => {
            ui.monospace(path);
            ui.label("Read only");
            if *truncated {
                ui.label("Showing the first 1 MB.");
            }
            if ui.button("Note on this file").clicked() {
                cmds.push(Cmd::FileNote);
            }
        }
        Center::None => {
            ui.label("No file selected");
        }
    });
    if ui.button(format!("Notes ({note_count})")).clicked() {
        cmds.push(Cmd::ToggleNotes);
    }
}

fn paint_center_body(
    ui: &mut egui::Ui,
    session: &Session,
    mode: DiffMode,
    hunk_at: u32,
    hunk_index: Option<usize>,
    cmds: &mut Vec<Cmd>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    match &session.center {
        Center::None => {
            env.code.viewport = None;
            env.code.sticky_rects = sticky::no_pins();
            env.code.gap_close_reveal = None;
            ui.label("Pick a changed file, or open one from the file list.");
            None
        }
        Center::Diff {
            id,
            path,
            parsed,
            cache,
            ..
        } => {
            if let Some(message) = crate::diff::empty_diff_message(parsed) {
                env.code.viewport = None;
                env.code.sticky_rects = sticky::no_pins();
                env.code.gap_close_reveal = None;
                ui.label(message);
                paint_loose_notes(ui, *id, path, env);
                return None;
            }
            if env.chrome == CenterChrome::Full
                && let Some(note) = &parsed.note
            {
                ui.label(note);
            }
            let diff_layout = if mode == DiffMode::Split {
                crate::diff::DiffLayout::Split
            } else {
                crate::diff::DiffLayout::Unified
            };
            if env.chrome == CenterChrome::Full {
                crate::ui::app::events::hunk_bar(
                    ui,
                    parsed,
                    cache,
                    crate::ui::app::events::HunkBarFocus {
                        current: hunk_at,
                        index: hunk_index,
                        layout: diff_layout,
                        split_focus: env.nav_split_focus,
                    },
                    cmds,
                );
            }
            let empty_scopes = crate::scope_headers::SideScopes::default();
            let scopes = open_scopes(session, path, &empty_scopes);
            show_diff(
                ui,
                *id,
                path,
                parsed,
                cache,
                diff_layout,
                DiffHighlights {
                    new_side: side(session.highlights.as_ref(), path, HighlightSide::New),
                    old_side: side(session.highlights.as_ref(), path, HighlightSide::Old),
                },
                scopes,
                cmds,
                env,
            )
        }
        Center::File {
            id,
            path,
            lines,
            cache,
            ..
        } => {
            let empty_scopes = crate::scope_headers::SideScopes::default();
            let scopes = open_scopes(session, path, &empty_scopes);
            show_file(
                ui,
                *id,
                path,
                lines,
                cache,
                side(session.highlights.as_ref(), path, HighlightSide::New),
                scopes,
                cmds,
                env,
            )
        }
    }
}

pub(super) fn paint_center(ui: &mut egui::Ui, view: CenterPaint<'_>) -> Option<IdentHit> {
    let CenterPaint {
        session,
        mode,
        scroll,
        pulse,
        nav_line_pulse,
        nav_split_focus,
        code,
        split_ratio,
        divider_drag,
        divider,
        track,
        cmds,
        tab_id,
        occurrence,
        symbol_marks,
        pin_washes,
        pins,
        gutter_span,
        hunk_at,
        hunk_index,
        note_count,
        find_hits,
        find_active,
        find_frame,
        open_deletion,
        deletion_popup,
        notes,
        hover_bar,
        find_bar,
        minimap_load_state,
        hunk_flash,
        minimap_flash_line,
        chrome,
        line_wrap,
    } = view;
    let prior_viewport = code.viewport;
    *notes.edit_id = None;
    *deletion_popup = None;
    *find_frame = None;
    let Some(session) = session else {
        clear_closed_center(ui, code);
        return None;
    };
    code.geoms.clear();
    code.deletion_marks.clear();
    code.frame.scrolled = false;
    code.viewport = None;
    // The header can switch Unified / Split before this column returns.
    // Keep this frame on the layout already on screen. Later frames open the
    // left pane, or close it, while the scroll lands on the same row.
    let (paint_mode, reveal) = painted_split(*mode, code.split_reveal);
    if chrome == CenterChrome::Full {
        paint_center_header(ui, &session.center, mode, note_count, cmds);
    }
    reset_code_for_view(code, view_key(session, paint_mode), open_deletion);
    let mut env = PaintEnv {
        code,
        pointer: pointer_frame(ui.ctx()),
        line: session.highlight_line,
        line_side: session.highlight_side,
        index: session.index_ready.then_some(&session.index),
        pulse,
        nav_line_pulse,
        nav_split_focus,
        scroll,
        split_ratio,
        split_reveal: reveal,
        divider_drag,
        divider,
        track,
        tab_id,
        occurrence,
        symbol_marks,
        pin_washes,
        pins,
        gutter_span,
        find_hits,
        find_active,
        find_frame,
        gutter_extra: 0.0,
        open_deletion,
        deletion_popup,
        notes,
        hover_bar,
        find_bar,
        prior_viewport,
        minimap: session.minimap.as_ref(),
        minimap_load_state,
        active_hunk_line: if hunk_flash > 0.0 {
            minimap_flash_line
        } else {
            0
        },
        hunk_flash,
        chrome,
        line_wrap,
        wrap: wrap::WrapPlan::scroll(),
    };
    paint_center_body(ui, session, paint_mode, hunk_at, hunk_index, cmds, &mut env)
}

/// Split and unified of one path are the same document. Anything else is not.
fn same_diff_document(prev: &str, next: &str) -> bool {
    match (diff_document_path(prev), diff_document_path(next)) {
        (Some(prev), Some(next)) => prev == next,
        _ => false,
    }
}

fn diff_document_path(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("diff:")?;
    rest.strip_suffix(":split")
        .or_else(|| rest.strip_suffix(":unified"))
}

/// Layout to paint, and how far the left pane is open.
///
/// `stored` of `None` is the resting width for `draw_mode`. A stored value
/// keeps the split rows on screen while the left pane shrinks away.
fn painted_split(draw_mode: DiffMode, stored: Option<f32>) -> (DiffMode, f32) {
    let reveal = stored.unwrap_or(if draw_mode == DiffMode::Split {
        1.0
    } else {
        0.0
    });
    let mode = if draw_mode == DiffMode::Split || reveal > 0.0 {
        DiffMode::Split
    } else {
        DiffMode::Unified
    };
    (mode, reveal)
}

/// A new file or layout starts with a clear selection and no leftover mini-map scroll.
fn clear_closed_center(ui: &mut egui::Ui, code: &mut CodeState) {
    code.geoms.clear();
    code.deletion_marks.clear();
    code.viewport = None;
    code.sticky_rects = sticky::no_pins();
    code.gap_close_reveal = None;
    empty_state(ui);
}

fn reset_code_for_view(code: &mut CodeState, drawn: String, open_deletion: &mut Option<usize>) {
    if code.view_key == drawn {
        return;
    }
    // The close finishes by renaming this key from split to unified. That frame
    // still needs the reveal to copy the split offset. A different file does not.
    if !same_diff_document(&code.view_key, &drawn) {
        code.gap_close_reveal = None;
    }
    code.view_key = drawn;
    code.selection = None;
    code.focused = false;
    code.deletion_marks.clear();
    code.pending_minimap_scroll = None;
    *open_deletion = None;
}

pub(super) fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a repository.");
    ui.label("Drop a folder here, type a path above, or use Browse.");
}

fn update_diff_viewport(
    ui: &egui::Ui,
    viewport: Option<egui::Rect>,
    diff_layout: crate::diff::DiffLayout,
    env: &mut PaintEnv<'_>,
) {
    let Some(viewport) = viewport else {
        *env.track = None;
        *env.divider = None;
        return;
    };
    if diff_layout == crate::diff::DiffLayout::Split {
        const SPLIT_DIVIDER_HALF_W: f32 = 6.0;
        const DIVIDER_MIN_LEFT: f32 = 40.0;
        let columns = split_columns(viewport.width(), env.split_ratio, env.split_reveal);
        let frame = PaneFrame::split_gap(viewport, columns.left, columns.gap);
        *env.find_frame = Some(frame);
        let x = viewport.left() + columns.left + columns.gap * 0.5;
        let divider_rect = egui::Rect::from_min_max(
            egui::pos2(x - SPLIT_DIVIDER_HALF_W, viewport.top()),
            egui::pos2(x + SPLIT_DIVIDER_HALF_W, viewport.bottom()),
        )
        .intersect(viewport);
        *env.track = Some(viewport);
        let dragging = env.divider_drag == SplitDividerState::Dragging;
        let show_grip = columns.left >= DIVIDER_MIN_LEFT || dragging;
        *env.divider = show_grip.then_some(divider_rect);
        if show_grip {
            paint_split_grip(ui, viewport, divider_rect, x, env);
        }
        if let Some(side) = env.nav_split_focus {
            let index = usize::from(side);
            let pin = env.code.sticky_rects[index].map(|rect| {
                // The pin area is opened under `push_id(side)`.
                (
                    rect,
                    crate::ui::sticky_scope::pin_layer_id(ui.scope_id().with(side)),
                )
            });
            let focused = frame.pane(side);
            let other = frame.pane(1 - side);
            paint_split_focus(
                ui,
                focus_clip_rect(viewport, focused, other),
                viewport,
                focused,
                pin,
            );
        }
    } else {
        *env.find_frame = Some(PaneFrame::unified(viewport));
        *env.track = None;
        *env.divider = None;
    }
}

fn paint_split_grip(
    ui: &egui::Ui,
    viewport: egui::Rect,
    divider_rect: egui::Rect,
    x: f32,
    env: &PaintEnv<'_>,
) {
    let dragging = env.divider_drag == SplitDividerState::Dragging;
    let hovered = !dragging
        && env.pointer.pos.is_some_and(|pos| {
            divider_rect.contains(pos) && env.hover_bar.is_none_or(|bar| !bar.contains(pos))
        });
    if dragging || hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let (line_width, line_color, grip_color) = if dragging {
        (
            2.5,
            egui::Color32::from_rgb(110, 175, 255),
            egui::Color32::from_rgb(150, 205, 255),
        )
    } else if hovered {
        (
            2.0,
            egui::Color32::from_gray(175),
            egui::Color32::from_gray(215),
        )
    } else {
        (
            1.0,
            egui::Color32::from_gray(96),
            egui::Color32::from_gray(135),
        )
    };
    ui.painter().vline(
        x,
        viewport.y_range(),
        egui::Stroke::new(line_width, line_color),
    );
    let grip =
        egui::Rect::from_center_size(egui::pos2(x, viewport.center().y), egui::vec2(4.0, 28.0));
    if viewport.height() >= 48.0 {
        ui.painter()
            .rect_filled(grip, egui::CornerRadius::same(2), grip_color);
    }
}

/// Clip that lets the outside stroke enter the split gap and stops it at the other pane.
fn focus_clip_rect(viewport: egui::Rect, focused: egui::Rect, other: egui::Rect) -> egui::Rect {
    let mut clip = viewport;
    if focused.center().x <= other.center().x {
        clip.max.x = clip.max.x.min(other.left());
    } else {
        clip.min.x = clip.min.x.max(other.right());
    }
    clip
}

fn paint_split_focus(
    ui: &egui::Ui,
    clip: egui::Rect,
    viewport: egui::Rect,
    pane_rect: egui::Rect,
    pin: Option<(egui::Rect, egui::LayerId)>,
) {
    // The code panel is under the Zen HUD. A full-pane stroke on the pin's
    // foreground layer would also paint across that HUD, because the pin area
    // is kept above it. Redraw only the band the pin covers.
    let frame = focus_frame_rect(pane_rect, viewport);
    let panel = ui.painter().with_clip_rect(clip);
    paint_focus_strokes(&panel, frame);
    let Some((pin_rect, layer)) = pin else {
        return;
    };
    let visual = frame.expand(FOCUS_GLOW).intersect(clip);
    let band = egui::Rect::from_x_y_ranges(visual.x_range(), pin_rect.y_range());
    let painter = ui.ctx().layer_painter(layer).with_clip_rect(band);
    paint_focus_strokes(&painter, frame);
}

/// Rectangle whose outside stroke is the focus frame.
///
/// The stroke sits in the split gap, and the painter clips it at the other
/// pane so a narrow gap cannot carry it onto that pane's marks. A pane edge
/// that is flush with the viewport keeps the stroke in the empty padding
/// before those marks. The other edges use the same outside stroke and fall
/// back into the pane only far enough to stay visible when the viewport clips
/// them.
fn focus_frame_rect(pane: egui::Rect, viewport: egui::Rect) -> egui::Rect {
    let pull = |room: f32, max_inward: f32| {
        let short = FOCUS_GLOW - room;
        if short <= 0.5 {
            0.0
        } else {
            short.min(max_inward)
        }
    };
    // Leave the bright line short of the mark origin, with room for a glyph
    // that paints a little left of its cell.
    let mark_clearance = (GUTTER_MARK_X - FOCUS_LINE).max(0.0);
    let mut left = pull(pane.left() - viewport.left(), mark_clearance);
    let mut right = pull(viewport.right() - pane.right(), FOCUS_GLOW);
    let mut top = pull(pane.top() - viewport.top(), FOCUS_GLOW);
    let mut bottom = pull(viewport.bottom() - pane.bottom(), FOCUS_GLOW);
    fit_pulls(&mut left, &mut right, pane.width());
    fit_pulls(&mut top, &mut bottom, pane.height());
    egui::Rect::from_min_max(
        egui::pos2(pane.left() + left, pane.top() + top),
        egui::pos2(pane.right() - right, pane.bottom() - bottom),
    )
}

/// Shrink opposing pulls so a short pane still keeps a positive frame.
fn fit_pulls(start: &mut f32, end: &mut f32, size: f32) {
    let room = (size - 1.0).max(0.0);
    let total = *start + *end;
    if total > room && total > 0.0 {
        let scale = room / total;
        *start *= scale;
        *end *= scale;
    }
}

fn paint_focus_strokes(painter: &egui::Painter, frame: egui::Rect) {
    painter.rect_stroke(
        frame,
        FOCUS_GLOW,
        egui::Stroke::new(
            FOCUS_GLOW,
            egui::Color32::from_rgba_unmultiplied(92, 162, 255, 42),
        ),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        frame,
        3.0,
        egui::Stroke::new(
            FOCUS_LINE,
            egui::Color32::from_rgba_unmultiplied(110, 175, 255, 220),
        ),
        egui::StrokeKind::Outside,
    );
}

/// Returns the screen rect for the left (`0`) or right (`1`) pane of a resting split diff.
#[cfg(test)]
pub(super) fn split_pane_rect(viewport: egui::Rect, split_ratio: f32, side: u8) -> egui::Rect {
    let inner = (viewport.width() - SPLIT_GAP).max(1.0);
    let left_w = split_left_width(inner, split_ratio);
    if side == 0 {
        egui::Rect::from_min_max(
            viewport.left_top(),
            egui::pos2(
                (viewport.left() + left_w).min(viewport.right()),
                viewport.bottom(),
            ),
        )
    } else {
        egui::Rect::from_min_max(
            egui::pos2(
                (viewport.left() + left_w + SPLIT_GAP).min(viewport.right()),
                viewport.top(),
            ),
            viewport.right_bottom(),
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct DiffHighlights<'a> {
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
}

struct MinimapRailGeometry<'a> {
    map_rect: egui::Rect,
    reveal: f32,
    viewport: Option<egui::Rect>,
    offset: Option<egui::Vec2>,
    layout: &'a super::viewer::ViewerLayout,
    total_rows: usize,
}

fn open_scopes<'a>(
    session: &'a Session,
    path: &str,
    empty: &'a crate::scope_headers::SideScopes,
) -> &'a crate::scope_headers::SideScopes {
    session
        .scope_cache
        .as_ref()
        .filter(|cached| cached.path == path)
        .map_or(empty, |cached| &cached.scopes)
}

#[expect(
    clippy::too_many_arguments,
    reason = "threads the diff model, cached scopes, and paint environment into the pin overlay"
)]
fn pinned_diff_rect(
    ui: &mut egui::Ui,
    layout: &super::viewer::ViewerLayout,
    offset: Option<egui::Vec2>,
    viewport: Option<egui::Rect>,
    unified: Option<&crate::diff::UnifiedModel>,
    rows: &[SplitRow],
    scopes: &crate::scope_headers::SideScopes,
    highlights: DiffHighlights<'_>,
    env: &PaintEnv<'_>,
    cmds: &mut Vec<Cmd>,
) -> sticky::PinStack {
    let body = if let Some(model) = unified {
        sticky::DiffBody::Unified(model)
    } else {
        sticky::DiffBody::Split(rows)
    };
    let split = unified.is_none().then_some(sticky::SplitPins {
        ratio: env.split_ratio,
        reveal: env.split_reveal,
        review_inset: env
            .wrap
            .text_inset(wrap::WrapSpan::Side(1), env.gutter_extra),
    });
    sticky::paint_diff_scopes(
        ui,
        layout,
        offset,
        viewport,
        body,
        &scopes.old,
        &scopes.new,
        env.gutter_extra,
        sticky::PinColors {
            old: highlights.old_side,
            new: highlights.new_side,
        },
        env.find_bar,
        split,
        cmds,
    )
}

fn file_wrap(ui: &egui::Ui, mode: LineWrap, pane: f32) -> wrap::WrapPlan {
    wrap::measure(ui, mode, pane, wrap::PaneKind::Single { gutter_extra: 0.0 })
}

/// Code width wrap measures against. The mini-map rail grows with the split
/// animation, so a split wrap uses the resting rail instead of this frame's.
fn wrap_pane_width(available: egui::Rect, layout: crate::diff::DiffLayout, live_width: f32) -> f32 {
    if layout != crate::diff::DiffLayout::Split {
        return live_width;
    }
    split_code_and_minimap(available, super::minimap::rail_width(1.0))
        .1
        .width()
}

fn diff_code_rects<'a>(
    ui: &egui::Ui,
    env: &mut PaintEnv<'_>,
    layout: crate::diff::DiffLayout,
    parsed: &'a ParsedDiff,
    cache: &'a super::DiffCache,
) -> (
    egui::Rect,
    egui::Rect,
    Option<egui::Rect>,
    wrap::WrapLines<'a>,
) {
    let available = ui.available_rect_before_wrap();
    let (full_rect, code_rect, map_rect) =
        split_code_and_minimap(available, super::minimap::rail_width(env.split_reveal));
    let pane = wrap_pane_width(available, layout, code_rect.width());
    let lines = diff_wrap_lines(ui, env, layout, parsed, cache, pane);
    env.wrap = env.wrap.paint_in(code_rect.width());
    (full_rect, code_rect, map_rect, lines)
}

fn diff_wrap_lines<'a>(
    ui: &egui::Ui,
    env: &mut PaintEnv<'_>,
    layout: crate::diff::DiffLayout,
    parsed: &'a ParsedDiff,
    cache: &'a super::DiffCache,
    pane: f32,
) -> wrap::WrapLines<'a> {
    let split = layout == crate::diff::DiffLayout::Split;
    // The pane animation changes clip widths. Wrap stays on the resting
    // split so row heights do not reflow on every frame of that move.
    let kind = if split {
        wrap::PaneKind::Split {
            ratio: env.split_ratio,
            reveal: 1.0,
            gutter_extra: 0.0,
        }
    } else {
        wrap::PaneKind::Single {
            gutter_extra: env.gutter_extra,
        }
    };
    env.wrap = wrap::measure(ui, env.line_wrap, pane, kind);
    if split {
        wrap::WrapLines::Split(&parsed.rows)
    } else {
        wrap::WrapLines::Unified(&cache.unified.rows)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrows the precomputed diff cache, highlight sides, and mutable paint environment"
)]
pub(super) fn show_diff(
    ui: &mut egui::Ui,
    center_id: u64,
    path: &str,
    parsed: &ParsedDiff,
    cache: &super::DiffCache,
    diff_layout: crate::diff::DiffLayout,
    highlights: DiffHighlights<'_>,
    scopes: &crate::scope_headers::SideScopes,
    cmds: &mut Vec<Cmd>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let split = diff_layout == crate::diff::DiffLayout::Split;
    let unified = (!split).then_some(&cache.unified);
    clear_stale_deletion(unified, env);
    env.gutter_extra = deletions::review_gutter_inset(
        deletion_gutter_extra(ui, &cache.unified),
        split.then_some(env.split_reveal),
    );
    let (layout_kind, mapped) = if split {
        (super::LayoutKind::Split, &cache.mapped_split)
    } else {
        (super::LayoutKind::Unified, &cache.mapped_unified)
    };
    let total_rows = mapped.rows.len();
    let salt = format!("diff:{}:{path}:{split}", env.tab_id);
    let (full_rect, code_rect, map_rect, lines) =
        diff_code_rects(ui, env, diff_layout, parsed, cache);
    let gaps = split.then_some((parsed.rows.as_slice(), env.split_reveal));
    let layout = note_layout(center_id, layout_kind, path, mapped, lines, gaps, env);
    let gap_y = gap_scroll_y(ui, env, path, parsed, cache, &layout, layout_kind);
    let scroll = env.scroll;
    let scroll_target = draft_target(&layout, env);
    let minimap_scroll = env.code.pending_minimap_scroll.take();
    let mut code_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("code-pane", &salt))
            .max_rect(code_rect),
    );
    let (hit, viewport, offset) = scroll_document(
        &mut code_ui,
        &salt,
        &layout,
        document::DocumentScroll {
            jump: scroll,
            draft: scroll_target,
            minimap: minimap_scroll,
            total_rows,
            horizontal: document::horizontal_scroll(env.wrap),
            gap_y,
        },
        CodeWheel {
            hover_bar: env.hover_bar,
            sticky: env.code.sticky_rects,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| {
            paint_diff_strip(
                ui,
                path,
                placed,
                parsed,
                unified,
                highlights,
                diff_layout,
                env,
            )
        },
    );
    remember_scroll(env.code, viewport, offset);
    env.code.sticky_rects = pinned_diff_rect(
        ui,
        &layout,
        offset,
        viewport,
        unified,
        &parsed.rows,
        scopes,
        highlights,
        env,
        cmds,
    );
    update_diff_viewport(ui, viewport, diff_layout, env);
    if let Some(map_rect) = map_rect {
        paint_minimap_rail(
            ui,
            &MinimapRailGeometry {
                map_rect,
                reveal: env.split_reveal,
                viewport,
                offset,
                layout: &layout,
                total_rows,
            },
            env,
            cmds,
        );
    }
    ui.advance_cursor_after_rect(full_rect);
    if let Some(deleted) = show_open_deletion_popup(ui, path, unified, env) {
        return Some(deleted);
    }
    hit
}

fn clear_stale_deletion(unified: Option<&crate::diff::UnifiedModel>, env: &mut PaintEnv<'_>) {
    let Some(model) = unified else {
        return;
    };
    let stale = env
        .open_deletion
        .is_some_and(|index| model.marks.get(index).is_none());
    if stale {
        *env.open_deletion = None;
    }
}

fn gap_scroll_y(
    ui: &egui::Ui,
    env: &mut PaintEnv<'_>,
    path: &str,
    parsed: &ParsedDiff,
    cache: &super::DiffCache,
    layout: &super::viewer::ViewerLayout,
    kind: super::LayoutKind,
) -> Option<f32> {
    match kind {
        super::LayoutKind::Split => gap_scroll_split(env, &parsed.rows, layout),
        super::LayoutKind::Unified => gap_scroll_unified(ui, env, path, parsed, cache, layout),
        super::LayoutKind::File | super::LayoutKind::LooseNotes => None,
    }
}

/// Split wrap used while the pane was closing.
///
/// The unified frame measures a single column. Rebuilding the last split
/// layout from that plan would change wrapped deletion heights and move the
/// scroll offset.
fn split_wrap_plan(ui: &egui::Ui, env: &PaintEnv<'_>) -> wrap::WrapPlan {
    let available = ui.available_rect_before_wrap();
    let pane = wrap_pane_width(available, crate::diff::DiffLayout::Split, 0.0);
    wrap::measure(
        ui,
        env.line_wrap,
        pane,
        wrap::PaneKind::Split {
            ratio: env.split_ratio,
            reveal: 1.0,
            gutter_extra: 0.0,
        },
    )
}

fn gap_motion_lands(env: &PaintEnv<'_>) -> bool {
    env.scroll
        .is_some_and(|request| matches!(request.motion, crate::ui::ScrollMotion::Land { .. }))
}

/// Scroll Y that keeps the current line put while the split's deletion gaps move.
///
/// A land already chooses an offset in this frame's layout, so it is left alone.
fn gap_scroll_split(
    env: &mut PaintEnv<'_>,
    rows: &[SplitRow],
    layout: &super::viewer::ViewerLayout,
) -> Option<f32> {
    let reveal = env.split_reveal;
    let previous = env.code.gap_close_reveal.replace(reveal);
    if gap_motion_lands(env) {
        return None;
    }
    let offset_y = env.code.scroll_offset.map_or(0.0, |offset| offset.y);
    let previous = previous?;
    gap_close::changed_scroll_y(offset_y, previous, reveal, layout, rows)
}

/// Maps the last split offset onto the unified scroll area.
///
/// Split and unified are different scroll areas. The last step of the close is
/// often well under a pixel, but the unified area still has whatever offset it
/// had the last time it was shown. Always publish the split offset, in unified
/// rows, so that area does not jump back.
fn gap_scroll_unified(
    ui: &egui::Ui,
    env: &mut PaintEnv<'_>,
    path: &str,
    parsed: &ParsedDiff,
    cache: &super::DiffCache,
    unified: &super::viewer::ViewerLayout,
) -> Option<f32> {
    let previous = env.code.gap_close_reveal.take()?;
    let offset_y = env.code.scroll_offset.map_or(0.0, |offset| offset.y);
    let attachments =
        crate::ui::notes::inline_attachments(path, env.notes.notes, env.notes.draft.as_ref());
    let wrap = split_wrap_plan(ui, env);
    let from = crate::ui::viewer::layout_rows(
        &cache.mapped_split,
        &attachments,
        |row| {
            let full = wrap.row_height(wrap::WrapLines::Split(&parsed.rows), row);
            gap_close::row_height_at(&parsed.rows, previous, row, full)
        },
        crate::ui::viewer::review_block_height,
    );
    Some(gap_close::remap_onto_unified(
        offset_y,
        &from,
        unified,
        &parsed.rows,
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints one placed diff strip from the cached model, highlights, and paint environment"
)]
fn paint_diff_strip(
    ui: &mut egui::Ui,
    path: &str,
    placed: &super::viewer::PlacedStrip,
    parsed: &ParsedDiff,
    unified: Option<&crate::diff::UnifiedModel>,
    highlights: DiffHighlights<'_>,
    diff_layout: crate::diff::DiffLayout,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    match placed.strip {
        super::viewer::Strip::Code {
            row: index,
            folded,
            bookmarks,
        } => {
            if folded {
                return None;
            }
            if bookmarks > 0 {
                // A gutter bookmark would paint beside this line.
            }
            if let Some(model) = unified {
                let row = &model.rows[index];
                let hit = paint_row(
                    ui,
                    path,
                    index,
                    &unified_spans(row, highlights.new_side),
                    placed.height,
                    env,
                );
                paint_deletion_marks(ui, env, &row.marks, &model.marks);
                hit
            } else if diff_layout == crate::diff::DiffLayout::Split {
                let row = &parsed.rows[index];
                if matches!(row.left_kind, Some(LineKind::Hunk)) {
                    paint_row(ui, path, index, &hunk_span(row), placed.height, env)
                } else {
                    paint_row(
                        ui,
                        path,
                        index,
                        &split_spans(row, highlights.new_side, highlights.old_side),
                        placed.height,
                        env,
                    )
                }
            } else {
                None
            }
        }
        super::viewer::Strip::Block { key, span, .. } => {
            paint_block_strip(ui, placed, span, key, env, diff_layout);
            None
        }
    }
}

fn show_open_deletion_popup(
    ui: &egui::Ui,
    path: &str,
    unified: Option<&crate::diff::UnifiedModel>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let model = unified?;
    let index = (*env.open_deletion)?;
    let anchor = env
        .code
        .deletion_marks
        .iter()
        .find(|mark| mark.index == index)
        .map(|mark| mark.rect)?;
    let mark = model.marks.get(index)?;
    let (rect, deleted) = show_deletion_frame(ui, anchor, mark, env.tab_id, index, path);
    *env.deletion_popup = Some(rect);
    deleted
}

#[expect(
    clippy::too_many_arguments,
    reason = "borrows the file cache, highlight, commands, and mutable paint environment"
)]
pub(super) fn show_file(
    ui: &mut egui::Ui,
    center_id: u64,
    path: &str,
    lines: &[String],
    cache: &super::FileCache,
    colored: Option<&Highlighted>,
    scopes: &crate::scope_headers::SideScopes,
    cmds: &mut Vec<Cmd>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let total_rows = lines.len();
    env.code.gap_close_reveal = None;
    let salt = format!("file:{}:{path}", env.tab_id);
    let (full_rect, code_rect, map_rect) = file_pane_rects(ui, total_rows);
    env.wrap = file_wrap(ui, env.line_wrap, code_rect.width());
    let layout = note_layout(
        center_id,
        super::LayoutKind::File,
        path,
        &cache.mapped,
        wrap::WrapLines::File(lines),
        None,
        env,
    );
    let scroll = env.scroll;
    let scroll_target = draft_target(&layout, env);
    let minimap_scroll = env.code.pending_minimap_scroll.take();
    let mut code_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("code-pane", &salt))
            .max_rect(code_rect),
    );
    let (hit, viewport, offset) = scroll_document(
        &mut code_ui,
        &salt,
        &layout,
        document::DocumentScroll {
            jump: scroll,
            draft: scroll_target,
            minimap: minimap_scroll,
            total_rows,
            horizontal: document::horizontal_scroll(env.wrap),
            gap_y: None,
        },
        CodeWheel {
            hover_bar: env.hover_bar,
            sticky: env.code.sticky_rects,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| match placed.strip {
            super::viewer::Strip::Code {
                row: index, folded, ..
            } => {
                if folded {
                    return None;
                }
                let line_no = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
                let span = Span {
                    kind: None,
                    no: Some(line_no),
                    text: lines[index].as_str(),
                    nav_line: Some(line_no),
                    tokens: line_tokens(colored, Some(line_no)),
                };
                paint_row(ui, path, index, &[span], placed.height, env)
            }
            super::viewer::Strip::Block { key, span, .. } => {
                paint_block_strip(ui, placed, span, key, env, crate::diff::DiffLayout::Unified);
                None
            }
        },
    );
    remember_scroll(env.code, viewport, offset);
    env.code.sticky_rects = [
        sticky::paint_file_scopes(
            ui,
            &layout,
            offset,
            viewport,
            &scopes.file,
            colored,
            env.find_bar,
            cmds,
        ),
        None,
    ];
    if let Some(viewport) = viewport {
        *env.find_frame = Some(PaneFrame::unified(viewport));
    }
    if let Some(map_rect) = map_rect {
        paint_minimap_rail(
            ui,
            &MinimapRailGeometry {
                map_rect,
                reveal: 0.0,
                viewport,
                offset,
                layout: &layout,
                total_rows,
            },
            env,
            cmds,
        );
    }
    ui.advance_cursor_after_rect(full_rect);
    hit
}

fn file_pane_rects(
    ui: &egui::Ui,
    total_rows: usize,
) -> (egui::Rect, egui::Rect, Option<egui::Rect>) {
    let available = ui.available_rect_before_wrap();
    if total_rows == 0 {
        (available, available, None)
    } else {
        let map_w = super::minimap::widget_width(super::minimap::MinimapMode::Single);
        split_code_and_minimap(available, map_w)
    }
}

fn split_code_and_minimap(
    full_rect: egui::Rect,
    map_w: f32,
) -> (egui::Rect, egui::Rect, Option<egui::Rect>) {
    if full_rect.width() < super::minimap::MIN_CODE_WIDTH + map_w {
        return (full_rect, full_rect, None);
    }
    let split_x = (full_rect.right() - map_w).max(full_rect.left());
    let code_rect = egui::Rect::from_min_max(
        full_rect.left_top(),
        egui::pos2(split_x, full_rect.bottom()),
    );
    let map_rect = egui::Rect::from_min_max(
        egui::pos2(split_x, full_rect.top()),
        full_rect.right_bottom(),
    );
    (full_rect, code_rect, Some(map_rect))
}

fn paint_minimap_rail(
    ui: &mut egui::Ui,
    geom: &MinimapRailGeometry<'_>,
    env: &mut PaintEnv<'_>,
    cmds: &mut Vec<Cmd>,
) {
    let aligned_rect = match geom.viewport {
        Some(vp) => egui::Rect::from_min_max(
            egui::pos2(geom.map_rect.left(), vp.top().max(geom.map_rect.top())),
            egui::pos2(
                geom.map_rect.right(),
                vp.bottom().min(geom.map_rect.bottom()),
            ),
        ),
        None => geom.map_rect,
    };
    let minimap_vp = geom.viewport.zip(geom.offset).map(|(vp, off)| {
        let scroll_y = off.y.max(0.0);
        let top_frac = code_row_fraction_at_y(geom.layout, geom.total_rows, scroll_y);
        let bottom_frac = code_row_fraction_at_y(
            geom.layout,
            geom.total_rows,
            scroll_y + vp.height().max(1.0),
        );
        super::minimap::MinimapViewport {
            top_frac,
            bottom_frac,
        }
    });
    let props = super::minimap::MinimapProps {
        reveal: geom.reveal,
        data: env.minimap,
        load_state: env.minimap_load_state,
        viewport: minimap_vp,
        active_hunk_line: env.active_hunk_line,
        hunk_flash: env.hunk_flash,
    };
    let mut rail_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("code-minimap-rail")
            .max_rect(aligned_rect),
    );
    crate::ui::app::events::minimap(&mut rail_ui, &props, &mut env.code.minimap_textures, cmds);
}

pub(super) fn unified_spans<'a>(
    line: &'a UnifiedRow,
    new_side: Option<&'a Highlighted>,
) -> [Span<'a>; 1] {
    let (no, tokens) = match line.kind {
        LineKind::Added | LineKind::Context => (line.new_no, line_tokens(new_side, line.new_no)),
        LineKind::Hunk | LineKind::Removed => (None, &[][..]),
    };
    [Span {
        kind: Some(line.kind),
        no,
        text: line.text.as_str(),
        nav_line: no,
        tokens,
    }]
}

pub(super) fn split_spans<'a>(
    row: &'a SplitRow,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> [Span<'a>; 2] {
    [
        Span {
            kind: row.left_kind,
            no: row.left_no,
            text: row.left_text.as_deref().unwrap_or(""),
            // The symbol index is the review file. A context row can show the
            // same text on the base while `left_no` is a different line after
            // an insertion. `right_no` is the review line for that text.
            // A removed line is not in the review index.
            nav_line: match row.left_kind {
                Some(LineKind::Context) => row.right_no,
                Some(LineKind::Removed) => row.left_no,
                Some(LineKind::Added | LineKind::Hunk) | None => None,
            },
            tokens: left_split_tokens(row, new_side, old_side),
        },
        Span {
            kind: row.right_kind,
            no: row.right_no,
            text: row.right_text.as_deref().unwrap_or(""),
            nav_line: match row.right_kind {
                Some(LineKind::Removed | LineKind::Hunk) | None => None,
                Some(LineKind::Added | LineKind::Context) => row.right_no,
            },
            tokens: right_split_tokens(row, new_side),
        },
    ]
}

fn left_split_tokens<'a>(
    row: &SplitRow,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> &'a [TokenSpan] {
    match row.left_kind {
        Some(LineKind::Removed) => line_tokens(old_side, row.left_no),
        Some(LineKind::Context) => old_side.map_or_else(
            || line_tokens(new_side, row.right_no),
            |hl| line_tokens(Some(hl), row.left_no),
        ),
        _ => &[],
    }
}

fn right_split_tokens<'a>(row: &SplitRow, new_side: Option<&'a Highlighted>) -> &'a [TokenSpan] {
    match row.right_kind {
        Some(LineKind::Added | LineKind::Context) => line_tokens(new_side, row.right_no),
        _ => &[],
    }
}

pub(super) fn line_tokens(hl: Option<&Highlighted>, line_no: Option<u32>) -> &[TokenSpan] {
    let Some(hl) = hl else {
        return &[];
    };
    let Some(no) = line_no else {
        return &[];
    };
    hl.lines
        .get(crate::idx(no.saturating_sub(1)))
        .map_or(&[], Vec::as_slice)
}

pub(super) fn side<'a>(
    highlights: Option<&'a FileHighlights>,
    path: &str,
    which: HighlightSide,
) -> Option<&'a Highlighted> {
    let highlights = highlights?;
    if highlights.path != path {
        return None;
    }
    match which {
        HighlightSide::New => highlights.new_side.as_deref(),
        HighlightSide::Old => highlights.old_side.as_deref(),
    }
}

pub(super) fn hunk_span(row: &SplitRow) -> [Span<'_>; 1] {
    [Span {
        kind: Some(LineKind::Hunk),
        no: None,
        text: row.left_text.as_deref().unwrap_or(""),
        nav_line: None,
        tokens: &[],
    }]
}

pub(super) fn view_key(session: &Session, mode: DiffMode) -> String {
    match &session.center {
        Center::None => "none".to_owned(),
        Center::Diff { path, .. } => {
            let layout = if mode == DiffMode::Split {
                "split"
            } else {
                "unified"
            };
            format!("diff:{path}:{layout}")
        }
        Center::File { path, .. } => format!("file:{path}"),
    }
}

#[cfg(test)]
pub(super) fn diff_row_for_line(
    parsed: &ParsedDiff,
    unified: &crate::diff::UnifiedModel,
    line: u32,
    mode: DiffMode,
) -> Option<u32> {
    diff_row_for_side_line(parsed, unified, line, mode, None)
}

pub(super) fn diff_row_for_side_line(
    parsed: &ParsedDiff,
    unified: &crate::diff::UnifiedModel,
    line: u32,
    mode: DiffMode,
    preferred_side: Option<u8>,
) -> Option<u32> {
    let index = if mode == DiffMode::Split {
        match preferred_side {
            Some(0) => parsed.rows.iter().position(|row| row.left_no == Some(line)),
            Some(1) => parsed
                .rows
                .iter()
                .position(|row| row.right_no == Some(line)),
            _ => parsed
                .rows
                .iter()
                .position(|row| row.right_no == Some(line))
                .or_else(|| parsed.rows.iter().position(|row| row.left_no == Some(line))),
        }
    } else {
        crate::diff::unified_row_for_line(unified, line)
    }?;
    u32::try_from(index)
        .ok()
        .map(|index| index.saturating_add(1))
}

pub(super) fn dragged_split_ratio(area_left: f32, area_width: f32, pointer_x: f32) -> f32 {
    if area_width <= 1.0 {
        return 0.5;
    }
    ((pointer_x - area_left) / area_width).clamp(0.15, 0.85)
}

pub(super) fn split_left_width(inner: f32, ratio: f32) -> f32 {
    if inner <= 96.0 {
        return inner * 0.5;
    }
    (inner * ratio).clamp(48.0, inner - 48.0)
}

/// How long the left pane takes to open or close.
pub(super) const SPLIT_REVEAL_SECS: f32 = 0.38;

/// Ease-out that arrives at the resting width and does not pass it.
///
/// Fast at the start, then a settle onto the end. The pane stops at the
/// resting split instead of traveling past it and coming back.
fn open_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let remaining = 1.0 - t;
    1.0 - remaining * remaining * remaining * remaining
}

/// Ease-out that arrives at the end and does not pass it.
///
/// A close that ran past zero would clamp the gap shut early and hold it
/// there for the rest of the move.
fn close_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let remaining = 1.0 - t;
    1.0 - remaining * remaining * remaining
}

#[derive(Clone, Copy, Debug, Default)]
enum RevealPhase {
    #[default]
    Unseen,
    Tracking {
        from: f32,
        target: f32,
        started: f64,
    },
}

/// How far the left split pane has opened.
///
/// `0.0` is closed. `1.0` is the resting split. The open stops on that width,
/// and a reverse starts from the width already on screen.
/// The first [`Self::advance`] snaps to the target so a view that is already
/// split does not play the expand.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SplitReveal {
    phase: RevealPhase,
    shown: f32,
}

impl SplitReveal {
    /// Moves toward `target` (`1.0` open, `0.0` closed) and returns the width factor.
    pub(super) fn advance(&mut self, now: f64, target: f32) -> f32 {
        let target = if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self.phase {
            RevealPhase::Unseen => {
                self.phase = RevealPhase::Tracking {
                    from: target,
                    target,
                    started: now,
                };
                self.shown = target;
            }
            RevealPhase::Tracking {
                target: current, ..
            } if (current - target).abs() > f32::EPSILON => {
                let from = self.sample(now);
                self.phase = RevealPhase::Tracking {
                    from,
                    target,
                    started: now,
                };
                self.shown = from;
            }
            RevealPhase::Tracking { .. } => {
                self.shown = self.sample(now);
            }
        }
        self.shown
    }

    /// Width factor after the last [`Self::advance`].
    pub(super) const fn shown(self) -> f32 {
        self.shown
    }

    /// True until the current move has reached its end.
    pub(super) fn moving(&self, now: f64) -> bool {
        let RevealPhase::Tracking {
            from,
            target,
            started,
        } = self.phase
        else {
            return false;
        };
        if (from - target).abs() <= f32::EPSILON {
            return false;
        }
        let span = f64::from(SPLIT_REVEAL_SECS);
        span > f64::EPSILON && now < started + span
    }

    fn sample(&self, now: f64) -> f32 {
        let RevealPhase::Tracking {
            from,
            target,
            started,
        } = self.phase
        else {
            return self.shown;
        };
        let span = f64::from(SPLIT_REVEAL_SECS);
        if span <= f64::EPSILON || (from - target).abs() <= f32::EPSILON {
            return target;
        }
        let t = ((now - started) / span).clamp(0.0, 1.0);
        let eased = if target < from {
            close_ease(super::kit::narrow_f32(t))
        } else {
            open_ease(super::kit::narrow_f32(t))
        };
        from + (target - from) * eased
    }
}

struct SplitColumns {
    left: f32,
    gap: f32,
    right: f32,
}

/// Left pane, gap, and right pane for one split row of `full` pixels.
///
/// `reveal` of `0.0` gives the whole row to the right pane. `1.0` matches
/// [`split_left_width`]. Above `1.0` the left pane borrows a little of the
/// right pane and still leaves it a sliver.
fn split_columns(full: f32, ratio: f32, reveal: f32) -> SplitColumns {
    let full = full.max(0.0);
    let reveal = if reveal.is_finite() {
        reveal.max(0.0)
    } else {
        0.0
    };
    let inner = (full - SPLIT_GAP).max(1.0);
    let resting_left = split_left_width(inner, ratio);
    if reveal <= f32::EPSILON || full <= 1.0 {
        return SplitColumns {
            left: 0.0,
            gap: 0.0,
            right: full,
        };
    }
    if reveal <= 1.0 {
        let gap = SPLIT_GAP * reveal;
        let left = resting_left * reveal;
        return SplitColumns {
            left,
            gap,
            right: (full - gap - left).max(0.0),
        };
    }
    let resting_right = (inner - resting_left).max(1.0);
    let min_right = 24.0_f32.min(resting_right);
    let room = (resting_right - min_right).max(0.0);
    let grow = (resting_left * (reveal - 1.0)).min(room);
    SplitColumns {
        left: resting_left + grow,
        gap: SPLIT_GAP,
        right: resting_right - grow,
    }
}
