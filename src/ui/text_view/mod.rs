//! Diff and file text: selection, scrolling, and syntax color.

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
pub(super) use deletions::DeletionPosition;
use deletions::deletion_gutter_extra;
use deletions::paint_deletion_marks;
use deletions::show_deletion_frame;
use document::code_row_fraction_at_y;
use document::paint_block_strip;
use document::review_layout;
use document::review_target;

use document::remember_scroll;
use document::scroll_document;
use pointer::PointerFrame;
use pointer::pointer_frame;
use row::paint_row;
use wheel::CodeWheel;

mod cells;
pub(in crate::ui) mod cursor;
mod deletions;
mod document;
mod hover;
mod idents;
mod input;
mod patch;
mod pointer;
pub(super) use patch::{PatchState, ReviewAccess};
mod row;
mod scroll;
pub(super) use scroll::ScrollInput;
mod selection;
mod sticky;
#[cfg(test)]
mod tests;
mod wheel;
mod wrap;

pub(super) use cells::PaneFrame;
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
pub(super) use pointer::jump_modifiers;
#[cfg(test)]
pub(super) use pointer::pointer_wants_jump;
pub(in crate::ui) use row::code_job;
pub(in crate::ui) use row::token_color;
#[cfg(feature = "storybook")]
pub(in crate::ui) use row::{diff_token_color, edit_color, line_colors};
pub(super) use selection::range_text;
#[cfg(test)]
pub(super) use selection::selected_text;
#[cfg(test)]
pub(super) use selection::span_selection;
pub(super) use selection::{ordered_locs, slice_chars};
pub(super) use wrap::CodeWrap;
pub(in crate::ui) use wrap::LineWrap;
pub(in crate::ui) use wrap::wrap_scroll_offset;

/// Default row height. Tests compare painted rows with this. The window uses
/// [`crate::settings::UserSettings::row_height`].
#[cfg(test)]
pub(super) const CODE_SIZE: f32 = crate::settings::DEFAULT_CODE_SIZE;
pub(super) const ROW_H: f32 = crate::settings::DEFAULT_ROW_HEIGHT;
/// Default gutter width. Tests place text against this. The window uses
/// [`crate::settings::UserSettings::gutter_width`].
pub(super) const GUTTER_W: f32 = crate::settings::DEFAULT_GUTTER_WIDTH;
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
    edits: Option<&'a crate::diff::Intraline>,
    code: &'a mut CodeState,
    pointer: PointerFrame,
    line: Option<u32>,
    line_side: Option<u8>,
    index: Option<&'a SymbolIndex>,
    before_index: Option<&'a SymbolIndex>,
    before_path: Option<&'a str>,
    tab_id: u64,
    occurrence: Option<&'a str>,
    /// Resolved names of the hovered symbol, in the open file.
    mark_pane: Option<super::context::panel::ContextPane>,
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
    zen_cursor: Option<super::nav::Cursor>,
    nav_hunk: Option<&'a crate::diff::HunkMark>,
    scroll: Option<crate::ui::ScrollRequest>,
    split_ratio: f32,
    /// `0.0` hides the left pane. `1.0` is the resting split. The open stops there.
    split_reveal: f32,
    find_hits: &'a [super::find::TextHit],
    find_active: Option<usize>,
    find_frame: &'a mut Option<PaneFrame>,
    /// Extra gutter width reserved for deletion marks. Zero in split and file view.
    gutter_extra: f32,
    open_deletion: &'a mut Option<usize>,
    deletion_popup: &'a mut Option<egui::Rect>,
    review: super::review::ReviewUi<'a>,
    /// Hover toolbar from the previous frame. A wheel over it still scrolls the code.
    hover_bar: Option<egui::Rect>,
    /// Find bar painted this frame. Pins start below it.
    find_bar: Option<egui::Rect>,
    /// Code viewport from the previous frame, used to recognize the scrollbars.
    prior_viewport: Option<egui::Rect>,
    active_hunk_line: u32,
    /// `0.0..=1.0` arrival highlight on `active_hunk_line`. Zero means the flash has faded.
    hunk_flash: f32,
    chrome: CenterChrome,
    line_wrap: LineWrap,
    wrap: wrap::WrapPlan,
    metrics: crate::ui::appearance::CodeMetrics,
}

/// Chrome above the code rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum CenterChrome {
    /// Path, view buttons, and comments.
    Full,
    /// Remote changes have their own revision state.
    #[default]
    Patch,
    ReviewFile,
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
    pub(super) zen_cursor: Option<super::nav::Cursor>,
    pub(super) zen_level: Option<super::nav::NavLevel>,
    pub(super) code: &'a mut CodeState,
    pub(super) split_ratio: f32,
    pub(super) cmds: &'a mut Vec<Cmd>,
    pub(super) tab_id: u64,
    pub(super) occurrence: Option<&'a str>,
    pub(super) mark_pane: Option<super::context::panel::ContextPane>,
    pub(super) symbol_marks: &'a [crate::symbols::SymbolMark],
    pub(super) pin_washes: &'a [super::PinWash],
    pub(super) pins: &'a [super::SymbolPin],
    pub(super) gutter_span: Option<(u8, u32, u32)>,
    pub(super) hunk_at: u32,
    pub(super) hunk_index: Option<usize>,
    pub(super) search: &'a mut super::app::find_bar::DocumentFind,
    pub(super) find_active: Option<usize>,
    pub(super) open_deletion: &'a mut Option<usize>,
    pub(super) deletion_popup: &'a mut Option<egui::Rect>,
    pub(super) review: super::review::ReviewUi<'a>,
    /// Hover toolbar rect. The wheel over it belongs to the code scroll.
    pub(super) hover_bar: Option<egui::Rect>,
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

impl DiffMode {
    pub(super) fn button_label(self, ui: &egui::Ui) -> egui::Atoms<'static> {
        let (icon, label) = match self {
            Self::Unified => ("rectangle", "Unified"),
            Self::Split => ("columns", "Split"),
        };
        super::context::widgets::mode_label(ui, icon, label)
    }
}

fn paint_center_header(
    ui: &mut egui::Ui,
    center: &Center,
    mode: &mut DiffMode,
    chrome: CenterChrome,
    preview: Option<&mut bool>,
    change: Option<&crate::git::ChangedFile>,
) -> Option<super::context::widgets::ToolbarEvent> {
    let (path, diff, notice) = match center {
        Center::None => {
            ui.label("No file selected");
            return None;
        }
        Center::Diff { path, parsed, .. }
            if parsed.binary || (parsed.lines.is_empty() && parsed.rows.is_empty()) =>
        {
            (path, false, "")
        }
        Center::Diff { path, .. } if chrome == CenterChrome::ReviewFile => {
            (path, false, "Read only")
        }
        Center::Diff { path, fallback, .. } => {
            (path, true, if *fallback { "Loaded with git." } else { "" })
        }
        Center::File {
            path, truncated, ..
        } => (
            path,
            false,
            if *truncated {
                "Read only · Showing the first 1 MB."
            } else {
                "Read only"
            },
        ),
    };
    ui.scope(|ui| {
        super::context::widgets::style(ui);
        egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                super::context::widgets::document_toolbar(
                    ui,
                    &super::context::widgets::Title {
                        path,
                        notice,
                        change,
                    },
                    diff.then_some(mode),
                    preview,
                )
            })
            .inner
    })
    .inner
}

fn paint_center_body(
    ui: &mut egui::Ui,
    source: (
        &Center,
        &crate::scope_headers::SideScopes,
        Option<&FileHighlights>,
    ),
    mode: DiffMode,
    cmds: &mut Vec<Cmd>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let (center, scopes, highlights) = source;
    match center {
        Center::None => {
            env.code.viewport = None;
            env.code.sticky_rects = sticky::no_pins();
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
                ui.label(message);

                return None;
            }
            if env.chrome != CenterChrome::Code
                && let Some(note) = parsed.note
            {
                ui.label(note);
            }
            let diff_layout = if mode == DiffMode::Split {
                crate::diff::DiffLayout::Split
            } else {
                crate::diff::DiffLayout::Unified
            };
            show_diff(
                ui,
                *id,
                path,
                parsed,
                cache,
                diff_layout,
                diff_highlights(highlights, path, parsed),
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
        } => show_file(
            ui,
            *id,
            path,
            lines,
            cache,
            side(highlights, path, HighlightSide::New),
            scopes,
            cmds,
            env,
        ),
    }
}

pub(super) fn before_path(session: &Session) -> Option<&str> {
    match &session.center {
        Center::Diff { path, .. } => {
            Some(session.source_path(super::context::panel::ContextPane::Before, path))
        }
        _ => None,
    }
}

fn clear_row_geometry(code: &mut CodeState) {
    code.visible_tokens = 0;
    code.geoms.clear();
    code.deletion_marks.clear();
    code.frame.scrolled = false;
    code.viewport = None;
}

impl CenterPaint<'_> {
    fn line_focus(&self) -> (Option<super::nav::Cursor>, Option<u32>) {
        let cursor = self.zen_cursor.filter(|_| {
            matches!(
                self.zen_level,
                Some(super::nav::NavLevel::Line | super::nav::NavLevel::Selection)
            )
        });
        let line = cursor
            .map(|c| c.line)
            .or_else(|| self.session.and_then(|s| s.highlight_line));
        (cursor, line)
    }

    fn focused_hunk<'a>(&self, center: &'a Center) -> Option<&'a crate::diff::HunkMark> {
        if self.zen_level != Some(super::nav::NavLevel::Hunk)
            && !(self.chrome == CenterChrome::Patch
                && self.zen_level.is_none()
                && self.hunk_index.is_some())
        {
            return None;
        }
        let Center::Diff { cache, .. } = center else {
            return None;
        };
        let index = cache.active_hunk_index(self.hunk_index, self.hunk_at)?;
        cache.hunk_marks.get(index)
    }
}

pub(super) fn paint_center(ui: &mut egui::Ui, view: CenterPaint<'_>) -> Option<IdentHit> {
    let Some(session) = view.session else {
        clear_closed_center(ui, view.code);
        return None;
    };
    let change = match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => {
            session.changes.iter().find(|file| file.path == *path)
        }
        Center::None => None,
    };
    paint_document(
        ui,
        &session.center,
        session.highlights.as_ref(),
        None,
        change,
        view,
    )
}

fn preview_header(
    ui: &mut egui::Ui,
    center: &Center,
    mode: &mut DiffMode,
    chrome: CenterChrome,
    change: Option<&crate::git::ChangedFile>,
    code: &mut CodeState,
) -> bool {
    let mut active = code.preview.active(center);
    let toggle = super::pulls::file_preview::Preview::supported(center).then_some(&mut active);
    if chrome != CenterChrome::Code
        && let Some(super::context::widgets::ToolbarEvent::Ask) =
            paint_center_header(ui, center, mode, chrome, toggle, change)
    {
        super::context::whole(ui.ctx());
    }
    if active != code.preview.active(center) {
        code.preview.toggle(center);
        ui.ctx().request_repaint();
    }
    if active && chrome != CenterChrome::Code {
        code.viewport = None;
        code.selection = None;
        code.focused = false;
        code.preview.show(ui);
        return true;
    }
    false
}

// Both local and remote documents use the same editor and review controls.
fn paint_document(
    ui: &mut egui::Ui,
    center: &Center,
    highlights: Option<&FileHighlights>,
    reviewed: Option<&patch::Reviewed>,
    change: Option<&crate::git::ChangedFile>,
    view: CenterPaint<'_>,
) -> Option<IdentHit> {
    let nav_hunk = view.focused_hunk(center);
    let (zen_cursor, line) = view.line_focus();
    let CenterPaint {
        session,
        code,
        cmds,
        search,
        open_deletion,
        deletion_popup,
        review,
        chrome,
        ..
    } = view;
    let prior_viewport = code.viewport;
    let original = session
        .and_then(before_path)
        .or_else(|| reviewed.map(|r| r.old_path.as_str()));
    super::context::source_path(ui.ctx(), original, center);
    if deletion_popup.is_none() || open_deletion.is_none() {
        code.deletion_selection = None;
        code.deletion_position = DeletionPosition::default();
    }
    *review.edit_id = None;
    *deletion_popup = None;
    search.find_frame = None;
    clear_row_geometry(code);
    // The header can switch Unified / Split before this column returns.
    // Keep this frame on the layout already on screen. Later frames open the
    // left pane, or close it, while the scroll lands on the same row.
    let paint_mode = code.begin_layout(ui.ctx(), *view.mode);
    let reveal = code.split_reveal.shown();
    if preview_header(ui, center, view.mode, chrome, change, code) {
        *open_deletion = None;
        *search = super::app::find_bar::DocumentFind::default();
        return None;
    }
    reset_code_for_view(code, document_key(center, paint_mode), open_deletion);
    if let Center::File { path, .. } | Center::Diff { path, .. } = center {
        super::context::blocks(ui.ctx(), path, code);
    }
    let (active_hunk_line, hunk_flash) = code.prepare_minimap(ui, center, highlights, paint_mode);
    let scroll = view.scroll.or_else(|| code.layout_land(center, paint_mode));
    let mut env = PaintEnv {
        edits: match center {
            Center::Diff { parsed, .. } => Some(&parsed.intraline),
            _ => None,
        },
        nav_hunk,
        code,
        pointer: pointer_frame(ui.ctx()),
        zen_cursor,
        line,
        line_side: session.map_or(view.nav_split_focus, |s| s.highlight_side),
        index: session
            .and_then(|s| s.index_for(super::context::panel::ContextPane::Current))
            .or_else(|| reviewed.map(|r| r.current.as_ref())),
        before_index: session
            .and_then(|s| s.index_for(super::context::panel::ContextPane::Before))
            .or_else(|| reviewed.map(|r| &r.before)),
        before_path: original,
        pulse: view.pulse,
        nav_line_pulse: view.nav_line_pulse,
        nav_split_focus: view.nav_split_focus,
        scroll,
        split_ratio: view.split_ratio,
        split_reveal: reveal,
        tab_id: view.tab_id,
        occurrence: view.occurrence,
        mark_pane: view.mark_pane,
        symbol_marks: view.symbol_marks,
        pin_washes: view.pin_washes,
        pins: view.pins,
        gutter_span: view.gutter_span,
        find_hits: search
            .find_cache
            .as_ref()
            .map_or(&[][..], |c| c.matches.hits.as_slice()),
        find_active: view.find_active,
        find_frame: &mut search.find_frame,
        gutter_extra: 0.0,
        open_deletion,
        deletion_popup,
        review,
        hover_bar: view.hover_bar,
        find_bar: search.find.bar_rect(),
        prior_viewport,
        active_hunk_line,
        hunk_flash,
        chrome,
        line_wrap: view.line_wrap,
        wrap: wrap::WrapPlan::scroll(),
        metrics: crate::ui::appearance::code_metrics(ui.ctx()),
    };
    let empty = crate::scope_headers::SideScopes::default();
    let scopes = match (session, center) {
        (Some(s), Center::Diff { path, .. } | Center::File { path, .. }) => {
            open_scopes(s, path, &empty)
        }
        _ => reviewed.map_or(&empty, |r| &r.scopes),
    };
    let hit = paint_center_body(ui, (center, scopes, highlights), paint_mode, cmds, &mut env);
    search.finish(ui, code);
    hit
}

impl CodeState {
    fn prepare_minimap(
        &mut self,
        ui: &egui::Ui,
        center: &Center,
        highlights: Option<&FileHighlights>,
        paint_mode: DiffMode,
    ) -> (u32, f32) {
        let source = super::MinimapSourceKey::for_document(
            center,
            highlights,
            paint_mode,
            super::appearance::Shade::current(ui),
        );
        self.minimap.sync(source, ui.ctx());
        self.minimap.active_minimap_hunk_flash(ui.ctx())
    }

    pub(in crate::ui) fn painted_mode(&self, target: DiffMode) -> DiffMode {
        if target == DiffMode::Split || self.split_reveal.shown() > 0.0 {
            DiffMode::Split
        } else {
            DiffMode::Unified
        }
    }

    /// Shared by input preparation and paint. Sampling twice at the same
    /// timestamp is idempotent. Header clicks take effect next frame.
    pub(in crate::ui) fn begin_layout(
        &mut self,
        ctx: &egui::Context,
        target: DiffMode,
    ) -> DiffMode {
        let now = ctx.input(|i| i.time);
        self.split_reveal
            .advance(now, if target == DiffMode::Split { 1. } else { 0. });
        if self.split_reveal.moving(now) {
            ctx.request_repaint();
        }
        self.painted_mode(target)
    }
}

/// A new file or layout starts with a clear selection and no leftover mini-map scroll.
fn clear_closed_center(ui: &mut egui::Ui, code: &mut CodeState) {
    clear_row_geometry(code);
    code.sticky_rects = sticky::no_pins();
    empty_state(ui);
}

fn reset_code_for_view(code: &mut CodeState, drawn: String, open_deletion: &mut Option<usize>) {
    if code.view_key == drawn {
        return;
    }
    code.mark_toolbar = None;
    code.view_key = drawn;
    code.selection = None;
    code.focused = false;
    code.geoms.clear();
    code.split_dividers.clear();
    code.split_track = None;
    code.divider_drag = false;
    code.deletion_marks.clear();
    code.pending_minimap_scroll = None;
    *open_deletion = None;
}

pub(super) fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a repository.");
    ui.label("Drop a folder here or choose Project → Open project.");
}

fn update_diff_viewport(
    ui: &egui::Ui,
    layout: &super::viewer::ViewerLayout,
    origin: Option<f32>,
    viewport: Option<egui::Rect>,
    diff_layout: crate::diff::DiffLayout,
    env: &mut PaintEnv<'_>,
) {
    let Some(viewport) = viewport else {
        env.code.split_track = None;
        env.code.split_dividers.clear();
        return;
    };
    if diff_layout == crate::diff::DiffLayout::Split {
        const SPLIT_DIVIDER_HALF_W: f32 = 6.0;
        const DIVIDER_MIN_LEFT: f32 = 40.0;
        let columns = split_columns(viewport.width(), env.split_ratio, env.split_reveal);
        let frame = PaneFrame::split_gap(viewport, columns.left, columns.gap);
        *env.find_frame = Some(frame);
        let x = viewport.left() + columns.left + columns.gap * 0.5;
        env.code.split_track = Some(viewport);
        env.code.split_dividers.clear();
        let show_divider = columns.left >= DIVIDER_MIN_LEFT || env.code.divider_drag;
        // During the split animation the frame can appear before the drag handle.
        if show_divider || env.nav_split_focus.is_some() {
            let track = egui::Rect::from_x_y_ranges(
                x - SPLIT_DIVIDER_HALF_W..=x + SPLIT_DIVIDER_HALF_W,
                viewport.y_range(),
            )
            .intersect(viewport);
            divider_segments(&mut env.code.split_dividers, track, layout, origin);
        }
        if show_divider {
            paint_split_grip(ui, viewport, x, env);
        }
        if let Some(side) = env.nav_split_focus {
            paint_split_focus(
                ui,
                viewport,
                frame.pane(side),
                frame.pane(1 - side),
                env.code.sticky_rects[usize::from(side)],
                &env.code.split_dividers,
            );
        }
        if !show_divider {
            // The segments were only needed for clipping. Keep drag targets disabled.
            env.code.split_dividers.clear();
        }
    } else {
        *env.find_frame = Some(PaneFrame::unified(viewport));
        env.code.split_track = None;
        env.code.split_dividers.clear();
    }
}

/// Leave full-width annotation strips free of both divider paint and drag targets.
fn divider_segments(
    segments: &mut Vec<egui::Rect>,
    mut track: egui::Rect,
    layout: &super::viewer::ViewerLayout,
    origin: Option<f32>,
) {
    if let Some(top) = origin {
        let first = layout
            .strips
            .partition_point(|p| top + p.y + p.height <= track.top());
        for placed in &layout.strips[first..] {
            let y = top + placed.y;
            if y >= track.bottom() {
                break;
            }
            if matches!(placed.strip, super::viewer::Strip::Block { .. }) {
                if y > track.top() {
                    segments.push(egui::Rect::from_x_y_ranges(
                        track.x_range(),
                        track.top()..=y,
                    ));
                }
                track.min.y = y + placed.height;
            }
        }
    }
    if track.height() > 0. {
        segments.push(track);
    }
}

fn paint_split_grip(ui: &egui::Ui, viewport: egui::Rect, x: f32, env: &PaintEnv<'_>) {
    let dragging = env.code.divider_drag;
    let hovered = !dragging
        && env.pointer.pos.is_some_and(|pos| {
            env.code.split_dividers.iter().any(|d| d.contains(pos))
                && env.hover_bar.is_none_or(|bar| !bar.contains(pos))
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
    for segment in &env.code.split_dividers {
        ui.painter().vline(
            x,
            segment.y_range(),
            egui::Stroke::new(line_width, line_color),
        );
    }
    let grip =
        egui::Rect::from_center_size(egui::pos2(x, viewport.center().y), egui::vec2(4.0, 28.0));
    if env
        .code
        .split_dividers
        .iter()
        .any(|d| d.height() >= 48. && d.contains_rect(grip))
    {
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

pub(super) fn paint_split_focus(
    ui: &egui::Ui,
    viewport: egui::Rect,
    focused: egui::Rect,
    other: egui::Rect,
    pin: Option<egui::Rect>,
    segments: &[egui::Rect],
) {
    // Clip one continuous outline. Framing each band separately would add
    // horizontal strokes across code on either side of every comment.
    let mut clip = focus_clip_rect(viewport, focused, other);
    if let Some(pin) = pin {
        clip.min.y = clip.top().max(pin.bottom());
    }
    let frame = focus_frame_rect(focused, viewport);
    for segment in segments {
        let band = egui::Rect::from_x_y_ranges(clip.x_range(), segment.y_range()).intersect(clip);
        if band.is_positive() {
            paint_focus_strokes(&ui.painter().with_clip_rect(band), frame);
        }
    }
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
#[cfg(any(test, feature = "storybook"))]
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

fn code_pane(ui: &mut egui::Ui, salt: &str, rect: egui::Rect) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("code-pane", salt))
            .max_rect(rect),
    )
}

struct MinimapRailGeometry<'a> {
    marks: Option<&'a super::marks::Hunks>,
    unified_to_split: Option<&'a [usize]>,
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

const REVIEW_RAIL: f32 = 20.;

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
    let mut available = ui.available_rect_before_wrap();
    // Reserve the gutter even when nothing is marked so reviewing never rewraps code.
    available.min.x = (available.min.x + REVIEW_RAIL).min(available.max.x);
    let (full_rect, code_rect, map_rect) = diff_rail(available, env.split_reveal);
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

fn prepare_diff_layout<'a>(
    ui: &egui::Ui,
    cache: &'a super::DiffCache,
    diff_layout: crate::diff::DiffLayout,
    env: &mut PaintEnv<'_>,
) -> (
    Option<&'a crate::diff::UnifiedModel>,
    super::LayoutKind,
    &'a super::viewer::MappedRows,
) {
    let split = diff_layout == crate::diff::DiffLayout::Split;
    let unified = (!split).then_some(&cache.unified);
    if let Some(model) = unified {
        let stale = env
            .open_deletion
            .is_some_and(|index| model.marks.get(index).is_none());
        if stale {
            *env.open_deletion = None;
        }
    }
    env.gutter_extra = deletions::review_gutter_inset(
        deletion_gutter_extra(ui, &cache.unified),
        split.then_some(env.split_reveal),
    );
    let (layout_kind, mapped) = if split {
        (super::LayoutKind::Split, &cache.mapped_split)
    } else {
        (super::LayoutKind::Unified, &cache.mapped_unified)
    };
    (unified, layout_kind, mapped)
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
    let (unified, layout_kind, mapped) = prepare_diff_layout(ui, cache, diff_layout, env);
    let split = unified.is_none();
    let total_rows = mapped.rows.len();
    let salt = format!("diff:{}:{path}:{split}", env.tab_id);
    let (full_rect, code_rect, map_rect, lines) =
        diff_code_rects(ui, env, diff_layout, parsed, cache);
    let layout = review_layout(center_id, layout_kind, path, mapped, lines, env);
    let scroll = env.scroll;
    let scroll_target = review_target(&layout, env);
    let minimap_scroll = env.code.pending_minimap_scroll.take();
    let mut code_ui = code_pane(ui, &salt, code_rect);
    let rail = egui::Rect::from_min_max(
        code_rect.left_top() - egui::vec2(REVIEW_RAIL, 0.),
        code_rect.left_bottom(),
    );
    let gutter = ui.painter_at(rail);
    let review_marks = env.code.review_marks.take();
    let mut anchors = Vec::new();
    let mut origin = None;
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
        },
        CodeWheel {
            hover_bar: env.hover_bar,
            sticky: env.code.sticky_rects,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| {
            // Capture the painted origin before egui updates the scroll offset for the next frame.
            origin.get_or_insert_with(|| ui.cursor().top() - placed.y);
            if let Some(anchor) = paint_review_row(
                &gutter,
                rail.center().x,
                ui.cursor().top(),
                placed,
                &cache.hunk_marks,
                diff_layout,
                review_marks.as_deref(),
            ) {
                anchors.push(anchor);
            }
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
    env.code.mark_toolbar = gutter_actions(ui, rail, &anchors, &salt, cmds);
    paint_hunk_frame(ui, &layout, viewport, origin, diff_layout, env);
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
    update_diff_viewport(ui, &layout, origin, viewport, diff_layout, env);
    if let Some(map_rect) = map_rect {
        paint_minimap_rail(
            ui,
            &MinimapRailGeometry {
                marks: review_marks.as_deref(),
                unified_to_split: split.then_some(&cache.unified_to_split),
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
    if let Some(deleted) = show_open_deletion_popup(ui, path, unified, highlights.old_side, env) {
        return Some(deleted);
    }
    hit
}

fn paint_review_row(
    painter: &egui::Painter,
    x: f32,
    y: f32,
    placed: &super::viewer::PlacedStrip,
    marks: &[crate::diff::HunkMark],
    layout: crate::diff::DiffLayout,
    ratings: Option<&super::marks::Hunks>,
) -> Option<(usize, egui::Pos2)> {
    let super::viewer::Strip::Code {
        row, folded: false, ..
    } = placed.strip
    else {
        return None;
    };
    let span = |m: &crate::diff::HunkMark| match layout {
        crate::diff::DiffLayout::Split => (m.split_row, m.split_end_row),
        crate::diff::DiffLayout::Unified => (m.unified_row, m.unified_end_row),
    };
    let start = marks.partition_point(|m| span(m).1 < row);
    let mark = marks.get(start)?;
    let (top, end) = span(mark);
    if top > row {
        return None;
    }
    let first = top == row;
    let continues = end > row;
    let center = egui::pos2(x, y + placed.height.min(18.) * 0.5);
    let anchor = first.then_some((start, center));
    let Some(&rating) = ratings.and_then(|m| m.get(start)) else {
        return anchor;
    };
    let color = rating.color(painter.ctx().theme());
    let bar_start = if first { center.y } else { y };
    let bar_end = if continues {
        y + placed.height
    } else {
        y + placed.height - 2.
    };
    if !first || continues || placed.height > 20. {
        painter.vline(x, bar_start..=bar_end, egui::Stroke::new(3., color));
    }
    if first {
        painter.circle_filled(center, 7.5, color);
        let ink = if painter.ctx().global_style().visuals.dark_mode {
            egui::Color32::BLACK
        } else {
            egui::Color32::WHITE
        };
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            rating.symbol(),
            egui::FontId::proportional(14.),
            ink,
        );
    }
    anchor
}

fn gutter_actions(
    ui: &mut egui::Ui,
    rail: egui::Rect,
    anchors: &[(usize, egui::Pos2)],
    salt: &str,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Rect> {
    use super::marks::{Action, Rating};
    let id = ui.make_persistent_id((salt, "mark-tools"));
    let old = ui.data(|d| d.get_temp::<usize>(id));
    let pointer = ui.ctx().pointer_hover_pos()?;
    let selected = anchors
        .iter()
        .find(|&&(i, p)| {
            let hit = egui::Rect::from_center_size(p, egui::vec2(rail.width(), 18.));
            rail.contains(p)
                && (hit.contains(pointer)
                    || (old == Some(i)
                        && hit
                            .expand2(egui::vec2(0., 4.))
                            .union(egui::Rect::from_center_size(
                                p + egui::vec2(29., 0.),
                                egui::vec2(78., 26.),
                            ))
                            .contains(pointer)))
        })
        .map(|a| a.0);
    if let Some(i) = selected {
        ui.data_mut(|d| d.insert_temp(id, i));
    }
    let opacity = ui.ctx().animate_bool(id.with("open"), selected.is_some());
    if opacity <= 0. {
        ui.data_mut(|d| d.remove::<usize>(id));
        return None;
    }
    let &(index, pos) = anchors.iter().find(|a| Some(a.0) == selected.or(old))?;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .movable(false)
        .fixed_pos(egui::pos2(rail.left(), (pos.y - 12.).max(rail.top())))
        .show(ui.ctx(), |ui| {
            ui.multiply_opacity(opacity);
            if selected.is_none() {
                ui.disable();
            }
            egui::Frame::NONE
                .fill(ui.visuals().panel_fill)
                .corner_radius(4)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.;
                        for r in Rating::MARKS {
                            if ui
                                .add_sized(
                                    [24., 24.],
                                    egui::Button::new(
                                        egui::RichText::new(r.symbol())
                                            .color(r.color(ui.ctx().theme()))
                                            .size(16.),
                                    ),
                                )
                                .on_hover_text(r.label())
                                .clicked()
                            {
                                cmds.push(Cmd::ReviewMark(Action::Hunk(index, r)));
                            }
                        }
                    });
                });
        });
    selected.map(|_| area.response.rect)
}

fn paint_hunk_frame(
    ui: &egui::Ui,
    layout: &super::viewer::ViewerLayout,
    viewport: Option<egui::Rect>,
    origin: Option<f32>,
    diff_layout: crate::diff::DiffLayout,
    env: &PaintEnv<'_>,
) {
    let (Some(mark), Some(viewport), Some(origin)) = (env.nav_hunk, viewport, origin) else {
        return;
    };
    let (start, end) = match diff_layout {
        crate::diff::DiffLayout::Split => (mark.split_row, mark.split_end_row),
        crate::diff::DiffLayout::Unified => (mark.unified_row, mark.unified_end_row),
    };
    if let (Some(first), Some(last)) = (
        document::find_code_strip(layout, start),
        document::find_code_strip(layout, end),
    ) {
        let rect = egui::Rect::from_x_y_ranges(
            viewport.x_range(),
            origin + first.y..=origin + last.y + last.height,
        );
        cursor::hunk(
            &ui.painter_at(viewport),
            rect,
            env.pulse.max(env.hunk_flash),
        );
    }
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
        super::viewer::Strip::Block { key, .. } => {
            paint_block_strip(ui, placed, key, env);
            None
        }
    }
}

fn show_open_deletion_popup(
    ui: &egui::Ui,
    path: &str,
    unified: Option<&crate::diff::UnifiedModel>,
    old_side: Option<&Highlighted>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let model = unified?;
    let index = (*env.open_deletion)?;
    let anchor = *env
        .code
        .deletion_marks
        .iter()
        .find(|mark| mark.index == index)?;
    let mark = model.marks.get(index)?;
    let (rect, deleted) = show_deletion_frame(
        ui,
        &anchor,
        mark,
        env.tab_id,
        path,
        deletions::DeletedHighlights {
            old_side,
            edits: env.edits,
        },
        env.code,
    );
    if let Some((start, end)) = env.code.asked_deleted.take() {
        super::context::deleted(ui.ctx(), start, end);
        *env.open_deletion = None;
        return None;
    }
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
    let salt = format!("file:{}:{path}", env.tab_id);
    let available = ui.available_rect_before_wrap();
    let (full_rect, code_rect, map_rect) = if total_rows == 0 {
        (available, available, None)
    } else {
        let map_w = super::minimap::widget_width(super::minimap::MinimapMode::Single);
        split_code_and_minimap(available, map_w)
    };
    env.wrap = file_wrap(ui, env.line_wrap, code_rect.width());
    let layout = review_layout(
        center_id,
        super::LayoutKind::File,
        path,
        &cache.mapped,
        wrap::WrapLines::File(lines),
        env,
    );
    let scroll = env.scroll;
    let scroll_target = review_target(&layout, env);
    let minimap_scroll = env.code.pending_minimap_scroll.take();
    let mut code_ui = code_pane(ui, &salt, code_rect);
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
            super::viewer::Strip::Block { key, .. } => {
                paint_block_strip(ui, placed, key, env);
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
                marks: None,
                unified_to_split: None,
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

fn diff_rail(available: egui::Rect, reveal: f32) -> (egui::Rect, egui::Rect, Option<egui::Rect>) {
    // A narrow diff must not mount or unmount the rail partway through a move.
    if available.width() < super::minimap::MIN_CODE_WIDTH + super::minimap::rail_width(1.) {
        return (available, available, None);
    }
    split_code_and_minimap(available, super::minimap::rail_width(reveal))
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
        let comment_extent =
            [scroll_y, scroll_y + vp.height()].map(|y| geom.layout.comment_extent(y));
        let current = super::minimap::MinimapViewport {
            comment_extent,
            top_frac,
            bottom_frac,
        };
        let Some(rows) = geom
            .unified_to_split
            .filter(|rows| !rows.is_empty() && geom.reveal < 1.)
        else {
            return current;
        };
        // The lens follows the same row anchor as the code and the same
        // interpolation as the textures. Deletions occupy no unified rows.
        let count = crate::count_f32(geom.total_rows);
        let unified = crate::count_f32(rows.len());
        let top = top_frac * count;
        let anchor = rows.partition_point(|&r| crate::count_f32(r) < top.floor());
        if let Some(other) = &env.code.alternate_layout
            && other.key.kind == super::LayoutKind::Unified
            && let Some(dest) = document::find_code_strip(&other.layout, anchor.min(rows.len() - 1))
            && let Some(src) =
                document::find_code_strip(geom.layout, super::kit::clamped_usize(top))
        {
            let y =
                (dest.y + scroll_y - src.y).clamp(0., (other.layout.height - vp.height()).max(0.));
            let fraction = |pos| code_row_fraction_at_y(&other.layout, rows.len(), pos);
            return super::minimap::MinimapViewport {
                comment_extent,
                top_frac: egui::lerp(fraction(y)..=top_frac, geom.reveal),
                bottom_frac: egui::lerp(fraction(y + vp.height())..=bottom_frac, geom.reveal),
            };
        }
        let span = ((bottom_frac - top_frac) * count / unified).min(1.);
        let start = ((crate::count_f32(anchor) + top.fract()) / unified).min(1. - span);
        super::minimap::MinimapViewport {
            comment_extent,
            top_frac: egui::lerp(start..=top_frac, geom.reveal),
            bottom_frac: egui::lerp((start + span)..=bottom_frac, geom.reveal),
        }
    });
    let props = super::minimap::MinimapProps {
        marks: geom.marks,
        comments: &geom.layout.review_anchors,
        reveal: geom.reveal,
        data: env.code.minimap.data.as_ref(),
        alternate: env.code.minimap.alternate.as_ref(),
        unified_to_split: geom.unified_to_split,
        load_state: env.code.minimap.minimap_load_state(),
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
            nav_line: row.left_no,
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
    let index = match &hl.source_lines {
        Some(numbers) => match numbers.binary_search(&no) {
            Ok(i) => i,
            Err(_) => return &[],
        },
        None => crate::idx(no.saturating_sub(1)),
    };
    hl.lines.get(index).map_or(&[], Vec::as_slice)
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
    document_key(&session.center, mode)
}

pub(super) fn document_key(center: &Center, mode: DiffMode) -> String {
    match center {
        Center::None => "none".to_owned(),
        Center::Diff { path, .. } => {
            let layout = if mode == DiffMode::Split {
                "split"
            } else {
                "unified"
            };
            format!("diff:{}:{path}:{layout}", center.id())
        }
        Center::File { path, .. } => format!("file:{}:{path}", center.id()),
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
        match preferred_side {
            Some(0) => unified.rows.iter().position(|row| row.old_no == Some(line)),
            Some(1) => unified.rows.iter().position(|row| row.new_no == Some(line)),
            _ => crate::diff::unified_row_for_line(unified, line),
        }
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
                self.shown = if (from - target).abs() <= f32::EPSILON {
                    target
                } else {
                    from
                };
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

fn diff_highlights<'a>(
    highlights: Option<&'a FileHighlights>,
    path: &str,
    parsed: &crate::diff::ParsedDiff,
) -> DiffHighlights<'a> {
    // Shared text can have different lexical context on each side. Suppress
    // the single-source fallback while the base's own syntax is pending.
    static PLAIN: Highlighted = Highlighted {
        source_lines: None,
        lines: Vec::new(),
    };
    let base = parsed.sources.as_ref().is_some_and(|s| s.old.is_some());
    DiffHighlights {
        new_side: side(highlights, path, HighlightSide::New),
        old_side: side(highlights, path, HighlightSide::Old).or(base.then_some(&PLAIN)),
    }
}
