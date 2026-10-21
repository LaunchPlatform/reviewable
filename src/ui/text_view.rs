//! Diff and file text: selection, scroll, syntax color, and the hunk bar.

use super::Center;
use super::Cmd;
use super::CodeSelection;
use super::CodeState;
use super::DiffMode;
use super::FileHighlights;
use super::GutterDrag;
use super::HighlightDone;
use super::HighlightJob;
use super::Hover;
use super::IdentHit;
use super::JUMP_SECS;
use super::LocHit;
use super::MenuIdent;
use super::MenuPick;
use super::RowGeom;
use super::Session;
use super::TextLoc;
use crate::diff::DeletionClick;
use crate::diff::DeletionMark;
use crate::diff::DiffLine;
use crate::diff::LineKind;
use crate::diff::ParsedDiff;
use crate::diff::SplitRow;
use crate::diff::UnifiedModel;
use crate::diff::UnifiedRow;
use crate::diff::deletion_click;
use crate::highlight::Highlighted;
use crate::highlight::TokenKind;
use crate::highlight::TokenSpan;
use crate::shell::SymbolActivation;
use crate::shell::symbol_activation;
use crate::symbols::NameRole;
use crate::symbols::SymbolIndex;
use std::path::Path;

pub(super) const ROW_H: f32 = 18.0;
pub(super) const GUTTER_W: f32 = 68.0;
pub(super) const CODE_SIZE: f32 = 13.0;
pub(super) const SPLIT_GAP: f32 = 6.0;
pub(super) const HOVER_PAD: f32 = 6.0;

#[derive(Clone, Copy)]
pub(super) struct PointerFrame {
    pos: Option<egui::Pos2>,
    /// Where the primary press began. Cleared on release, so a same-frame click
    /// falls back to `pos`.
    press_origin: Option<egui::Pos2>,
    pressed: bool,
    released: bool,
    down: bool,
    shift: bool,
    jump: bool,
    double: bool,
    alt: bool,
    /// `Context::egui_is_using_pointer`: some widget has this press or drag.
    pointer_in_use: bool,
}

/// What the code surface should do with one pointer snapshot.
///
/// egui 0.37 does not consume `pointer.primary_pressed`. A scrollbar or a nav
/// button claims the pointer through `Sense` (`egui_is_using_pointer` /
/// `dragged_id`), and the raw position still lies on the row underneath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PointerIntent {
    None,
    SelectText,
    /// A drag that already started in the code viewport.
    DragText,
    StartNote,
    OpenNote,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PointerClaim {
    pub pressed: bool,
    pub down: bool,
    pub released: bool,
    /// Press began inside the code viewport, not on a nav button or the explain pane.
    pub press_in_code: bool,
    /// The code row under the pointer is the widget egui gave this press to.
    pub code_owns_pointer: bool,
    /// A scrollbar, nav button, or other widget already has this pointer.
    pub other_owns_pointer: bool,
    pub over_text: bool,
    pub over_gutter: bool,
    pub selecting: bool,
    pub noting: bool,
    pub jump: bool,
    pub alt: bool,
    pub double_click: bool,
    pub suppress: bool,
}

/// The code surface may start a press. A drag already in progress is separate.
pub(super) fn pointer_reaches_code(claim: &PointerClaim) -> bool {
    !claim.suppress && !claim.other_owns_pointer && claim.code_owns_pointer && claim.press_in_code
}

pub(super) fn pointer_intent(claim: PointerClaim) -> PointerIntent {
    // Crossing a scrollbar or a nav button must not steal a drag that started
    // on the code, and must not cancel the note that drag will open.
    if claim.selecting && (claim.down || claim.released) {
        return PointerIntent::DragText;
    }
    if claim.noting && !claim.down {
        return PointerIntent::OpenNote;
    }
    if !pointer_reaches_code(&claim)
        || claim.jump
        || claim.alt
        || claim.double_click
        || !claim.pressed
    {
        return PointerIntent::None;
    }
    if claim.over_gutter {
        return PointerIntent::StartNote;
    }
    if claim.over_text {
        return PointerIntent::SelectText;
    }
    PointerIntent::None
}

pub(super) fn press_started_in_code(
    origin: Option<egui::Pos2>,
    pos: Option<egui::Pos2>,
    use_pos_if_origin_gone: bool,
    viewport: Option<egui::Rect>,
) -> bool {
    let Some(rect) = viewport else {
        return false;
    };
    let point = match origin {
        Some(origin) => Some(origin),
        None if use_pos_if_origin_gone => pos,
        None => None,
    };
    point.is_some_and(|point| rect.contains(point))
}

fn response_owns_pointer(response: &egui::Response) -> bool {
    response.is_pointer_button_down_on() || response.clicked() || response.dragged()
}

/// The row's own `Response` for a press that began on that row.
///
/// `begin_pass` has already given the press to the widget under the pointer.
/// A flag saved during the previous paint is still false on that press.
fn code_row_owns_pointer(ctx: &egui::Context, geoms: &[RowGeom], pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    geoms.iter().any(|geom| {
        geom.rect.contains(pos)
            && ctx
                .read_response(geom.id)
                .is_some_and(|response| response_owns_pointer(&response))
    })
}

fn deletion_mark_owns_pointer(
    ctx: &egui::Context,
    marks: &[super::DeletionGeom],
    pos: Option<egui::Pos2>,
) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    marks.iter().any(|mark| {
        mark.rect.contains(pos)
            && ctx
                .read_response(mark.id)
                .is_some_and(|response| response_owns_pointer(&response))
    })
}

/// True when some widget other than the code row or a deletion mark has the pointer.
fn other_widget_owns(ctx: &egui::Context, code_owns: bool, mark_owns: bool) -> bool {
    if code_owns || mark_owns {
        return false;
    }
    ctx.egui_is_using_pointer() || ctx.dragged_id().is_some()
}

pub(super) struct PaintEnv<'a> {
    code: &'a mut CodeState,
    pointer: PointerFrame,
    line: Option<u32>,
    index: Option<&'a SymbolIndex>,
    tab_id: u64,
    occurrence: Option<&'a str>,
    gutter_span: Option<(u8, u32, u32)>,
    /// 0..1 brightness added to the jump target while the scroll eases in.
    pulse: f32,
    scroll_line: Option<u32>,
    split_ratio: f32,
    divider: &'a mut Option<egui::Rect>,
    track: &'a mut Option<egui::Rect>,
    find_hits: &'a [super::find::TextHit],
    find_active: Option<usize>,
    find_frame: &'a mut Option<super::find::FindFrame>,
    /// Extra gutter width reserved for deletion marks. Zero in split and file view.
    gutter_extra: f32,
    open_deletion: &'a mut Option<usize>,
    deletion_popup: &'a mut Option<egui::Rect>,
    notes: super::notes::NoteUi<'a>,
    /// Hover toolbar from the previous frame. A wheel over it still scrolls the code.
    hover_bar: Option<egui::Rect>,
    /// Code viewport from the previous frame, used to recognize the scrollbars.
    prior_viewport: Option<egui::Rect>,
}

pub(super) struct CenterPaint<'a> {
    pub(super) session: Option<&'a Session>,
    pub(super) mode: &'a mut DiffMode,
    pub(super) scroll_line: Option<u32>,
    pub(super) pulse: f32,
    pub(super) code: &'a mut CodeState,
    pub(super) split_ratio: f32,
    pub(super) divider: &'a mut Option<egui::Rect>,
    pub(super) track: &'a mut Option<egui::Rect>,
    pub(super) cmds: &'a mut Vec<Cmd>,
    pub(super) tab_id: u64,
    pub(super) occurrence: Option<&'a str>,
    pub(super) gutter_span: Option<(u8, u32, u32)>,
    pub(super) hunk_at: u32,
    pub(super) note_count: usize,
    pub(super) find_hits: &'a [super::find::TextHit],
    pub(super) find_active: Option<usize>,
    pub(super) find_frame: &'a mut Option<super::find::FindFrame>,
    pub(super) open_deletion: &'a mut Option<usize>,
    pub(super) deletion_popup: &'a mut Option<egui::Rect>,
    pub(super) notes: super::notes::NoteUi<'a>,
    /// Hover toolbar rect. The wheel over it belongs to the code scroll.
    pub(super) hover_bar: Option<egui::Rect>,
}

pub(super) struct Span<'a> {
    kind: Option<LineKind>,
    no: Option<u32>,
    text: &'a str,
    nav_line: Option<u32>,
    tokens: &'a [TokenSpan],
}

pub(super) struct SelCols {
    from: usize,
    to: usize,
    caret: bool,
}

pub(super) struct SelPaint<'a> {
    galley: &'a egui::Galley,
    origin: egui::Pos2,
    row_rect: egui::Rect,
    text: &'a str,
    row: usize,
    side: u8,
    selection: Option<CodeSelection>,
    focused: bool,
}

pub(super) fn paint_center(ui: &mut egui::Ui, view: CenterPaint<'_>) -> Option<IdentHit> {
    let CenterPaint {
        session,
        mode,
        scroll_line,
        pulse,
        code,
        split_ratio,
        divider,
        track,
        cmds,
        tab_id,
        occurrence,
        gutter_span,
        hunk_at,
        note_count,
        find_hits,
        find_active,
        find_frame,
        open_deletion,
        deletion_popup,
        notes,
        hover_bar,
    } = view;
    let prior_viewport = code.viewport;
    *notes.edit_id = None;
    *deletion_popup = None;
    *find_frame = None;
    let Some(session) = session else {
        code.geoms.clear();
        code.deletion_marks.clear();
        code.viewport = None;
        empty_state(ui);
        return None;
    };
    code.geoms.clear();
    code.deletion_marks.clear();
    code.scrolled = false;
    code.viewport = None;
    let mode = &mut *mode;
    ui.horizontal_wrapped(|ui| match &session.center {
        Center::Diff { path, fallback, .. } => {
            ui.monospace(path);
            ui.label("diff");
            if *fallback {
                ui.label("gitoxide could not read this diff, so the git binary loaded it.");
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
            ui.label("working tree, read only");
            if *truncated {
                ui.label("first 1 MB");
            }
            if ui.button("Note on this file").clicked() {
                cmds.push(Cmd::FileNote);
            }
        }
        Center::None => {
            ui.label("No file selected");
        }
    });
    if ui
        .button(format!("Notes ({note_count})"))
        .on_hover_text("Notes stored on this machine")
        .clicked()
    {
        cmds.push(Cmd::ToggleNotes);
    }
    let drawn = view_key(session, *mode);
    if code.view_key != drawn {
        code.view_key = drawn;
        code.selection = None;
        code.focused = false;
        code.deletion_marks.clear();
        *open_deletion = None;
    }
    match &session.center {
        Center::None => {
            code.viewport = None;
            ui.label("Pick a changed file, or open one from the file list.");
            None
        }
        Center::Diff { path, parsed, .. } => {
            if let Some(message) = crate::diff::empty_diff_message(parsed) {
                code.viewport = None;
                ui.label(message);
                let mut env = PaintEnv {
                    code,
                    pointer: pointer_frame(ui.ctx()),
                    line: session.highlight_line,
                    index: session.index_ready.then_some(&session.index),
                    pulse,
                    scroll_line,
                    split_ratio,
                    divider,
                    track,
                    tab_id,
                    occurrence,
                    gutter_span,
                    find_hits,
                    find_active,
                    find_frame,
                    gutter_extra: 0.0,
                    open_deletion,
                    deletion_popup,
                    notes,
                    hover_bar,
                    prior_viewport,
                };
                paint_loose_notes(ui, path, &mut env);
                return None;
            }
            if let Some(note) = &parsed.note {
                ui.label(note);
            }
            let split = *mode == DiffMode::Split;
            if split {
                ui.label("Base on the left. Change on the right.");
            }
            hunk_bar(ui, &parsed.lines, hunk_at, split, cmds);
            let mut env = PaintEnv {
                code,
                pointer: pointer_frame(ui.ctx()),
                line: session.highlight_line,
                index: session.index_ready.then_some(&session.index),
                pulse,
                scroll_line,
                split_ratio,
                divider,
                track,
                tab_id,
                occurrence,
                gutter_span,
                find_hits,
                find_active,
                find_frame,
                gutter_extra: 0.0,
                open_deletion,
                deletion_popup,
                notes,
                hover_bar,
                prior_viewport,
            };
            show_diff(
                ui,
                path,
                parsed,
                split,
                side(&session.highlights, path, true),
                side(&session.highlights, path, false),
                &mut env,
            )
        }
        Center::File { path, lines, .. } => {
            let mut ignored_divider = None;
            let mut ignored_track = None;
            let mut env = PaintEnv {
                code,
                pointer: pointer_frame(ui.ctx()),
                line: session.highlight_line,
                index: session.index_ready.then_some(&session.index),
                pulse,
                scroll_line,
                split_ratio,
                divider: &mut ignored_divider,
                track: &mut ignored_track,
                tab_id,
                occurrence,
                gutter_span,
                find_hits,
                find_active,
                find_frame,
                gutter_extra: 0.0,
                open_deletion,
                deletion_popup,
                notes,
                hover_bar,
                prior_viewport,
            };
            show_file(
                ui,
                path,
                lines,
                side(&session.highlights, path, true),
                &mut env,
            )
        }
    }
}

pub(super) fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

pub(super) fn content_hash(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hash;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn run_highlight(job: HighlightJob) -> HighlightDone {
    if let Some(text) = &job.file_text {
        let file_hash = content_hash(text);
        let new_side = crate::highlight::highlight_source(&job.path, text);
        return HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_hash: Some(file_hash),
            new_side,
            old_side: None,
        };
    }
    let new_side = crate::git::show_blob(&job.root, &job.review, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    let old_side = crate::git::show_blob(&job.root, &old_rev, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_hash: None,
        new_side,
        old_side,
    }
}

pub(super) fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a Git working tree.");
    ui.label("Pass a path to cargo run, type one above, or use Browse.");
    ui.monospace("cargo run -- path/to/repo");
}

/// Previous, the current index, and Next. Not one button per hunk.
pub(super) struct HunkToolbar {
    pub previous: bool,
    pub counter: String,
    pub next: bool,
}

impl HunkToolbar {
    /// The only widgets the bar draws, in order.
    pub(super) fn widgets(&self) -> [&str; 3] {
        ["Previous hunk", self.counter.as_str(), "Next hunk"]
    }
}

/// `None` when the file has no hunks, so the bar does not show a fake `1 / 1`.
/// The counter is the 1-based index of `current`, or `0 / N` when none is selected.
pub(super) fn hunk_toolbar(marks: &[crate::diff::HunkMark], current: u32) -> Option<HunkToolbar> {
    let count = marks.len();
    if count == 0 {
        return None;
    }
    let index = marks.iter().position(|mark| mark.line == current);
    let shown = index.map_or(0, |index| index + 1);
    Some(HunkToolbar {
        previous: crate::diff::prev_hunk(marks, current).is_some(),
        counter: format!("{shown} / {count}"),
        next: crate::diff::next_hunk(marks, current).is_some(),
    })
}

pub(super) fn hunk_bar(
    ui: &mut egui::Ui,
    lines: &[DiffLine],
    current: u32,
    split: bool,
    cmds: &mut Vec<Cmd>,
) {
    let marks = crate::diff::hunk_marks(lines);
    let Some(bar) = hunk_toolbar(&marks, current) else {
        return;
    };
    let unified = if split {
        None
    } else {
        Some(crate::diff::unified_model(lines))
    };
    let reveal = |mark: &crate::diff::HunkMark| hunk_reveal(mark, split, unified.as_ref());
    let previous = crate::diff::prev_hunk(&marks, current);
    let next = crate::diff::next_hunk(&marks, current);
    let widgets = bar.widgets();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(bar.previous, egui::Button::new(widgets[0]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && let Some(mark) = previous
        {
            cmds.push(reveal(mark));
        }
        ui.label(widgets[1]);
        if ui
            .add_enabled(bar.next, egui::Button::new(widgets[2]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && let Some(mark) = next
        {
            cmds.push(reveal(mark));
        }
    });
}

/// Scroll target for one hunk. `row` is a 1-based viewport row. The source
/// line is only the button identity and, in split, the pulsed gutter number.
fn hunk_reveal(
    mark: &crate::diff::HunkMark,
    split: bool,
    unified: Option<&crate::diff::UnifiedModel<'_>>,
) -> Cmd {
    let nav = if split {
        Some(mark.line)
    } else {
        unified
            .and_then(|model| model.rows.get(mark.unified_row))
            .and_then(|row| row.new_no)
    };
    Cmd::RevealHunk {
        line: mark.line,
        row: crate::diff::hunk_scroll_row(mark, split),
        nav,
    }
}

pub(super) fn show_diff(
    ui: &mut egui::Ui,
    path: &str,
    parsed: &ParsedDiff,
    split: bool,
    new_side: Option<&Highlighted>,
    old_side: Option<&Highlighted>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let unified = if split {
        None
    } else {
        Some(crate::diff::unified_model(&parsed.lines))
    };
    if let Some(model) = &unified {
        let stale = env
            .open_deletion
            .is_some_and(|index| model.marks.get(index).is_none());
        if stale {
            *env.open_deletion = None;
        }
        env.gutter_extra = deletion_gutter_extra(ui, model);
    } else {
        env.gutter_extra = 0.0;
    }
    let mapped = if split {
        super::viewer::map_split(&parsed.rows)
    } else {
        super::viewer::map_unified(&parsed.lines)
    };
    let layout = note_layout(path, &mapped, env);
    let scroll_line = env.scroll_line;
    let scroll_target = draft_target(&layout, env);
    let salt = format!("diff:{}:{path}:{split}", env.tab_id);
    let (hit, viewport, offset) = scroll_document(
        ui,
        &salt,
        &layout,
        scroll_line,
        scroll_target,
        CodeWheel {
            hover_bar: env.hover_bar,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| match placed.strip {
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
                if let Some(model) = &unified {
                    let row = &model.rows[index];
                    let hit = paint_row(ui, path, index, &unified_spans(row, new_side), env);
                    paint_deletion_marks(ui, env, &row.marks, &model.marks);
                    hit
                } else if split {
                    let row = &parsed.rows[index];
                    if matches!(row.left_kind, Some(LineKind::Hunk)) {
                        paint_row(ui, path, index, &hunk_span(row), env)
                    } else {
                        paint_row(ui, path, index, &split_spans(row, new_side, old_side), env)
                    }
                } else {
                    None
                }
            }
            super::viewer::Strip::Block { key, span, .. } => {
                paint_block_strip(ui, placed, span, key, env, split);
                None
            }
        },
    );
    remember_scroll(env.code, viewport, offset);
    if let Some(viewport) = viewport {
        if split {
            let inner = (viewport.width() - SPLIT_GAP).max(1.0);
            let left_w = split_left_width(inner, env.split_ratio);
            *env.find_frame = Some(super::find::FindFrame::split(viewport, left_w));
            let x = viewport.left() + left_w + SPLIT_GAP * 0.5;
            *env.track = Some(viewport);
            *env.divider = Some(egui::Rect::from_min_max(
                egui::pos2(x - 3.0, viewport.top()),
                egui::pos2(x + 3.0, viewport.bottom()),
            ));
            ui.painter().vline(
                x,
                viewport.y_range(),
                egui::Stroke::new(1.0, egui::Color32::from_gray(96)),
            );
        } else {
            *env.find_frame = Some(super::find::FindFrame::unified(viewport));
            *env.track = None;
            *env.divider = None;
        }
    } else {
        *env.track = None;
        *env.divider = None;
    }
    if let Some(model) = &unified {
        let open = *env.open_deletion;
        let anchor = open.and_then(|index| {
            env.code
                .deletion_marks
                .iter()
                .find(|mark| mark.index == index)
                .map(|mark| mark.rect)
        });
        if let Some(index) = open
            && let Some(anchor) = anchor
            && let Some(mark) = model.marks.get(index)
        {
            let (rect, deleted) =
                show_deletion_frame(ui.ctx(), anchor, mark, env.tab_id, index, path);
            *env.deletion_popup = Some(rect);
            if deleted.is_some() {
                return deleted;
            }
        }
    }
    hit
}

pub(super) fn show_file(
    ui: &mut egui::Ui,
    path: &str,
    lines: &[String],
    colored: Option<&Highlighted>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let mapped = super::viewer::map_file(lines.len());
    let layout = note_layout(path, &mapped, env);
    let scroll_line = env.scroll_line;
    let scroll_target = draft_target(&layout, env);
    let salt = format!("file:{}:{path}", env.tab_id);
    let (hit, viewport, offset) = scroll_document(
        ui,
        &salt,
        &layout,
        scroll_line,
        scroll_target,
        CodeWheel {
            hover_bar: env.hover_bar,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| match placed.strip {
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
                let line_no = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
                let span = Span {
                    kind: None,
                    no: Some(line_no),
                    text: lines[index].as_str(),
                    nav_line: Some(line_no),
                    tokens: line_tokens(colored, Some(line_no)),
                };
                paint_row(ui, path, index, &[span], env)
            }
            super::viewer::Strip::Block { key, span, .. } => {
                paint_block_strip(ui, placed, span, key, env, false);
                None
            }
        },
    );
    remember_scroll(env.code, viewport, offset);
    if let Some(viewport) = viewport {
        *env.find_frame = Some(super::find::FindFrame::unified(viewport));
    }
    hit
}

fn note_layout(
    path: &str,
    mapped: &super::viewer::MappedRows,
    env: &PaintEnv<'_>,
) -> super::viewer::ViewerLayout {
    let attachments =
        super::notes::inline_attachments(path, env.notes.notes, env.notes.draft.as_ref());
    super::viewer::layout_document(
        mapped,
        &attachments,
        ROW_H,
        super::viewer::review_block_height,
    )
}

fn draft_target(
    layout: &super::viewer::ViewerLayout,
    env: &mut PaintEnv<'_>,
) -> Option<(f32, f32)> {
    if !*env.notes.draft_scroll {
        return None;
    }
    let found = layout
        .strip_for_key(super::viewer::DRAFT_KEY)
        .map(|strip| (strip.y, strip.height));
    if found.is_some() {
        *env.notes.draft_scroll = false;
    }
    found
}

fn paint_loose_notes(ui: &mut egui::Ui, path: &str, env: &mut PaintEnv<'_>) {
    let mapped = super::viewer::map_file(0);
    let layout = note_layout(path, &mapped, env);
    if layout.strips.is_empty() {
        return;
    }
    let scroll_target = draft_target(&layout, env);
    let salt = format!("notes:{}:{path}", env.tab_id);
    let (_hit, viewport, offset) = scroll_document(
        ui,
        &salt,
        &layout,
        None,
        scroll_target,
        CodeWheel {
            hover_bar: env.hover_bar,
            prior_viewport: env.prior_viewport,
        },
        |ui, placed| {
            if let super::viewer::Strip::Block { key, span, .. } = placed.strip {
                paint_block_strip(ui, placed, span, key, env, false);
            }
            None
        },
    );
    remember_scroll(env.code, viewport, offset);
}

fn paint_block_strip(
    ui: &mut egui::Ui,
    placed: &super::viewer::PlacedStrip,
    span: super::viewer::BlockSpan,
    key: u64,
    env: &mut PaintEnv<'_>,
    split: bool,
) {
    let width = ui.available_width().max(1.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, placed.height));
    let visual = block_rect(rect, span, split, env.split_ratio);
    super::notes::paint_inline_block(ui, visual, key, &mut env.notes);
}

fn block_rect(
    full: egui::Rect,
    span: super::viewer::BlockSpan,
    split: bool,
    ratio: f32,
) -> egui::Rect {
    let super::viewer::BlockSpan::Pane(side) = span else {
        return inset_block(full);
    };
    if !split {
        return inset_block(full);
    }
    let (x, width) = block_column(full.width(), ratio, side);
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

/// Left edge and width of one pane inside a split row of `full` pixels.
pub(super) fn block_column(full: f32, ratio: f32, side: u8) -> (f32, f32) {
    let inner = (full - SPLIT_GAP).max(1.0);
    let left = split_left_width(inner, ratio);
    if side == 0 {
        (0.0, left)
    } else {
        let x = left + SPLIT_GAP;
        (x, (inner - left).max(1.0))
    }
}

/// Next code scroll offset after one wheel delta.
///
/// `delta` is egui's `smooth_scroll_delta`. Positive Y moves the content down
/// and decreases the offset. The code `ScrollArea` ignores that delta when the
/// pointer is over the hover toolbar, because the toolbar is a foreground
/// area. The delta still belongs to the code. A scrollbar already receives the
/// wheel, so this leaves `offset` alone.
pub(super) fn code_scroll_after_wheel(
    offset: egui::Vec2,
    delta: egui::Vec2,
    pointer: egui::Pos2,
    toolbar: egui::Rect,
    scrollbars: &[egui::Rect],
) -> egui::Vec2 {
    if scrollbars.iter().any(|bar| bar.contains(pointer)) {
        return offset;
    }
    if toolbar.contains(pointer) {
        return offset - delta;
    }
    offset
}

fn scrollbar_rects(viewport: Option<egui::Rect>, width: f32) -> Vec<egui::Rect> {
    let Some(viewport) = viewport else {
        return Vec::new();
    };
    let width = width.max(1.0);
    vec![
        egui::Rect::from_min_max(
            egui::pos2(viewport.right() - width, viewport.top()),
            viewport.right_bottom(),
        ),
        egui::Rect::from_min_max(
            egui::pos2(viewport.left(), viewport.bottom() - width),
            viewport.right_bottom(),
        ),
    ]
}

fn toolbar_scroll_offset(
    ui: &egui::Ui,
    scroll_id: egui::Id,
    toolbar: Option<egui::Rect>,
    prior_viewport: Option<egui::Rect>,
) -> Option<egui::Vec2> {
    let toolbar = toolbar?;
    let pointer = ui.input(|input| input.pointer.hover_pos())?;
    let delta = ui.input(|input| input.smooth_scroll_delta);
    if delta == egui::Vec2::ZERO {
        return None;
    }
    let offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        .map(|state| state.unclamped_offset())
        .unwrap_or(egui::Vec2::ZERO);
    let bars = scrollbar_rects(prior_viewport, ui.spacing().scroll.bar_width);
    let next = code_scroll_after_wheel(offset, delta, pointer, toolbar, &bars);
    (next != offset).then_some(next)
}

/// Previous-frame toolbar and code viewport.
///
/// A wheel over the toolbar still belongs to this scroll. The viewport locates
/// the scrollbars, which already receive the wheel.
#[derive(Clone, Copy)]
struct CodeWheel {
    hover_bar: Option<egui::Rect>,
    prior_viewport: Option<egui::Rect>,
}

fn scroll_document(
    ui: &mut egui::Ui,
    salt: &str,
    layout: &super::viewer::ViewerLayout,
    scroll_line: Option<u32>,
    scroll_target: Option<(f32, f32)>,
    wheel: CodeWheel,
    mut draw: impl FnMut(&mut egui::Ui, &super::viewer::PlacedStrip) -> Option<IdentHit>,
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
    if let Some(next) = toolbar_scroll_offset(ui, scroll_id, wheel.hover_bar, wheel.prior_viewport)
    {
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
            if let Some((y, height)) = scroll_target {
                ease_to_y(ui, origin, y, height);
            } else if let Some(line) = scroll_line {
                ease_to_code_row(ui, layout, line, origin);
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

fn remember_scroll(
    code: &mut super::CodeState,
    viewport: Option<egui::Rect>,
    offset: Option<egui::Vec2>,
) {
    code.viewport = viewport;
    if let Some(offset) = offset {
        code.scrolled = code.scroll_offset.is_some_and(|prev| prev != offset);
        code.scroll_offset = Some(offset);
    }
}

fn visible_strips(
    strips: &[super::viewer::PlacedStrip],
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

fn ease_to_code_row(
    ui: &mut egui::Ui,
    layout: &super::viewer::ViewerLayout,
    line: u32,
    origin: f32,
) {
    let row = line.saturating_sub(1) as usize;
    let placed = layout
        .strips
        .iter()
        .find(|placed| matches!(placed.strip, super::viewer::Strip::Code { row: found, .. } if found == row))
        .or_else(|| {
            layout.strips.iter().rev().find(|placed| {
                matches!(placed.strip, super::viewer::Strip::Code { .. })
            })
        });
    if let Some(placed) = placed {
        ease_to_y(ui, origin, placed.y, placed.height);
    }
}

/// Scroll toward a document y over [`JUMP_SECS`] when it is outside the viewport.
/// A block already on screen is left where it is.
fn ease_to_y(ui: &mut egui::Ui, origin: f32, y: f32, height: f32) {
    let top = origin + y;
    let clip = ui.clip_rect();
    let rect = egui::Rect::from_min_max(
        egui::pos2(clip.left(), top),
        egui::pos2(clip.right(), top + height),
    );
    let in_view = rect.top() >= clip.top() - 1.0 && rect.bottom() <= clip.bottom() + 1.0;
    if in_view {
        return;
    }
    ui.scroll_to_rect_animation(
        rect,
        Some(egui::Align::Center),
        egui::style::ScrollAnimation::duration(JUMP_SECS),
    );
}

/// 0-based index for a 1-based viewport row. The argument is a row, not a
/// source line, so callers must not pass `line` from a diff hunk.
///
/// The document scroller finds the placed code strip instead. Hunk tests still
/// check this row map.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn scrolled_row(row: u32, rows: usize) -> Option<usize> {
    if rows == 0 {
        return None;
    }
    Some((row.saturating_sub(1) as usize).min(rows - 1))
}

pub(super) fn unified_spans<'a>(
    line: &'a UnifiedRow<'a>,
    new_side: Option<&'a Highlighted>,
) -> [Span<'a>; 1] {
    let (no, tokens) = match line.kind {
        LineKind::Added | LineKind::Context => (line.new_no, line_tokens(new_side, line.new_no)),
        LineKind::Hunk | LineKind::Removed => (None, &[][..]),
    };
    [Span {
        kind: Some(line.kind),
        no,
        text: line.text,
        nav_line: no,
        tokens,
    }]
}

fn deletion_gutter_extra(ui: &egui::Ui, model: &UnifiedModel<'_>) -> f32 {
    let slots = model
        .rows
        .iter()
        .map(|row| row.marks.len())
        .max()
        .unwrap_or(0);
    if slots == 0 {
        return 0.0;
    }
    let chip = model
        .marks
        .iter()
        .map(|mark| deletion_chip_width(ui, &crate::diff::deletion_mark_label(mark.lines.len())))
        .fold(0.0_f32, f32::max);
    let gaps = 2.0 * slots.saturating_sub(1) as f32;
    chip * slots as f32 + gaps + 4.0
}

fn deletion_chip_width(ui: &egui::Ui, label: &str) -> f32 {
    mark_galley(ui, label).rect.width() + 8.0
}

fn mark_galley(ui: &egui::Ui, text: &str) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.append(
        text,
        0.0,
        egui::TextFormat::simple(
            egui::FontId::monospace(CODE_SIZE),
            egui::Color32::from_rgb(255, 206, 206),
        ),
    );
    ui.painter().layout_job(job)
}

fn paint_deletion_marks(
    ui: &mut egui::Ui,
    env: &mut PaintEnv<'_>,
    row_marks: &[usize],
    marks: &[DeletionMark<'_>],
) {
    if row_marks.is_empty() {
        return;
    }
    let Some(row_rect) = env.code.geoms.last().map(|geom| geom.rect) else {
        return;
    };
    let mut x = row_rect.left() + 2.0;
    for &index in row_marks {
        let Some(mark) = marks.get(index) else {
            continue;
        };
        let label = crate::diff::deletion_mark_label(mark.lines.len());
        let galley = mark_galley(ui, &label);
        let width = galley.rect.width() + 8.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, row_rect.top() + 1.0),
            egui::vec2(width, ROW_H - 2.0),
        );
        let id = ui.make_persistent_id(("unified-deletion-mark", index));
        let open = *env.open_deletion == Some(index);
        let tip = if open {
            "Hide deleted lines".to_owned()
        } else if mark.lines.len() == 1 {
            "Show 1 deleted line".to_owned()
        } else {
            format!("Show {} deleted lines", mark.lines.len())
        };
        let response = ui
            .interact(rect, id, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip);
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let bg = if open {
            egui::Color32::from_rgb(128, 46, 54)
        } else {
            egui::Color32::from_rgb(92, 34, 40)
        };
        ui.painter().rect_filled(rect, 4.0, bg);
        ui.painter().galley(
            egui::pos2(rect.left() + 4.0, rect.top() + 1.0),
            galley,
            egui::Color32::from_rgb(255, 206, 206),
        );
        env.code.deletion_marks.push(super::DeletionGeom {
            id: response.id,
            index,
            rect,
        });
        x += width + 2.0;
    }
}

fn show_deletion_frame(
    ctx: &egui::Context,
    anchor: egui::Rect,
    mark: &DeletionMark<'_>,
    tab_id: u64,
    mark_index: usize,
    file: &str,
) -> (egui::Rect, Option<IdentHit>) {
    let screen = ctx.viewport_rect();
    let room_below = screen.bottom() - anchor.bottom();
    let (pos, pivot) = if room_below > 80.0 {
        (
            anchor.left_bottom() + egui::vec2(0.0, 2.0),
            egui::Align2::LEFT_TOP,
        )
    } else {
        (
            anchor.left_top() + egui::vec2(0.0, -2.0),
            egui::Align2::LEFT_BOTTOM,
        )
    };
    let mut picked = None;
    let shown = egui::Area::new(egui::Id::unique((
        "unified-deletion-frame",
        tab_id,
        mark_index,
    )))
    .order(egui::Order::Foreground)
    .fixed_pos(pos)
    .pivot(pivot)
    .movable(false)
    .interactable(true)
    .constrain(true)
    .show(ctx, |ui| {
        let mut frame = egui::Frame::popup(ui.style());
        frame.fill = egui::Color32::from_rgb(48, 20, 24);
        frame.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(168, 84, 90));
        frame.show(ui, |ui| {
            ui.set_min_width(160.0);
            ui.set_max_width(680.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::both()
                .max_height(240.0)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for line in &mark.lines {
                        let body = match line.old_no {
                            Some(number) => format!("\u{2212}{number:>4}  {}", line.text),
                            None => format!("\u{2212}      {}", line.text),
                        };
                        let response = ui.add(
                            egui::Label::new(
                                egui::RichText::new(body)
                                    .monospace()
                                    .size(CODE_SIZE)
                                    .color(egui::Color32::from_rgb(255, 214, 214)),
                            )
                            .sense(egui::Sense::click())
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        if response.clicked()
                            && let Some(name) = super::explain::deleted_line_query(line.text)
                        {
                            let byte = line.text.find(&name);
                            let start = byte
                                .map(|byte| line.text[..byte].chars().count())
                                .unwrap_or(0);
                            picked = Some(IdentHit {
                                name: name.clone(),
                                file: file.to_owned(),
                                line: line.old_no,
                                column: byte.and_then(|byte| u32::try_from(byte).ok()),
                                start,
                                end: start + name.chars().count(),
                                side: 0,
                                token: response.rect,
                                role: NameRole::Value,
                                jump: false,
                                new_tab: false,
                                explain: super::explain::explain_pane_for_span(
                                    false,
                                    0,
                                    Some(LineKind::Removed),
                                ),
                            });
                        }
                    }
                });
        });
    });
    (shown.response.rect, picked)
}

fn deletion_target(
    marks: &[super::DeletionGeom],
    popup: Option<egui::Rect>,
    open: Option<usize>,
    pos: egui::Pos2,
) -> Option<DeletionClick> {
    if let Some(mark) = marks
        .iter()
        .find(|mark| mark.rect.contains(pos))
        .map(|mark| mark.index)
    {
        return Some(DeletionClick::Mark(mark));
    }
    open?;
    if popup.is_some_and(|rect| rect.expand(4.0).contains(pos)) {
        Some(DeletionClick::InsideFrame)
    } else {
        Some(DeletionClick::Outside)
    }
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
            nav_line: match row.left_kind {
                Some(LineKind::Removed | LineKind::Context) => row.left_no,
                Some(LineKind::Added | LineKind::Hunk) | None => None,
            },
            tokens: side_tokens(row.left_kind, row.left_no, new_side, old_side),
        },
        Span {
            kind: row.right_kind,
            no: row.right_no,
            text: row.right_text.as_deref().unwrap_or(""),
            nav_line: match row.right_kind {
                Some(LineKind::Removed | LineKind::Hunk) | None => None,
                Some(LineKind::Added | LineKind::Context) => row.right_no,
            },
            tokens: side_tokens(row.right_kind, row.right_no, new_side, old_side),
        },
    ]
}

pub(super) fn side_tokens<'a>(
    kind: Option<LineKind>,
    no: Option<u32>,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> &'a [TokenSpan] {
    match kind {
        Some(LineKind::Removed) => line_tokens(old_side, no),
        Some(LineKind::Added | LineKind::Context) => line_tokens(new_side, no),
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
        .get(no.saturating_sub(1) as usize)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub(super) fn side<'a>(
    highlights: &'a Option<FileHighlights>,
    path: &str,
    new_side: bool,
) -> Option<&'a Highlighted> {
    let highlights = highlights.as_ref()?;
    if highlights.path != path {
        return None;
    }
    if new_side {
        highlights.new_side.as_ref()
    } else {
        highlights.old_side.as_ref()
    }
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

pub(super) fn paint_row(
    ui: &mut egui::Ui,
    file: &str,
    row: usize,
    spans: &[Span<'_>],
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let available = ui.available_width().max(1.0);
    let split = spans.len() > 1;
    let gutter_extra = env.gutter_extra;
    let galleys: Vec<_> = spans
        .iter()
        .map(|span| {
            let (_bg, fg) = line_colors(span.kind, false, 0.0);
            ui.painter()
                .layout_job(code_job(span.text, span.tokens, fg))
        })
        .collect();
    let widths: Vec<f32> = if split {
        let inner = (available - SPLIT_GAP).max(1.0);
        let left = split_left_width(inner, env.split_ratio);
        vec![left, (inner - left).max(1.0)]
    } else {
        galleys
            .iter()
            .map(|galley| (GUTTER_W + gutter_extra + galley.rect.width() + 16.0).max(available))
            .collect()
    };
    let total = if split {
        available
    } else {
        widths.iter().copied().sum::<f32>().max(available)
    };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(total, ROW_H), egui::Sense::click_and_drag());
    let row_owns = response_owns_pointer(&response);
    // The viewport rect is stored after these rows paint, so it is empty here.
    // The row response is the press that began on this row. A scrollbar or a
    // nav button has its own response, and this one stays idle.
    let press_in_code = row_owns
        || press_started_in_code(
            env.pointer.press_origin,
            env.pointer.pos,
            env.pointer.pressed || env.pointer.double,
            env.code.viewport,
        );
    let other_owns = env.pointer.pointer_in_use && !row_owns;
    let font = egui::FontId::monospace(CODE_SIZE);
    let pointer = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos());
    let mut x = rect.left();
    let mut hit = None;
    let mut saw_secondary_ident = false;
    for (index, ((span, width), galley)) in spans.iter().zip(widths).zip(galleys).enumerate() {
        let side = u8::try_from(index).unwrap_or(u8::MAX);
        let span_rect =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(width, ROW_H));
        let painter = ui
            .painter()
            .with_clip_rect(span_rect.intersect(ui.clip_rect()));
        let text_pos = egui::pos2(
            span_rect.left() + GUTTER_W + gutter_extra,
            span_rect.top() + 1.0,
        );
        if let Some(pos) = pointer {
            hover_code_cursor(ui, pos, span_rect, text_pos.x, span.no);
        }
        let over_text = env
            .pointer
            .pos
            .is_some_and(|pos| span_rect.contains(pos) && pos.x >= text_pos.x);
        let over_gutter = env
            .pointer
            .pos
            .is_some_and(|pos| span_rect.contains(pos) && pos.x < text_pos.x);
        let claim = PointerClaim {
            pressed: env.pointer.pressed,
            down: env.pointer.down,
            released: env.pointer.released,
            press_in_code,
            code_owns_pointer: row_owns,
            other_owns_pointer: other_owns,
            over_text,
            over_gutter,
            selecting: env
                .code
                .selection
                .is_some_and(|selection| selection.dragging),
            noting: false,
            jump: env.pointer.jump,
            alt: env.pointer.alt,
            double_click: env.pointer.double,
            suppress: env.code.suppress_press,
        };
        if env.pointer.double
            && !env.pointer.jump
            && pointer_reaches_code(&claim)
            && over_text
            && let Some(pos) = env.pointer.pos
        {
            let col = char_at(&galley, text_pos, pos);
            if let Some(selection) = word_selection(span.text, col, row, side) {
                env.code.selection = Some(selection);
                env.code.focused = true;
                env.code.pressed_inside = true;
            }
        } else if pointer_intent(claim) == PointerIntent::SelectText
            && let Some(pos) = env.pointer.pos
        {
            apply_press(
                &mut env.code.selection,
                LocHit {
                    loc: TextLoc {
                        row,
                        col: char_at(&galley, text_pos, pos),
                    },
                    side,
                },
                env.pointer.shift,
            );
            if !env.pointer.down
                && let Some(selection) = &mut env.code.selection
            {
                selection.dragging = false;
            }
            env.code.focused = true;
            env.code.pressed_inside = true;
        }
        env.code.geoms.push(RowGeom {
            id: response.id,
            row,
            side,
            origin: text_pos,
            rect: span_rect,
            galley: galley.clone(),
            line_no: span.no,
        });
        let highlighted = env.line.is_some() && env.line == span.nav_line;
        let pulse = if highlighted { env.pulse } else { 0.0 };
        let (bg, fg) = line_colors(span.kind, highlighted, pulse);
        if bg != egui::Color32::TRANSPARENT {
            painter.rect_filled(span_rect, 0.0, bg);
        }
        if let Some((marked_side, start, end)) = env.gutter_span
            && marked_side == side
            && let Some(line_no) = span.no
            && (start..=end).contains(&line_no)
        {
            painter.rect_filled(
                note_line_band(span_rect, text_pos.x),
                0.0,
                egui::Color32::from_rgba_unmultiplied(120, 160, 255, 80),
            );
        }
        painter.text(
            egui::pos2(span_rect.left() + gutter_extra + 4.0, span_rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            gutter_label(span.kind, span.no),
            font.clone(),
            egui::Color32::from_gray(145),
        );
        if let Some(name) = env.occurrence {
            paint_occurrences(&painter, &galley, text_pos, span.text, name);
        }
        if !env.find_hits.is_empty() {
            paint_find_hits(
                &painter,
                &galley,
                text_pos,
                span_rect,
                env.find_hits,
                env.find_active,
                (row, side),
            );
        }
        painter.galley(text_pos, galley.clone(), fg);
        paint_text_selection(
            &painter,
            &SelPaint {
                galley: &galley,
                origin: text_pos,
                row_rect: span_rect,
                text: span.text,
                row,
                side,
                selection: env.code.selection,
                focused: env.code.focused,
            },
        );
        if env.pointer.jump
            && let Some(line_no) = span.nav_line
            && let Some(index) = env.index
            && let Some(pos) = pointer
            && span_rect.contains(pos)
            && pos.x >= text_pos.x
            && let Some((name, start, end)) = ident_at_cursor(span.text, &galley, pos - text_pos)
            && hovered_underline_names(
                span.text,
                span.tokens,
                index,
                file,
                line_no,
                Some(&name),
                Some(column_byte(span.text, start)),
            )
            .iter()
            .any(|found| found == &name)
        {
            paint_underline(ui, &galley, text_pos, start, end);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if let Some(pos) = pointer
            && span_rect.contains(pos)
            && pos.x >= text_pos.x
            && let Some((name, start, end)) = ident_at_cursor(span.text, &galley, pos - text_pos)
        {
            let token = token_rect(&galley, text_pos, start, end);
            let byte = column_byte(span.text, start);
            let role = span.nav_line.map_or(NameRole::Value, |line_no| {
                env.index
                    .map(|index| index.role_at(file, line_no, byte))
                    .unwrap_or(NameRole::Value)
            });
            let linkable = span.nav_line.is_some_and(|line_no| {
                env.index.is_some_and(|index| {
                    !in_string_or_comment(span.text, span.tokens, start, end)
                        && index
                            .resolve_at_byte(&name, file, line_no, byte)
                            .is_some_and(|resolved| resolved.unique)
                })
            });
            let activation = symbol_activation(
                env.pointer.alt,
                env.pointer.jump,
                env.pointer.double,
                linkable,
            );
            let column = span.nav_line.map(|_| byte);
            let explain = super::explain::explain_pane_for_span(split, side, span.kind);
            if response.secondary_clicked() {
                env.code.menu_ident = Some(MenuIdent {
                    name: name.clone(),
                    file: file.to_owned(),
                    line: span.nav_line,
                    column,
                    role,
                    explain,
                });
                saw_secondary_ident = true;
            }
            hit = Some(IdentHit {
                name,
                file: file.to_owned(),
                line: span.nav_line,
                column,
                start,
                end,
                side,
                token,
                role,
                explain,
                jump: response.clicked()
                    && activation == SymbolActivation::LocalJump
                    && pointer_wants_jump(env.pointer.jump, env.pointer.double),
                new_tab: response.clicked() && activation == SymbolActivation::NewTab,
            });
        }
        x += width;
        if split && index == 0 {
            x += SPLIT_GAP;
        }
    }
    if response.secondary_clicked() && !saw_secondary_ident {
        env.code.menu_ident = None;
    }
    let show_menu = selection_nonempty(env.code.selection)
        || env.code.menu_ident.is_some()
        || response.secondary_clicked()
        || response.context_menu_opened();
    if show_menu {
        response.context_menu(|ui| {
            let can_copy = selection_nonempty(env.code.selection);
            if ui
                .add_enabled(can_copy, egui::Button::new("Copy"))
                .clicked()
            {
                env.code.copy_menu = true;
                ui.close();
            }
            if let Some(ident) = env.code.menu_ident.clone() {
                if ui.button("Call path to here").clicked() {
                    env.code.menu_pick = Some(MenuPick::CallPath {
                        name: ident.name.clone(),
                        file: ident.file.clone(),
                        line: ident.line,
                        explain: ident.explain,
                    });
                    ui.close();
                }
                if ui.button("Open definition").clicked() {
                    env.code.menu_pick = Some(MenuPick::Open {
                        name: ident.name.clone(),
                        file: ident.file.clone(),
                        line: ident.line,
                        column: ident.column,
                        new_tab: false,
                        role: ident.role,
                        explain: ident.explain,
                    });
                    ui.close();
                }
                if ui.button("Open in new tab").clicked() {
                    env.code.menu_pick = Some(MenuPick::Open {
                        name: ident.name,
                        file: ident.file,
                        line: ident.line,
                        column: ident.column,
                        new_tab: true,
                        role: ident.role,
                        explain: ident.explain,
                    });
                    ui.close();
                }
            }
        });
    }
    hit
}

pub(super) fn code_job(
    text: &str,
    tokens: &[TokenSpan],
    fallback: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let format = |color| egui::TextFormat::simple(egui::FontId::monospace(CODE_SIZE), color);
    if text.is_empty() {
        job.append(" ", 0.0, format(fallback));
        return job;
    }
    let mut cursor = 0usize;
    for token in tokens {
        let start = (token.start as usize).min(text.len());
        let end = (token.end as usize).min(text.len());
        if end <= cursor
            || start >= text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            continue;
        }
        let start = start.max(cursor);
        if !text.is_char_boundary(start) {
            continue;
        }
        if start > cursor {
            job.append(&text[cursor..start], 0.0, format(fallback));
        }
        job.append(&text[start..end], 0.0, format(token_color(token.kind)));
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        job.append(&text[cursor..], 0.0, format(fallback));
    }
    job
}

pub(super) fn token_color(kind: TokenKind) -> egui::Color32 {
    match kind {
        TokenKind::Keyword => egui::Color32::from_rgb(198, 160, 246),
        TokenKind::Function => egui::Color32::from_rgb(130, 190, 255),
        TokenKind::Type => egui::Color32::from_rgb(120, 210, 190),
        TokenKind::String => egui::Color32::from_rgb(230, 190, 120),
        TokenKind::Number | TokenKind::Constant => egui::Color32::from_rgb(255, 170, 110),
        TokenKind::Comment => egui::Color32::from_rgb(148, 156, 168),
        TokenKind::Property => egui::Color32::from_rgb(160, 200, 255),
        TokenKind::Punct => egui::Color32::from_rgb(176, 184, 196),
        TokenKind::Variable => egui::Color32::from_rgb(226, 230, 236),
    }
}

/// Line numbers that open a note use a pointing hand. The code itself stays a text cursor.
pub(super) fn hover_code_cursor(
    ui: &egui::Ui,
    pos: egui::Pos2,
    span_rect: egui::Rect,
    text_x: f32,
    line_no: Option<u32>,
) {
    if !span_rect.contains(pos) {
        return;
    }
    if pos.x < text_x {
        if line_no.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
}

pub(super) fn paint_find_hits(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    row_rect: egui::Rect,
    hits: &[super::find::TextHit],
    active: Option<usize>,
    place: (usize, u8),
) {
    let (row, side) = place;
    for (index, hit) in hits.iter().enumerate() {
        if hit.row != row || hit.side != side {
            continue;
        }
        let start = galley.pos_from_cursor(egui::text::CCursor::new(hit.start));
        let end = galley.pos_from_cursor(egui::text::CCursor::new(hit.end));
        let x0 = origin.x + start.min.x;
        let mut x1 = origin.x + end.min.x;
        if x1 < x0 + 2.0 {
            x1 = x0 + 4.0;
        }
        let rect = egui::Rect::from_min_max(
            egui::pos2(x0, row_rect.top() + 1.0),
            egui::pos2(x1, row_rect.bottom() - 1.0),
        );
        let current = active == Some(index);
        let color = if current {
            egui::Color32::from_rgba_unmultiplied(255, 170, 40, 210)
        } else {
            egui::Color32::from_rgba_unmultiplied(255, 214, 80, 110)
        };
        painter.rect_filled(rect, 2.0, color);
        if current {
            painter.rect_stroke(
                rect,
                2.0,
                egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 214, 102)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

pub(super) fn paint_occurrences(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    text: &str,
    name: &str,
) {
    for range in crate::shell::highlight_ranges_for_node(name, &[text]) {
        let (start, end) = (range.start, range.end);
        let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
        let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
        let rect = egui::Rect::from_min_max(
            origin + start_pos.min.to_vec2(),
            origin + egui::vec2(end_pos.min.x.max(start_pos.min.x + 4.0), start_pos.max.y),
        );
        painter.rect_filled(
            rect,
            2.0,
            egui::Color32::from_rgba_unmultiplied(255, 196, 64, 110),
        );
    }
}

pub(super) fn paint_underline(
    ui: &egui::Ui,
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) {
    let color = ui.visuals().hyperlink_color;
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    let y = origin.y + start_pos.max.y - 1.0;
    let x0 = origin.x + start_pos.min.x;
    let x1 = (origin.x + end_pos.min.x).max(x0 + 4.0);
    ui.painter().line_segment(
        [egui::pos2(x0, y), egui::pos2(x1, y)],
        egui::Stroke::new(1.0, color),
    );
}

/// The hovered name, when that name on this line can be jumped to.
/// Keywords, unknown words, and every other name on the line are absent.
pub(super) fn hovered_underline_names(
    text: &str,
    tokens: &[TokenSpan],
    index: &SymbolIndex,
    file: &str,
    line: u32,
    hovered: Option<&str>,
    at_byte: Option<u32>,
) -> Vec<String> {
    let Some(hovered) = hovered else {
        return Vec::new();
    };
    if let Some(byte) = at_byte {
        let Some((name, start, end)) = ident_at_byte(text, byte) else {
            return Vec::new();
        };
        if name != hovered || in_string_or_comment(text, tokens, start, end) {
            return Vec::new();
        }
        if index
            .resolve_at_byte(&name, file, line, byte)
            .is_some_and(|resolved| resolved.unique)
        {
            return vec![name];
        }
        return Vec::new();
    }
    linkable_idents(text, tokens, index, file, line)
        .into_iter()
        .filter_map(|(name, _, _)| (name == hovered).then_some(name))
        .take(1)
        .collect()
}

/// Names on this line that Ctrl/Cmd can jump to. Keywords and unknown words are absent.
pub(super) fn linkable_idents(
    text: &str,
    tokens: &[TokenSpan],
    index: &SymbolIndex,
    file: &str,
    line: u32,
) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    for (name, start, end) in scan_idents(text, tokens) {
        if index
            .resolve_at_byte(&name, file, line, column_byte(text, start))
            .is_none_or(|resolved| !resolved.unique)
        {
            continue;
        }
        if found.iter().any(|(seen, _, _)| seen == &name) {
            continue;
        }
        found.push((name, start, end));
    }
    found
}

pub(super) fn scan_idents(text: &str, tokens: &[TokenSpan]) -> Vec<(String, usize, usize)> {
    let mut found = scan_ident_slice(text, 0);
    if tokens.is_empty() {
        return found;
    }
    // Highlight queries do not tag every local. Skip strings and comments, then
    // keep any remaining name the index can resolve.
    found.retain(|(_, start, end)| !in_string_or_comment(text, tokens, *start, *end));
    found
}

pub(super) fn in_string_or_comment(
    text: &str,
    tokens: &[TokenSpan],
    start: usize,
    end: usize,
) -> bool {
    let byte_start = char_to_byte(text, start);
    let byte_end = char_to_byte(text, end);
    tokens.iter().any(|token| {
        matches!(token.kind, TokenKind::String | TokenKind::Comment)
            && (token.start as usize) <= byte_start
            && byte_end <= token.end as usize
    })
}

pub(super) fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.chars().take(char_index).map(char::len_utf8).sum()
}

fn column_byte(text: &str, char_index: usize) -> u32 {
    u32::try_from(char_to_byte(text, char_index)).unwrap_or(u32::MAX)
}

fn ident_at_byte(text: &str, byte: u32) -> Option<(String, usize, usize)> {
    let byte = usize::try_from(byte).unwrap_or(usize::MAX);
    if byte > text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    let char_index = text[..byte].chars().count();
    ident_range(text, char_index)
}

pub(super) fn scan_ident_slice(text: &str, char_base: usize) -> Vec<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !is_ident_char(chars[index]) || chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if !is_keyword(&name) {
            found.push((name, char_base + start, char_base + index));
        }
    }
    found
}

pub(super) fn ident_at_cursor(
    text: &str,
    galley: &egui::Galley,
    local: egui::Vec2,
) -> Option<(String, usize, usize)> {
    let cursor = galley.cursor_from_pos(local);
    let mut index = cursor.index.0;
    let count = text.chars().count();
    if index >= count {
        index = count.saturating_sub(1);
    }
    if ident_at(text, index).is_none() && index > 0 {
        index -= 1;
    }
    let (name, start, end) = ident_range(text, index)?;
    Some((name, start, end))
}

pub(super) fn token_rect(
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) -> egui::Rect {
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    egui::Rect::from_min_max(
        origin + start_pos.min.to_vec2(),
        origin + egui::vec2(end_pos.min.x.max(start_pos.min.x + 6.0), start_pos.max.y),
    )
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

pub(super) fn line_colors(
    kind: Option<LineKind>,
    highlight: bool,
    pulse: f32,
) -> (egui::Color32, egui::Color32) {
    if highlight {
        let boost = (pulse.clamp(0.0, 1.0) * 48.0) as u8;
        return (
            egui::Color32::from_rgb(36 + boost, 64 + boost / 2, 112 + boost.min(36)),
            egui::Color32::from_rgb(232, 238, 255),
        );
    }
    match kind {
        Some(LineKind::Added) => (
            egui::Color32::from_rgb(22, 72, 44),
            egui::Color32::from_rgb(206, 242, 214),
        ),
        Some(LineKind::Removed) => (
            egui::Color32::from_rgb(92, 34, 40),
            egui::Color32::from_rgb(255, 206, 206),
        ),
        Some(LineKind::Hunk) => (
            egui::Color32::from_rgb(32, 40, 56),
            egui::Color32::from_rgb(186, 204, 232),
        ),
        _ => (egui::Color32::TRANSPARENT, egui::Color32::from_gray(220)),
    }
}

pub(super) fn gutter_label(kind: Option<LineKind>, no: Option<u32>) -> String {
    match (kind, no) {
        (Some(LineKind::Added), Some(number)) => format!("+{number:>4}"),
        (Some(LineKind::Removed), Some(number)) => format!("-{number:>4}"),
        (Some(LineKind::Hunk), _) => "  @@".to_owned(),
        (_, Some(number)) => format!(" {number:>4}"),
        (Some(LineKind::Added), None) => "+".to_owned(),
        (Some(LineKind::Removed), None) => "-".to_owned(),
        _ => String::new(),
    }
}

pub(super) fn jump_modifiers(mods: egui::Modifiers) -> bool {
    mods.ctrl || mods.command || mods.mac_cmd
}

pub(super) fn pointer_frame(ctx: &egui::Context) -> PointerFrame {
    let pointer_in_use = ctx.egui_is_using_pointer();
    ctx.input(|input| {
        let pos = input.pointer.interact_pos().or(input.pointer.hover_pos());
        let pressed = input.pointer.primary_pressed();
        let double = input
            .pointer
            .button_double_clicked(egui::PointerButton::Primary);
        PointerFrame {
            pos,
            press_origin: input.pointer.press_origin(),
            pressed,
            released: input.pointer.primary_released(),
            down: input.pointer.primary_down(),
            shift: input.modifiers.shift,
            jump: jump_modifiers(input.modifiers),
            double,
            alt: input.modifiers.alt,
            pointer_in_use,
        }
    })
}

pub(super) fn ctrl_or_cmd(ui: &egui::Ui) -> bool {
    ui.input(|input| jump_modifiers(input.modifiers))
}

/// Ctrl/Cmd click jumps. A double-click selects the word and does not jump.
pub(super) fn pointer_wants_jump(modified: bool, double: bool) -> bool {
    modified && !double
}

pub(super) fn pointer_over_toolbar(hover: &Option<Hover>, pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    hover
        .as_ref()
        .and_then(|hover| hover.bar)
        .is_some_and(|rect| rect.expand(4.0).contains(pos))
}

/// Symbol rect, toolbar rect, and the gap between them, plus a few pixels.
pub(super) fn hover_region(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    symbol
        .union(toolbar)
        .union(bridge_rect(symbol, toolbar))
        .expand(HOVER_PAD)
}

/// Symbol under the pointer this frame. The text row still reports it when the
/// toolbar is covering that row.
#[derive(Clone)]
pub(super) struct HoverHit {
    pub name: String,
    pub file: String,
    pub line: Option<u32>,
    pub start: usize,
    pub end: usize,
    pub side: u8,
    pub token: egui::Rect,
    pub toolbar_ok: bool,
    pub explain: Option<super::explain::ExplainPane>,
}

fn same_hover(hover: &super::Hover, hit: &HoverHit) -> bool {
    hover.name == hit.name && hover.file == hit.file && hover.line == hit.line
}

fn hover_contains(hover: &super::Hover, pos: egui::Pos2) -> bool {
    match hover.bar {
        Some(bar) => hover_region(hover.token, bar).contains(pos),
        None => hover.token.expand(HOVER_PAD).contains(pos),
    }
}

/// Keep the open toolbar across the gap and across text underneath it.
/// A pointer outside that union dismisses it, unless it is on a new callable
/// symbol. A scroll frame keeps the current symbol when the pointer has not
/// landed on a different one, so the toolbar can follow the row.
pub(super) fn settle_hover(
    mut current: Option<super::Hover>,
    pointer: Option<egui::Pos2>,
    hit: Option<HoverHit>,
    dragging: bool,
    scrolled: bool,
) -> Option<super::Hover> {
    if dragging {
        return None;
    }
    let inside = current
        .as_ref()
        .is_some_and(|hover| pointer.is_some_and(|pos| hover_contains(hover, pos)));
    if inside {
        if let Some(hover) = current.as_mut()
            && let Some(hit) = hit.as_ref()
            && hit.toolbar_ok
            && same_hover(hover, hit)
        {
            hover.token = hit.token;
            hover.start = hit.start;
            hover.end = hit.end;
            hover.side = hit.side;
            hover.explain = hit.explain;
        }
        return current;
    }
    if let Some(hit) = hit.filter(|hit| hit.toolbar_ok) {
        return Some(super::Hover {
            name: hit.name,
            file: hit.file,
            line: hit.line,
            start: hit.start,
            end: hit.end,
            side: hit.side,
            token: hit.token,
            bar: None,
            explain: hit.explain,
        });
    }
    if scrolled {
        return current;
    }
    None
}

/// Store the toolbar rect just painted, then drop the hover if the pointer
/// left both that rect and the one from the previous frame. A scroll frame
/// keeps it so the row can move out from under a still pointer.
pub(super) fn finish_hover(
    hover: Option<super::Hover>,
    pointer: Option<egui::Pos2>,
    toolbar: Option<egui::Rect>,
    scrolled: bool,
) -> Option<super::Hover> {
    let mut hover = hover?;
    let previous = hover.bar;
    if let Some(rect) = toolbar {
        hover.bar = Some(rect);
    }
    if scrolled {
        return Some(hover);
    }
    let pos = pointer?;
    let open = hover_contains(&hover, pos)
        || previous.is_some_and(|bar| hover_region(hover.token, bar).contains(pos));
    open.then_some(hover)
}

pub(super) fn bridge_rect(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    let left = symbol.left().min(toolbar.left());
    let right = symbol.right().max(toolbar.right());
    let (top, bottom) = if toolbar.bottom() <= symbol.top() {
        (toolbar.bottom(), symbol.top())
    } else if symbol.bottom() <= toolbar.top() {
        (symbol.bottom(), toolbar.top())
    } else {
        let y = symbol.center().y;
        (y, y)
    };
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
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

pub(super) fn ordered_locs(anchor: TextLoc, head: TextLoc) -> (TextLoc, TextLoc) {
    if (anchor.row, anchor.col) <= (head.row, head.col) {
        (anchor, head)
    } else {
        (head, anchor)
    }
}

pub(super) fn slice_chars(text: &str, start: usize, end: usize) -> String {
    if end <= start {
        return String::new();
    }
    text.chars().skip(start).take(end - start).collect()
}

/// Source text between two carets. A drag and its reverse select the same range.
pub(super) fn range_text(lines: &[&str], anchor: TextLoc, head: TextLoc) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let (start, end) = ordered_locs(anchor, head);
    let last = lines.len() - 1;
    if start.row > last {
        return String::new();
    }
    let end_row = end.row.min(last);
    if start.row == end_row && start.col == end.col {
        return String::new();
    }
    if start.row == end_row {
        return slice_chars(lines[start.row], start.col, end.col);
    }
    let mut out = slice_chars(lines[start.row], start.col, usize::MAX);
    for line in &lines[start.row + 1..end_row] {
        out.push('\n');
        out.push_str(line);
    }
    out.push('\n');
    out.push_str(&slice_chars(lines[end_row], 0, end.col));
    out
}

pub(super) fn center_lines(center: &Center, mode: DiffMode, side: u8) -> Vec<String> {
    match center {
        Center::None => Vec::new(),
        Center::File { lines, .. } => lines.clone(),
        Center::Diff { parsed, .. } => {
            if mode == DiffMode::Split {
                parsed
                    .rows
                    .iter()
                    .map(|row| {
                        if side == 1 {
                            row.right_text.clone().unwrap_or_default()
                        } else {
                            row.left_text.clone().unwrap_or_default()
                        }
                    })
                    .collect()
            } else {
                crate::diff::unified_model(&parsed.lines)
                    .rows
                    .into_iter()
                    .map(|row| row.text.to_owned())
                    .collect()
            }
        }
    }
}

pub(super) fn selected_text(session: &Session, mode: DiffMode, selection: CodeSelection) -> String {
    let owned = center_lines(&session.center, mode, selection.side);
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    range_text(&lines, selection.anchor, selection.head)
}

pub(super) fn apply_press(selection: &mut Option<CodeSelection>, hit: LocHit, shift: bool) {
    if shift
        && let Some(current) = selection.as_mut()
        && current.side == hit.side
    {
        current.head = hit.loc;
        current.dragging = true;
        return;
    }
    *selection = Some(CodeSelection {
        anchor: hit.loc,
        head: hit.loc,
        side: hit.side,
        dragging: true,
    });
}

pub(super) fn char_at(galley: &egui::Galley, origin: egui::Pos2, pos: egui::Pos2) -> usize {
    galley.cursor_from_pos(pos - origin).index.0
}

pub(super) fn gutter_line_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<(u8, u32)> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x < geom.origin.x && geom.line_no.is_some())?;
    Some((geom.side, geom.line_no?))
}

pub(super) fn loc_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<LocHit> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x >= geom.origin.x)?;
    Some(LocHit {
        loc: TextLoc {
            row: geom.row,
            col: char_at(&geom.galley, geom.origin, pos),
        },
        side: geom.side,
    })
}

pub(super) fn loc_on_side(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<TextLoc> {
    let geom = nearest_geom(geoms, pos, side)?;
    Some(TextLoc {
        row: geom.row,
        col: char_at(&geom.galley, geom.origin, pos),
    })
}

pub(super) fn nearest_geom(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<&RowGeom> {
    let mut best: Option<&RowGeom> = None;
    let mut best_dy = f32::INFINITY;
    for geom in geoms.iter().filter(|geom| geom.side == side) {
        let dy = vertical_distance(geom.rect, pos.y);
        let replace = match best {
            None => true,
            Some(current) => {
                dy < best_dy
                    || (dy <= best_dy && geom.rect.contains(pos) && !current.rect.contains(pos))
            }
        };
        if replace {
            best = Some(geom);
            best_dy = dy;
        }
    }
    best
}

pub(super) fn vertical_distance(rect: egui::Rect, y: f32) -> f32 {
    if y < rect.top() {
        rect.top() - y
    } else if y > rect.bottom() {
        y - rect.bottom()
    } else {
        0.0
    }
}

pub(super) fn selection_cols(text: &str, row: usize, selection: CodeSelection) -> Option<SelCols> {
    let (start, end) = ordered_locs(selection.anchor, selection.head);
    if row < start.row || row > end.row {
        return None;
    }
    let count = text.chars().count();
    let caret = start.row == end.row && start.col == end.col;
    let from = if row == start.row {
        start.col.min(count)
    } else {
        0
    };
    let to = if caret {
        from
    } else if row == end.row {
        end.col.min(count)
    } else {
        count
    };
    Some(SelCols { from, to, caret })
}

pub(super) fn paint_text_selection(painter: &egui::Painter, paint: &SelPaint<'_>) {
    let Some(selection) = paint.selection else {
        return;
    };
    if selection.side != paint.side {
        return;
    }
    let Some(cols) = selection_cols(paint.text, paint.row, selection) else {
        return;
    };
    if cols.caret {
        if !paint.focused {
            return;
        }
        let cursor = paint
            .galley
            .pos_from_cursor(egui::text::CCursor::new(cols.from));
        let x = paint.origin.x + cursor.min.x;
        let caret = egui::Rect::from_min_max(
            egui::pos2(x, paint.row_rect.top() + 1.0),
            egui::pos2(x + 1.0, paint.row_rect.bottom() - 1.0),
        );
        painter.rect_filled(caret, 0.0, egui::Color32::from_rgb(236, 242, 255));
        return;
    }
    let start = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.from));
    let end = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.to));
    let mut x0 = paint.origin.x + start.min.x;
    let mut x1 = paint.origin.x + end.min.x;
    if (x1 - x0).abs() < 1.0 {
        x1 = x0 + 4.0;
    }
    if x1 < x0 {
        std::mem::swap(&mut x0, &mut x1);
    }
    let rect = egui::Rect::from_min_max(
        egui::pos2(x0, paint.row_rect.top()),
        egui::pos2(x1, paint.row_rect.bottom()),
    );
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(80, 150, 230, 140),
    );
}

pub(super) fn word_selection(
    text: &str,
    col: usize,
    row: usize,
    side: u8,
) -> Option<CodeSelection> {
    let (start, end) = word_span(text, col)?;
    Some(CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    })
}

/// Maximal run of Unicode letters, numbers, and `_` that contains `char_idx`.
/// Punctuation, including `.` and `(`, ends the run. This is not a syntax node.
pub(super) fn word_span(text: &str, char_idx: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_word_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = char_idx + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

pub(super) fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

pub(super) fn ident_at(text: &str, char_idx: usize) -> Option<String> {
    ident_range(text, char_idx).map(|(name, _, _)| name)
}

pub(super) fn ident_range(text: &str, char_idx: usize) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_ident_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    let mut end = char_idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    while end + 1 < chars.len() && is_ident_char(chars[end + 1]) {
        end += 1;
    }
    if chars[start].is_ascii_digit() {
        return None;
    }
    let name: String = chars[start..=end].iter().collect();
    if is_keyword(&name) {
        None
    } else {
        Some((name, start, end + 1))
    }
}

pub(super) fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

pub(super) fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "def"
            | "class"
            | "elif"
            | "lambda"
            | "None"
            | "True"
            | "False"
            | "pass"
            | "raise"
            | "yield"
            | "from"
            | "import"
            | "global"
            | "nonlocal"
            | "with"
            | "function"
            | "var"
            | "new"
            | "this"
            | "typeof"
            | "void"
            | "delete"
            | "switch"
            | "case"
            | "default"
            | "throw"
            | "try"
            | "catch"
            | "finally"
            | "export"
            | "extends"
            | "interface"
            | "null"
            | "undefined"
            | "of"
            | "and"
            | "or"
            | "not"
            | "is"
    )
}

pub(super) fn diff_row_for_line(parsed: &ParsedDiff, line: u32, mode: DiffMode) -> Option<u32> {
    let index = if mode == DiffMode::Split {
        parsed
            .rows
            .iter()
            .position(|row| row.right_no == Some(line))
            .or_else(|| parsed.rows.iter().position(|row| row.left_no == Some(line)))
    } else {
        let model = crate::diff::unified_model(&parsed.lines);
        crate::diff::unified_row_for_line(&model, line)
    }?;
    u32::try_from(index)
        .ok()
        .map(|index| index.saturating_add(1))
}

pub(super) fn jump_caret(
    parsed: &ParsedDiff,
    mode: DiffMode,
    row: usize,
    name: &str,
    span: Option<(usize, usize)>,
) -> CodeSelection {
    let place = |text: &str, side: u8| match span {
        Some((start, end)) => span_selection(text, start, end, row, side),
        None => caret_on(text, name, row, side),
    };
    if mode == DiffMode::Split {
        let data = parsed.rows.get(row);
        let right = data.and_then(|row| row.right_text.as_deref()).unwrap_or("");
        let left = data.and_then(|row| row.left_text.as_deref()).unwrap_or("");
        if name_span(right, name).is_some() {
            place(right, 1)
        } else {
            place(left, 0)
        }
    } else {
        let model = crate::diff::unified_model(&parsed.lines);
        let text = model.rows.get(row).map(|line| line.text).unwrap_or("");
        place(text, 0)
    }
}

pub(super) fn span_selection(
    text: &str,
    start: usize,
    end: usize,
    row: usize,
    side: u8,
) -> CodeSelection {
    let count = text.chars().count();
    let start = start.min(count);
    let end = end.min(count).max(start);
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    }
}

pub(super) fn caret_on(text: &str, name: &str, row: usize, side: u8) -> CodeSelection {
    let (start, end) = name_span(text, name).unwrap_or((0, 0));
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    }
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

pub(super) fn ensure_jump_diff(root: &Path, review: &str, path: &str, raw: &str) -> String {
    let parsed = crate::diff::parse_unified(raw);
    let has_text = parsed.lines.iter().any(|line| line.kind != LineKind::Hunk);
    if parsed.binary || has_text {
        return raw.to_owned();
    }
    if let Some(text) = crate::git::show_blob(root, review, path) {
        return crate::git::identical_unified(&text);
    }
    raw.to_owned()
}

/// Where the name sits on its line. The screen rect is derived from the row
/// that is on screen now, not from the rect saved at the last mouse move.
#[derive(Clone, Copy)]
pub(super) struct HoverAnchor {
    pub(super) line: u32,
    pub(super) side: u8,
    pub(super) start: usize,
    pub(super) end: usize,
}

/// Token rect after the code pane moves. `None` when that line is outside the
/// visible pane, so the caller does not keep painting the cached rect.
pub(super) fn relocated_token(
    anchor: HoverAnchor,
    geoms: &[super::RowGeom],
    viewport: egui::Rect,
) -> Option<egui::Rect> {
    let geom = geoms
        .iter()
        .find(|geom| geom.line_no == Some(anchor.line) && geom.side == anchor.side)?;
    if !viewport.intersects(geom.rect) {
        return None;
    }
    let token = token_rect(&geom.galley, geom.origin, anchor.start, anchor.end);
    if viewport.intersects(token) {
        Some(token)
    } else {
        None
    }
}

/// Where the toolbar paints.
///
/// A pointer that is already on the bar keeps that rect. A wheel can then
/// scroll the code without sliding the bar off the pointer, which would
/// dismiss it on the next frame. The symbol token still moves with the code.
/// Once the pointer leaves the bar, the bar anchors to the token again.
pub(super) fn toolbar_pose(
    token: egui::Rect,
    screen: egui::Rect,
    bar: Option<egui::Rect>,
    pointer: Option<egui::Pos2>,
) -> (egui::Pos2, egui::Align2) {
    if let Some(bar) = bar
        && pointer.is_some_and(|pos| bar.contains(pos))
    {
        return (bar.left_top(), egui::Align2::LEFT_TOP);
    }
    toolbar_anchor(token, screen)
}

/// Top-left of the hover toolbar, just above or below the symbol.
pub(super) fn toolbar_anchor(token: egui::Rect, screen: egui::Rect) -> (egui::Pos2, egui::Align2) {
    if token.top() > screen.top() + 52.0 {
        (
            token.left_top() + egui::vec2(0.0, -2.0),
            egui::Align2::LEFT_BOTTOM,
        )
    } else {
        (
            token.left_bottom() + egui::vec2(0.0, 2.0),
            egui::Align2::LEFT_TOP,
        )
    }
}

pub(super) fn anchored_underline(token: egui::Rect) -> [egui::Pos2; 2] {
    [
        egui::pos2(token.left(), token.bottom() - 1.0),
        egui::pos2(token.right(), token.bottom() - 1.0),
    ]
}

/// The toolbar stays open across the gap, so the anchored name stays underlined.
pub(super) fn toolbar_underline_name(name: Option<&str>, toolbar_open: bool) -> Option<String> {
    if toolbar_open {
        name.map(str::to_owned)
    } else {
        None
    }
}

pub(super) fn name_span(text: &str, name: &str) -> Option<(usize, usize)> {
    if name.is_empty() {
        return None;
    }
    scan_ident_slice(text, 0)
        .into_iter()
        .find(|(found, _, _)| found == name)
        .map(|(_, start, end)| (start, end))
}

pub(super) fn selection_nonempty(selection: Option<CodeSelection>) -> bool {
    selection.is_some_and(|selection| selection.anchor != selection.head)
}

impl super::ReviewApp {
    fn open_gutter_draft(&mut self) {
        let Some(drag) = self.gutter.take() else {
            return;
        };
        let Some(path) = self
            .session
            .as_ref()
            .and_then(super::sidebar::selected_path)
            .map(str::to_owned)
        else {
            return;
        };
        let split = self.diff_mode == super::DiffMode::Split
            && self
                .session
                .as_ref()
                .is_some_and(|session| matches!(session.center, super::Center::Diff { .. }));
        let mut draft = crate::shell::NoteDraft::from_lines(
            &path,
            drag.anchor,
            drag.head,
            drag.side,
            split && drag.side == 0,
        );
        if let Some(oid) = self.diff_commit_oid(drag.side) {
            draft.address = crate::symbols::line_note_address(
                Some(&oid),
                &path,
                draft.start_line,
                draft.end_line,
            );
        }
        self.draft = Some(draft);
        self.draft_scroll = true;
        self.draft_focus = true;
    }

    pub(super) fn begin_frame_selection(&mut self, ctx: &egui::Context) {
        let key = match &self.session {
            Some(session) => view_key(session, self.diff_mode),
            None => "none".to_owned(),
        };
        if self.code.view_key != key {
            self.code.view_key = key;
            self.code.selection = None;
            self.code.geoms.clear();
            self.code.deletion_marks.clear();
            self.code.focused = false;
            self.open_deletion = None;
            self.deletion_popup = None;
        }
        self.code.pressed_inside = false;
        let input = pointer_frame(ctx);
        // The bars sit on top of a code row. That press is the toolbar or find control, not a drag.
        let over_find = input.pos.is_some_and(|pos| self.find.covers_pointer(pos));
        self.code.suppress_press = pointer_over_toolbar(&self.hover, input.pos) || over_find;
        if let Some(pos) = input.pos {
            let near_left =
                self.left_handle_x.is_finite() && (pos.x - self.left_handle_x).abs() <= 4.0;
            let near_explain = self
                .explain_handle_x
                .is_some_and(|handle| (pos.x - handle).abs() <= 4.0);
            let on_divider = self
                .split_divider
                .is_some_and(|divider| divider.contains(pos));
            if near_left || near_explain || on_divider {
                self.code.suppress_press = true;
            }
            if input.pressed && on_divider {
                self.divider_drag = true;
            }
        }
        if self.divider_drag {
            self.code.suppress_press = true;
            if let Some(pos) = input.pos
                && let Some(track) = self.split_track
            {
                self.split_ratio = dragged_split_ratio(track.left(), track.width(), pos.x);
            }
        }
        if !input.down {
            self.divider_drag = false;
        }
        if self.jump.is_some()
            && input.pressed
            && let Some(jump) = &mut self.jump
        {
            jump.place_caret = false;
        }
        let row_owns = code_row_owns_pointer(ctx, &self.code.geoms, input.pos);
        let mark_owns = deletion_mark_owns_pointer(ctx, &self.code.deletion_marks, input.pos);
        let other_owns = other_widget_owns(ctx, row_owns, mark_owns);
        let press_in_code = press_started_in_code(
            input.press_origin,
            input.pos,
            input.pressed || input.double,
            self.code.viewport,
        );
        let foreign = !press_in_code || other_owns;
        let plain_press = input.pressed
            && !input.double
            && !input.jump
            && !input.alt
            && !self.code.suppress_press;
        if plain_press
            && let Some(pos) = input.pos
            && let Some(target) = deletion_target(
                &self.code.deletion_marks,
                self.deletion_popup,
                self.open_deletion,
                pos,
            )
        {
            let on_gutter = if !foreign && matches!(target, DeletionClick::Outside) {
                gutter_line_at(&self.code.geoms, pos)
            } else {
                None
            };
            let swallow = !matches!(target, DeletionClick::Outside);
            deletion_click(&mut self.open_deletion, target);
            if swallow || on_gutter.is_some() {
                self.code.suppress_press = true;
            }
            if let Some((side, line)) = on_gutter {
                self.gutter = Some(GutterDrag {
                    anchor: line,
                    head: line,
                    side,
                });
                self.find.focus_side(side);
            }
        }
        let claim = PointerClaim {
            pressed: input.pressed,
            down: input.down,
            released: input.released,
            press_in_code,
            code_owns_pointer: row_owns,
            other_owns_pointer: other_owns,
            over_text: input
                .pos
                .is_some_and(|pos| loc_at(&self.code.geoms, pos).is_some()),
            over_gutter: input
                .pos
                .is_some_and(|pos| gutter_line_at(&self.code.geoms, pos).is_some()),
            selecting: self
                .code
                .selection
                .as_ref()
                .is_some_and(|selection| selection.dragging),
            noting: self.gutter.is_some(),
            jump: input.jump,
            alt: input.alt,
            double_click: input.double,
            suppress: self.code.suppress_press,
        };
        let intent = pointer_intent(claim);
        match intent {
            PointerIntent::None | PointerIntent::OpenNote => {}
            PointerIntent::SelectText => {
                if let Some(pos) = input.pos
                    && let Some(hit) = loc_at(&self.code.geoms, pos)
                {
                    apply_press(&mut self.code.selection, hit, input.shift);
                    self.code.focused = true;
                    self.code.pressed_inside = true;
                    ctx.memory_mut(|mem| mem.stop_text_input());
                }
            }
            PointerIntent::DragText => {
                if let Some(pos) = input.pos {
                    let side = self.code.selection.map(|selection| selection.side);
                    if let Some(side) = side
                        && let Some(loc) = loc_on_side(&self.code.geoms, pos, side)
                        && let Some(selection) = &mut self.code.selection
                    {
                        selection.head = loc;
                    }
                }
            }
            PointerIntent::StartNote => {
                if let Some(pos) = input.pos
                    && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
                {
                    self.gutter = Some(GutterDrag {
                        anchor: line,
                        head: line,
                        side,
                    });
                    self.find.focus_side(side);
                    self.code.suppress_press = true;
                }
            }
        }
        if let Some(pos) = input.pos
            && let Some(drag) = &mut self.gutter
            && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
            && side == drag.side
        {
            drag.head = line;
        }
        if matches!(intent, PointerIntent::OpenNote)
            || (matches!(intent, PointerIntent::StartNote) && !input.down)
        {
            self.open_gutter_draft();
        }
        // A missed release must not leave the toolbar hidden.
        if !input.down
            && let Some(selection) = &mut self.code.selection
        {
            selection.dragging = false;
        }
    }

    pub(super) fn finish_frame_selection(&mut self, ctx: &egui::Context) {
        let input = pointer_frame(ctx);
        if input.pressed && !input.jump && !self.code.pressed_inside {
            self.code.focused = false;
        }
        if self.code.pressed_inside {
            ctx.memory_mut(|mem| mem.stop_text_input());
        }
    }

    pub(super) fn settle_jump(&mut self, ctx: &egui::Context) {
        let Some(jump) = &self.jump else {
            return;
        };
        let now = ctx.input(|input| input.time);
        if now < jump.started + f64::from(jump.duration) {
            ctx.request_repaint();
            return;
        }
        let jump = self.jump.take().expect("jump");
        if !jump.place_caret {
            return;
        }
        if self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging)
        {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if view_key(session, self.diff_mode) != jump.view_key {
            return;
        }
        let mode = self.diff_mode;
        let placed = match &session.center {
            Center::File { lines, .. } => {
                let row = jump.line.saturating_sub(1) as usize;
                lines.get(row).map(|text| match jump.span {
                    Some((start, end)) => span_selection(text, start, end, row, 0),
                    None => caret_on(text, &jump.name, row, 0),
                })
            }
            Center::Diff { parsed, .. } => {
                let row = jump.line.saturating_sub(1) as usize;
                Some(jump_caret(parsed, mode, row, &jump.name, jump.span))
            }
            Center::None => None,
        };
        let Some(selection) = placed else {
            return;
        };
        self.code.selection = Some(selection);
        self.code.focused = true;
    }

    pub(super) fn copy_selection(&mut self, ctx: &egui::Context) {
        let from_menu = self.code.copy_menu;
        self.code.copy_menu = false;
        // eframe turns Ctrl+C and Cmd+C into Event::Copy before a Key event exists.
        // The path field keeps that event when it is focused. A code selection copies
        // otherwise, including when some other widget still holds focus.
        let copy_keys = ctx.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Copy))
        });
        let path_focused = self
            .path_edit_id
            .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)));
        if !from_menu && (!copy_keys || path_focused || self.find_has_focus(ctx)) {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let Some(selection) = self.code.selection else {
            return;
        };
        let text = selected_text(session, self.diff_mode, selection);
        if text.is_empty() {
            return;
        }
        ctx.copy_text(text);
    }

    pub(super) fn toolbar(
        &mut self,
        ctx: &egui::Context,
        cmds: &mut Vec<Cmd>,
    ) -> Option<egui::Rect> {
        let hover = self.hover.clone()?;
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let (pos, pivot) = toolbar_pose(hover.token, ctx.viewport_rect(), hover.bar, pointer);
        let shown = egui::Area::new(egui::Id::unique("ident-toolbar"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .pivot(pivot)
            .movable(false)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button("Call path to here")
                            .on_hover_text("Textual name match, not typechecked")
                            .clicked()
                        {
                            cmds.push(Cmd::CallPath {
                                name: hover.name,
                                file: hover.file.clone(),
                                line: hover.line,
                                explain: hover.explain,
                            });
                        }
                        ui.add_enabled(false, egui::Button::new("Explain"))
                            .on_disabled_hover_text("Not in this prototype");
                        ui.add_enabled(false, egui::Button::new("References"))
                            .on_disabled_hover_text("Not in this prototype");
                    });
                });
            });
        Some(shown.response.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::super::TextLoc;
    use super::bridge_rect;
    use super::hover_region;
    use super::range_text;
    #[test]
    fn hover_region_covers_gap_between_symbol_and_toolbar() {
        let symbol = egui::Rect::from_min_max(egui::pos2(40.0, 80.0), egui::pos2(90.0, 96.0));
        let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
        // Mid-gap, and under the wide toolbar but not above the narrow token.
        // Farther than HOVER_PAD from either rect, so a pad around one rect is not enough.
        let gap = egui::pos2(50.0, 72.0);
        let wide_gap = egui::pos2(180.0, 72.0);
        assert!(!symbol.contains(gap));
        assert!(!toolbar.contains(gap));
        assert!(!symbol.expand(super::HOVER_PAD).contains(gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(gap));
        assert!(!symbol.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(bridge_rect(symbol, toolbar).contains(gap));
        assert!(bridge_rect(symbol, toolbar).contains(wide_gap));
        let region = hover_region(symbol, toolbar);
        assert!(region.contains(gap));
        assert!(region.contains(wide_gap));
        assert!(region.contains(symbol.center()));
        assert!(region.contains(toolbar.center()));
        assert!(!region.contains(egui::pos2(400.0, 72.0)));

        let below = egui::Rect::from_min_max(egui::pos2(40.0, 120.0), egui::pos2(220.0, 144.0));
        let gap_below = egui::pos2(60.0, 108.0);
        assert!(!symbol.contains(gap_below));
        assert!(!below.contains(gap_below));
        assert!(hover_region(symbol, below).contains(gap_below));
    }
    #[test]
    fn pointer_path_across_the_gap_keeps_the_toolbar() {
        let symbol = egui::Rect::from_min_max(egui::pos2(40.0, 80.0), egui::pos2(90.0, 96.0));
        let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
        let gap = egui::pos2(50.0, 72.0);
        let wide_gap = egui::pos2(180.0, 72.0);
        let outside = egui::pos2(400.0, 72.0);
        assert!(!symbol.expand(super::HOVER_PAD).contains(gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(gap));
        assert!(!symbol.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(!super::hover_region(symbol, toolbar).contains(outside));
        let greet = super::HoverHit {
            name: "greet".to_owned(),
            file: "src/near.rs".to_owned(),
            line: Some(3),
            start: 0,
            end: 5,
            side: 0,
            token: symbol,
            toolbar_ok: true,
            explain: None,
        };
        let under = super::HoverHit {
            name: "message".to_owned(),
            file: "src/near.rs".to_owned(),
            line: Some(2),
            start: 0,
            end: 7,
            side: 0,
            token: egui::Rect::from_min_max(egui::pos2(40.0, 64.0), egui::pos2(100.0, 78.0)),
            toolbar_ok: false,
            explain: None,
        };
        let mut other_fn = under.clone();
        other_fn.name = "other_fn".to_owned();
        other_fn.toolbar_ok = true;
        let mut hover = None;
        let path = [
            (symbol.center(), Some(greet)),
            (gap, None),
            (gap, Some(under.clone())),
            (wide_gap, Some(other_fn)),
            (toolbar.center(), Some(under)),
        ];
        for (pos, hit) in path {
            hover = step_hover(hover, pos, hit, toolbar);
            assert_eq!(
                hover.as_ref().map(|hover| hover.name.as_str()),
                Some("greet")
            );
            assert!(super::hover_region(symbol, toolbar).contains(pos));
        }
        hover = step_hover(hover, outside, None, toolbar);
        assert!(hover.is_none());
        let far = egui::Rect::from_min_max(egui::pos2(390.0, 64.0), egui::pos2(450.0, 80.0));
        let far_bar = egui::Rect::from_min_max(egui::pos2(390.0, 20.0), egui::pos2(560.0, 44.0));
        assert!(!super::hover_region(symbol, toolbar).contains(far.center()));
        let opened = Some(super::super::Hover {
            name: "greet".to_owned(),
            file: "src/near.rs".to_owned(),
            line: Some(3),
            start: 0,
            end: 5,
            side: 0,
            token: symbol,
            bar: Some(toolbar),
            explain: None,
        });
        let switched = step_hover(
            opened,
            far.center(),
            Some(super::HoverHit {
                name: "other_fn".to_owned(),
                file: "src/far.rs".to_owned(),
                line: Some(9),
                start: 0,
                end: 8,
                side: 0,
                token: far,
                toolbar_ok: true,
                explain: None,
            }),
            far_bar,
        );
        assert_eq!(
            switched.as_ref().map(|hover| hover.name.as_str()),
            Some("other_fn")
        );
        assert!(step_hover(switched, egui::pos2(20.0, 200.0), None, far_bar).is_none());
    }
    fn step_hover(
        hover: Option<super::super::Hover>,
        pos: egui::Pos2,
        hit: Option<super::HoverHit>,
        toolbar: egui::Rect,
    ) -> Option<super::super::Hover> {
        let settled = super::settle_hover(hover, Some(pos), hit, false, false);
        super::finish_hover(settled, Some(pos), Some(toolbar), false)
    }
    #[test]
    fn a_scroll_frame_keeps_the_toolbar_until_the_pane_settles() {
        let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
        let moved = egui::Rect::from_min_max(egui::pos2(40.0, 140.0), egui::pos2(90.0, 156.0));
        let outside = egui::pos2(50.0, 200.0);
        assert!(!super::hover_region(moved, toolbar).contains(outside));
        let open = Some(super::super::Hover {
            name: "greet".to_owned(),
            file: "src/near.rs".to_owned(),
            line: Some(3),
            start: 4,
            end: 9,
            side: 1,
            token: moved,
            bar: Some(toolbar),
            explain: None,
        });
        let kept = super::finish_hover(
            super::settle_hover(open.clone(), Some(outside), None, false, true),
            Some(outside),
            Some(toolbar),
            true,
        );
        let kept = kept.expect("scroll keeps the symbol");
        assert_eq!(kept.name, "greet");
        assert_eq!(kept.start, 4);
        assert_eq!(kept.side, 1);
        assert!(
            super::finish_hover(
                super::settle_hover(Some(kept), Some(outside), None, false, false),
                Some(outside),
                Some(toolbar),
                false,
            )
            .is_none()
        );
    }
    #[test]
    fn definition_name_byte_is_underlined_and_an_ambiguous_call_is_not() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-ui-def-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let signature = "    fn ui(&mut self, ui: i32) {";
        let app = format!(
            "\
struct App;
impl App {{
{signature}
        let _ = ui;
    }}
}}
"
        );
        std::fs::write(dir.join("src/app.rs"), &app).unwrap();
        std::fs::write(
            dir.join("src/gallery.rs"),
            "fn ui(ui: i32) { let _ = ui; }\n",
        )
        .unwrap();
        let java = "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
";
        std::fs::write(dir.join("Box.java"), java).unwrap();
        let index = crate::symbols::index_repo(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let name_col = u32::try_from(signature.find("ui").unwrap()).unwrap();
        let line_no = u32::try_from(
            app[..app.find(signature).unwrap()]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count(),
        )
        .unwrap()
            + 1;
        assert_eq!(
            super::hovered_underline_names(
                signature,
                &[],
                &index,
                "src/app.rs",
                line_no,
                Some("ui"),
                Some(name_col),
            ),
            vec!["ui".to_owned()]
        );
        let call = "    void run() { put(1); }";
        let call_line = u32::try_from(
            java[..java.find(call).unwrap()]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count(),
        )
        .unwrap()
            + 1;
        let call_col = u32::try_from(call.find("put").unwrap()).unwrap();
        assert!(
            super::hovered_underline_names(
                call,
                &[],
                &index,
                "Box.java",
                call_line,
                Some("put"),
                Some(call_col),
            )
            .is_empty()
        );
    }
    #[test]
    fn modifier_underline_is_only_the_hovered_symbol() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-ui-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/far.rs"), "fn message() {}\n").unwrap();
        std::fs::write(
            dir.join("src/near.rs"),
            "\
fn greet() {
    let message = 1;
    let _ = message + greet();
}
",
        )
        .unwrap();
        let index = crate::symbols::index_repo(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let line = "    let _ = message + greet();";
        let names = |hovered: Option<&str>| {
            super::hovered_underline_names(line, &[], &index, "src/near.rs", 3, hovered, None)
        };
        assert_eq!(names(Some("message")), vec!["message".to_owned()]);
        assert_eq!(names(Some("greet")), vec!["greet".to_owned()]);
        assert!(names(None).is_empty());
        assert!(names(Some("let")).is_empty());
        assert!(names(Some("plain")).is_empty());
    }
    #[test]
    fn double_click_inside_show_cursor_selects_that_word_only() {
        let text = "self.show_cursor(";
        let inside = text.find("show_cursor").unwrap() + 2;
        let selection = super::word_selection(text, inside, 0, 0).unwrap();
        assert!(!selection.dragging);
        assert_eq!(
            super::range_text(&[text], selection.anchor, selection.head),
            "show_cursor"
        );
        let self_word = super::word_selection(text, 1, 0, 0).unwrap();
        assert_eq!(
            super::range_text(&[text], self_word.anchor, self_word.head),
            "self"
        );
        assert!(super::word_selection(text, text.find('.').unwrap(), 0, 0).is_none());
        assert!(super::word_selection(text, text.find('(').unwrap(), 0, 0).is_none());
        let unicode = "名前_2";
        let wide = super::word_selection(unicode, 1, 0, 0).unwrap();
        assert_eq!(
            super::range_text(&[unicode], wide.anchor, wide.head),
            "名前_2"
        );
        assert!(!super::pointer_wants_jump(true, true));
        assert!(super::pointer_wants_jump(true, false));
        assert!(!super::pointer_wants_jump(false, true));
    }
    #[test]
    fn a_scroll_moves_the_hover_with_the_text_or_hides_it() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            ..Default::default()
        };
        let mut galley = None;
        let output = ctx.run_ui(input, |ui| {
            galley = Some(ui.painter().layout(
                "place_label(note)".to_owned(),
                egui::FontId::monospace(13.0),
                egui::Color32::WHITE,
                400.0,
            ));
        });
        output.drop_without_applying_deltas();
        let galley = galley.expect("galley");
        let end = "place_label".chars().count();
        let anchor = super::HoverAnchor {
            line: 134,
            side: 0,
            start: 0,
            end,
        };
        let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(900.0, 500.0));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let origin = egui::pos2(90.0, 220.0);
        let delta = egui::vec2(0.0, -64.0);
        let before_row = hover_geom(origin, 134, 0, galley.clone());
        let after_row = hover_geom(origin + delta, 134, 0, galley.clone());
        let other_line = hover_geom(egui::pos2(90.0, 300.0), 200, 0, galley.clone());
        let cached = super::relocated_token(anchor, &[before_row], viewport).expect("on screen");
        let drawn = super::relocated_token(anchor, &[other_line, after_row], viewport)
            .expect("still on screen");
        assert_ne!(drawn, cached);
        assert!((drawn.left() - cached.left() - delta.x).abs() < 0.5);
        assert!((drawn.top() - cached.top() - delta.y).abs() < 0.5);
        let under_before = super::anchored_underline(cached);
        let under_after = super::anchored_underline(drawn);
        assert!((under_after[0].x - under_before[0].x - delta.x).abs() < 0.5);
        assert!((under_after[0].y - under_before[0].y - delta.y).abs() < 0.5);
        let (bar_before, _) = super::toolbar_anchor(cached, screen);
        let (bar_after, _) = super::toolbar_anchor(drawn, screen);
        assert!((bar_after.x - bar_before.x - delta.x).abs() < 0.5);
        assert!((bar_after.y - bar_before.y - delta.y).abs() < 0.5);
        let above = hover_geom(egui::pos2(90.0, 8.0), 134, 0, galley.clone());
        assert!(super::relocated_token(anchor, &[above], viewport).is_none());
        let below = hover_geom(egui::pos2(90.0, 700.0), 134, 0, galley.clone());
        assert!(super::relocated_token(anchor, &[below], viewport).is_none());
        let other_side = hover_geom(origin, 134, 1, galley);
        assert!(super::relocated_token(anchor, &[other_side], viewport).is_none());
    }

    fn hover_geom(
        origin: egui::Pos2,
        line: u32,
        side: u8,
        galley: std::sync::Arc<egui::Galley>,
    ) -> super::super::RowGeom {
        super::super::RowGeom {
            id: egui::Id::NULL,
            row: 0,
            side,
            origin,
            rect: egui::Rect::from_min_size(
                egui::pos2(0.0, origin.y - 1.0),
                egui::vec2(900.0, super::ROW_H),
            ),
            galley,
            line_no: Some(line),
        }
    }

    #[test]
    fn wheel_over_the_toolbar_keeps_the_bar_under_the_pointer() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let token = egui::Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(180.0, 218.0));
        let moved = token.translate(egui::vec2(0.0, -80.0));
        let bar = egui::Rect::from_min_max(egui::pos2(100.0, 160.0), egui::pos2(280.0, 188.0));
        let (pos, pivot) = super::toolbar_pose(moved, screen, Some(bar), Some(bar.center()));
        assert_eq!(pos, bar.left_top());
        assert_eq!(pivot, egui::Align2::LEFT_TOP);
        let (follow, _) = super::toolbar_pose(moved, screen, Some(bar), Some(moved.center()));
        let (anchored, _) = super::toolbar_anchor(moved, screen);
        assert_eq!(follow, anchored);
    }

    #[test]
    fn toolbar_underline_stays_on_the_anchored_symbol() {
        let token = egui::Rect::from_min_max(egui::pos2(100.0, 80.0), egui::pos2(180.0, 98.0));
        let bar = egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(280.0, 64.0));
        let gap = egui::pos2(140.0, 72.0);
        assert!(super::hover_region(token, bar).contains(gap));
        assert!(super::hover_region(token, bar).contains(bar.center()));
        assert_eq!(
            super::toolbar_underline_name(Some("show_cursor"), true).as_deref(),
            Some("show_cursor")
        );
        assert!(super::toolbar_underline_name(Some("show_cursor"), false).is_none());
        let segment = super::anchored_underline(token);
        assert!((segment[0].x - token.left()).abs() < 0.1);
        assert!((segment[1].x - token.right()).abs() < 0.1);
        assert!((segment[0].y - (token.bottom() - 1.0)).abs() < 0.1);
        assert!(segment[0].y > gap.y);
    }
    #[test]
    fn divider_ratio_changes_when_dragged() {
        let start = 0.5;
        let next = super::dragged_split_ratio(100.0, 400.0, 400.0);
        assert!((next - 0.75).abs() < 0.001);
        assert!(next != start);
        assert!((super::dragged_split_ratio(100.0, 400.0, 0.0) - 0.15).abs() < 0.001);
        assert!((super::dragged_split_ratio(100.0, 400.0, 10_000.0) - 0.85).abs() < 0.001);
    }
    #[test]
    fn copy_text_matches_the_source_range() {
        let lines = [
            "fn compare(left: &str, right: &str) {",
            "    reload_compare();",
            "}",
        ];
        let anchor = TextLoc { row: 1, col: 4 };
        let head = TextLoc { row: 1, col: 18 };
        assert_eq!(range_text(&lines, anchor, head), "reload_compare");
        assert_eq!(
            range_text(
                &lines,
                TextLoc { row: 0, col: 3 },
                TextLoc { row: 1, col: 4 }
            ),
            "compare(left: &str, right: &str) {\n    "
        );
        assert_eq!(range_text(&lines, anchor, anchor), "");
    }
    #[test]
    fn drag_maps_to_source_range() {
        let lines = ["fn greet() {", "    hello()", "}"];
        let press = TextLoc { row: 0, col: 3 };
        let release = TextLoc { row: 1, col: 9 };
        assert_eq!(range_text(&lines, press, release), "greet() {\n    hello");
        assert_eq!(range_text(&lines, release, press), "greet() {\n    hello");
        assert_eq!(range_text(&lines, press, press), "");
        let one = ["let message = greet(\"ada\");"];
        assert_eq!(
            range_text(
                &one,
                TextLoc { row: 0, col: 14 },
                TextLoc { row: 0, col: 19 }
            ),
            "greet"
        );
    }
    #[test]
    fn deletion_press_hits_the_mark_then_the_frame_then_outside() {
        let marks = [super::super::DeletionGeom {
            id: egui::Id::NULL,
            index: 0,
            rect: egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(40.0, 38.0)),
        }];
        let popup = egui::Rect::from_min_max(egui::pos2(10.0, 40.0), egui::pos2(200.0, 120.0));
        assert_eq!(
            super::deletion_target(&marks, Some(popup), Some(0), egui::pos2(12.0, 22.0)),
            Some(crate::diff::DeletionClick::Mark(0))
        );
        assert_eq!(
            super::deletion_target(&marks, Some(popup), Some(0), egui::pos2(20.0, 50.0)),
            Some(crate::diff::DeletionClick::InsideFrame)
        );
        assert_eq!(
            super::deletion_target(&marks, Some(popup), Some(0), egui::pos2(300.0, 50.0)),
            Some(crate::diff::DeletionClick::Outside)
        );
        assert_eq!(
            super::deletion_target(&marks, Some(popup), None, egui::pos2(300.0, 50.0)),
            None
        );
        let mut open = Some(0);
        crate::diff::deletion_click(&mut open, crate::diff::DeletionClick::Outside);
        assert_eq!(open, None);
    }

    #[test]
    fn hunk_reveal_scrolls_to_the_mapped_row() {
        let diff = "\
@@ -1,1 +1,1 @@
 alpha
@@ -40,1 +40,1 @@ later
 beta
@@ -80,1 +80,1 @@ end
 gamma
";
        let parsed = crate::diff::parse_unified(diff);
        let mut marks = crate::diff::hunk_marks(&parsed.lines);
        let oid = "0123456789abcdef0123456789abcdef01234567";
        for mark in &mut marks {
            mark.address = reviewable_model::line_address(Some(oid), "src/a.rs", mark.line);
        }
        let unified = crate::diff::unified_model(&parsed.lines);
        let rows = unified.rows.len();
        let mut current = 0;
        let mut landed = Vec::new();
        while landed.len() < marks.len() {
            let Some(mark) = crate::diff::next_hunk(&marks, current) else {
                break;
            };
            let address = reviewable_model::address::parse(&mark.address).unwrap();
            assert_eq!(address.line(), Some(mark.line));
            assert!(mark.address.starts_with("reviewable://commit/"));
            let cmd = super::hunk_reveal(mark, false, Some(&unified));
            let super::super::Cmd::RevealHunk { line, row, nav } = cmd else {
                panic!("hunk buttons reveal a viewport row");
            };
            assert_eq!(line, mark.line);
            assert_eq!(nav, unified.rows[mark.unified_row].new_no);
            let index = super::scrolled_row(row, rows).unwrap();
            assert_eq!(index, mark.unified_row);
            assert_eq!(row, crate::diff::hunk_scroll_row(mark, false));
            landed.push(index);
            current = mark.line;
        }
        assert_eq!(landed, vec![0, 2, 4]);
        let beta = marks.iter().find(|mark| mark.line == 40).unwrap();
        assert_ne!(super::scrolled_row(beta.line, rows), Some(beta.unified_row));

        let split = super::hunk_reveal(&marks[1], true, None);
        let super::super::Cmd::RevealHunk { row, nav, .. } = split else {
            panic!("split reveal");
        };
        assert_eq!(nav, Some(marks[1].line));
        assert_eq!(
            super::scrolled_row(row, parsed.rows.len()),
            Some(marks[1].split_row)
        );
        assert_ne!(marks[1].split_row, (marks[1].line as usize) - 1);
    }

    #[test]
    fn next_on_a_full_file_diff_leaves_the_first_hunk() {
        let diff = "\
@@ -1,12 +1,16 @@
 kept comment
+// address, so two bindings that share a display name stay distinct.
 still a comment
 use std::collections::HashMap;
+use reviewable_model::Address;
+use reviewable_model::Focus;
 use std::path::Path;
 pub const MAX_SYMBOLS_PER_FILE: usize = 2_000;
+pub const MAX_BODY_CHECKS: usize = 100;
 pub const MAX_BODY: usize = 8_000;
";
        let parsed = crate::diff::parse_unified(diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3);
        let unified = crate::diff::unified_model(&parsed.lines);
        let rows = unified.rows.len();
        let mut current = 0;
        let mut landed = Vec::new();
        while landed.len() < marks.len() {
            let Some(mark) = crate::diff::next_hunk(&marks, current) else {
                break;
            };
            let cmd = super::hunk_reveal(mark, false, Some(&unified));
            let super::super::Cmd::RevealHunk { line, row, .. } = cmd else {
                panic!("next hunk reveals a row");
            };
            assert_eq!(line, mark.line);
            let index = super::scrolled_row(row, rows).unwrap();
            assert_eq!(index, mark.unified_row);
            landed.push((line, index));
            current = line;
        }
        assert_eq!(landed.len(), 3);
        assert_ne!(landed[0].0, landed[1].0);
        assert_ne!(landed[1].1, landed[0].1);
        assert_ne!(landed[1].1, 0);
        assert_eq!(
            unified.rows[landed[1].1].text,
            "use reviewable_model::Address;"
        );
        assert_eq!(
            unified.rows[landed[2].1].text,
            "pub const MAX_BODY_CHECKS: usize = 100;"
        );
        let split = super::hunk_reveal(&marks[1], true, None);
        let super::super::Cmd::RevealHunk { row, .. } = split else {
            panic!("split reveal");
        };
        assert_eq!(
            super::scrolled_row(row, parsed.rows.len()),
            Some(marks[1].split_row)
        );
        assert_ne!(marks[1].split_row, marks[0].split_row);
    }

    #[test]
    fn hunk_toolbar_is_previous_counter_and_next() {
        assert!(super::hunk_toolbar(&[], 0).is_none());
        let mut diff = String::from("@@ -1,24 +1,36 @@\n");
        for region in 1..=12 {
            diff.push_str(" kept\n");
            diff.push_str(&format!("+region {region}\n"));
        }
        let parsed = crate::diff::parse_unified(&diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 12);
        let fourth = super::hunk_toolbar(&marks, marks[3].line).unwrap();
        assert_eq!(fourth.widgets(), ["Previous hunk", "4 / 12", "Next hunk"]);
        assert_ne!(fourth.widgets().len(), marks.len());
        assert!(fourth.previous);
        assert!(fourth.next);
        let later = crate::diff::next_hunk(&marks, marks[3].line).unwrap();
        assert_eq!(later.line, marks[4].line);
        assert_ne!(later.unified_row, marks[0].unified_row);
        assert_eq!(
            super::hunk_toolbar(&marks, later.line).unwrap().counter,
            "5 / 12"
        );
        assert_eq!(
            super::hunk_toolbar(&marks, marks[11].line).unwrap().counter,
            "12 / 12"
        );
        let wrapped = crate::diff::next_hunk(&marks, marks[11].line).unwrap();
        assert_eq!(wrapped.line, marks[0].line);
        assert_eq!(
            super::hunk_toolbar(&marks, wrapped.line).unwrap().counter,
            "1 / 12"
        );
    }

    #[test]
    fn next_and_previous_cycle_three_hunks() {
        let diff = "\
@@ -1,1 +1,1 @@
 alpha
@@ -40,1 +40,1 @@ later
 beta
@@ -80,1 +80,1 @@ end
 gamma
";
        let parsed = crate::diff::parse_unified(diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3);
        let from_last = crate::diff::next_hunk(&marks, marks[2].line).unwrap();
        assert_eq!(from_last.line, marks[0].line);
        assert_ne!(from_last.unified_row, marks[2].unified_row);
        assert_eq!(
            super::hunk_toolbar(&marks, from_last.line).unwrap().counter,
            "1 / 3"
        );
        let from_first = crate::diff::prev_hunk(&marks, marks[0].line).unwrap();
        assert_eq!(from_first.line, marks[2].line);
        assert_ne!(from_first.split_row, marks[0].split_row);
        assert_eq!(
            super::hunk_toolbar(&marks, from_first.line)
                .unwrap()
                .counter,
            "3 / 3"
        );
        assert_eq!(
            super::hunk_toolbar(&marks, marks[1].line).unwrap().counter,
            "2 / 3"
        );

        let one =
            crate::diff::hunk_marks(&crate::diff::parse_unified("@@ -4,1 +4,1 @@\n only\n").lines);
        assert_eq!(one.len(), 1);
        assert_eq!(
            crate::diff::next_hunk(&one, one[0].line).map(|mark| mark.line),
            Some(one[0].line)
        );
        assert_eq!(
            crate::diff::prev_hunk(&one, one[0].line).map(|mark| mark.line),
            Some(one[0].line)
        );
        assert_eq!(
            super::hunk_toolbar(&one, one[0].line).unwrap().counter,
            "1 / 1"
        );
        assert!(super::hunk_toolbar(&[], 0).is_none());
    }

    fn code_claim() -> super::PointerClaim {
        super::PointerClaim {
            pressed: true,
            down: true,
            released: false,
            press_in_code: true,
            code_owns_pointer: true,
            other_owns_pointer: false,
            over_text: false,
            over_gutter: false,
            selecting: false,
            noting: false,
            jump: false,
            alt: false,
            double_click: false,
            suppress: false,
        }
    }

    fn open_file_app() -> super::super::ReviewApp {
        let mut app = super::super::ReviewApp::new(None);
        let lines = (0..48)
            .map(|index| format!("abcdefghijklmnopqrstuvwxyz 0123456789 line {index}"))
            .collect();
        app.session = Some(super::super::Session {
            root: std::path::PathBuf::from("/tmp/reviewable-gesture"),
            branches: vec!["main".to_owned()],
            default_branch: "main".to_owned(),
            review_branch: "main".to_owned(),
            base_branch: "main".to_owned(),
            review_oid: String::new(),
            base_oid: String::new(),
            three_dot: false,
            compare_note: String::new(),
            changes: Vec::new(),
            tree: crate::git::TreeNode {
                name: String::new(),
                rel: String::new(),
                is_dir: true,
                children: Vec::new(),
            },
            tree_truncated: false,
            index: crate::symbols::SymbolIndex::default(),
            index_ready: false,
            center: super::super::Center::File {
                path: "src/demo.rs".to_owned(),
                lines,
                truncated: false,
            },
            explain: super::super::explain::ExplainPanes::default(),
            highlights: None,
            highlight_line: None,
            scroll_line: None,
            scroll_row: None,
            scroll_name: String::new(),
            land_name: String::new(),
        });
        app
    }

    fn paint_open_file(app: &mut super::super::ReviewApp, ui: &mut egui::Ui) {
        let mut mode = app.diff_mode;
        let mut divider = None;
        let mut track = None;
        let mut cmds = Vec::new();
        let mut find_frame = None;
        let gutter_span = app.gutter.as_ref().map(|drag| {
            let (start, end) = crate::shell::ordered_lines(drag.anchor, drag.head);
            (drag.side, start, end)
        });
        let occurrence = app.occurrence.clone();
        let tab_id = app.tabs.active().id;
        let hunk_at = app.hunk_at;
        let note_count = app.notes.len();
        let ratio = app.split_ratio;
        super::paint_center(
            ui,
            super::CenterPaint {
                session: app.session.as_ref(),
                mode: &mut mode,
                scroll_line: None,
                pulse: 0.0,
                code: &mut app.code,
                split_ratio: ratio,
                divider: &mut divider,
                track: &mut track,
                cmds: &mut cmds,
                tab_id,
                occurrence: occurrence.as_deref(),
                gutter_span,
                hunk_at,
                note_count,
                find_hits: &[],
                find_active: None,
                find_frame: &mut find_frame,
                open_deletion: &mut app.open_deletion,
                deletion_popup: &mut app.deletion_popup,
                notes: super::super::notes::NoteUi {
                    notes: &mut app.notes,
                    draft: &mut app.draft,
                    edit_id: &mut app.note_edit_id,
                    draft_scroll: &mut app.draft_scroll,
                    draft_focus: &mut app.draft_focus,
                    open_list: &mut app.notes_open,
                },
                hover_bar: app.hover.as_ref().and_then(|hover| hover.bar),
            },
        );
        app.diff_mode = mode;
        app.find_frame = find_frame;
    }

    /// One real frame: the same begin, paint, and finish the window uses.
    fn run_code_frame(
        app: &mut super::super::ReviewApp,
        ctx: &egui::Context,
        time: f64,
        pos: Option<egui::Pos2>,
        press: Option<bool>,
    ) -> egui::Rect {
        let mut events = Vec::new();
        if let Some(pos) = pos {
            events.push(egui::Event::PointerMoved(pos));
            if let Some(pressed) = press {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 640.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut notes_rect = None;
        let output = ctx.run_ui(input, |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            app.begin_frame_selection(ui.ctx());
            let notes = ui.button("Notes");
            notes_rect = Some(notes.rect);
            paint_open_file(app, ui);
            app.finish_frame_selection(ui.ctx());
        });
        output.drop_without_applying_deltas();
        notes_rect.expect("notes button")
    }

    #[test]
    fn dragging_a_code_row_selects_text() {
        let mut app = open_file_app();
        let ctx = egui::Context::default();
        run_code_frame(&mut app, &ctx, 0.1, None, None);
        let geom = app.code.geoms.first().expect("a code row is on screen");
        let start = egui::pos2(geom.origin.x + 6.0, geom.rect.center().y);
        let end = egui::pos2(geom.origin.x + 96.0, geom.rect.center().y);
        assert!(
            geom.rect.contains(start) && start.x >= geom.origin.x,
            "drag must start on the code text"
        );
        run_code_frame(&mut app, &ctx, 0.2, Some(start), None);
        run_code_frame(&mut app, &ctx, 0.3, Some(start), Some(true));
        run_code_frame(&mut app, &ctx, 0.4, Some(end), None);
        run_code_frame(&mut app, &ctx, 0.5, Some(end), Some(false));
        let selection = app
            .code
            .selection
            .expect("a drag that starts on a code row selects text");
        let text = super::selected_text(
            app.session.as_ref().expect("file"),
            app.diff_mode,
            selection,
        );
        assert!(
            text.chars().count() >= 2,
            "drag produced {text:?} from {selection:?}"
        );
        assert!(app.draft.is_none(), "a text drag does not open a note");
    }

    #[test]
    fn dragging_the_gutter_opens_a_note_draft() {
        let mut app = open_file_app();
        let ctx = egui::Context::default();
        run_code_frame(&mut app, &ctx, 0.1, None, None);
        let geom = app.code.geoms.first().expect("a code row is on screen");
        let start = egui::pos2(geom.rect.left() + 12.0, geom.rect.center().y);
        let end = egui::pos2(start.x, start.y + super::ROW_H * 2.0);
        assert!(
            geom.rect.contains(start) && start.x < geom.origin.x,
            "drag must start in the gutter"
        );
        run_code_frame(&mut app, &ctx, 0.2, Some(start), None);
        run_code_frame(&mut app, &ctx, 0.3, Some(start), Some(true));
        run_code_frame(&mut app, &ctx, 0.4, Some(end), None);
        run_code_frame(&mut app, &ctx, 0.5, Some(end), Some(false));
        let draft = app
            .draft
            .as_ref()
            .expect("a gutter drag opens a note draft");
        assert_eq!(draft.path, "src/demo.rs");
        assert!(
            draft.end_line > draft.start_line,
            "the drag should cover more than one line, got {draft:?}"
        );
        assert!(
            app.code.selection.is_none(),
            "a gutter drag does not select text"
        );
    }

    #[test]
    fn scrollbar_and_nav_presses_do_not_select_text_or_open_a_note() {
        let mut app = open_file_app();
        let ctx = egui::Context::default();
        let notes = run_code_frame(&mut app, &ctx, 0.1, None, None);
        let viewport = app.code.viewport.expect("code viewport");
        assert!(
            notes.bottom() <= viewport.top() + 1.0,
            "the nav button must sit outside the code rows"
        );
        let notes_at = notes.center();
        run_code_frame(&mut app, &ctx, 0.2, Some(notes_at), None);
        run_code_frame(&mut app, &ctx, 0.3, Some(notes_at), Some(true));
        let notes = run_code_frame(&mut app, &ctx, 0.4, Some(notes_at), Some(false));
        assert!(
            notes.contains(notes_at),
            "release missed the nav button at {notes_at:?}"
        );
        assert!(
            app.code.selection.is_none(),
            "a nav button press selected text"
        );
        assert!(app.draft.is_none(), "a nav button press opened a note");

        let viewport = app.code.viewport.expect("code viewport");
        let on_bar = egui::pos2(viewport.right() - 4.0, viewport.top() + 40.0);
        let dragged = egui::pos2(on_bar.x, on_bar.y + 160.0);
        let before = app.code.scroll_offset;
        run_code_frame(&mut app, &ctx, 0.5, Some(on_bar), None);
        run_code_frame(&mut app, &ctx, 0.6, Some(on_bar), Some(true));
        run_code_frame(&mut app, &ctx, 0.7, Some(dragged), None);
        run_code_frame(&mut app, &ctx, 0.8, Some(dragged), Some(false));
        let offset = app.code.scroll_offset.expect("scroll offset");
        assert!(
            offset.y > 1.0 && before.is_none_or(|prev| (offset.y - prev.y).abs() > 1.0),
            "the press missed the scrollbar, offset {offset:?} was {before:?}"
        );
        assert!(
            app.code.selection.is_none(),
            "a scrollbar press selected the text under it"
        );
        assert!(app.draft.is_none(), "a scrollbar press opened a note");
    }

    #[test]
    fn code_drag_keeps_selecting_when_the_pointer_crosses_a_bar() {
        let mut claim = code_claim();
        claim.pressed = false;
        claim.selecting = true;
        claim.over_text = true;
        assert_eq!(super::pointer_intent(claim), super::PointerIntent::DragText);

        claim.over_text = false;
        claim.code_owns_pointer = false;
        claim.other_owns_pointer = true;
        claim.press_in_code = true;
        assert_eq!(super::pointer_intent(claim), super::PointerIntent::DragText);
    }

    #[test]
    fn a_line_selection_spans_the_pane_not_the_gutter() {
        let pane =
            egui::Rect::from_min_size(egui::pos2(0.0, 80.0), egui::vec2(800.0, super::ROW_H));
        let text_x = super::GUTTER_W;
        let band = super::note_line_band(pane, text_x);
        assert!(
            (band.width() - pane.width()).abs() < 0.5,
            "highlight width {} stopped short of the pane {}",
            band.width(),
            pane.width()
        );
        assert!(band.right() > text_x + 100.0);
        assert!((band.left() - pane.left()).abs() < 0.5);
        assert!((band.height() - super::ROW_H).abs() < 0.5);
        // A split pane is the row that was passed in, not the other side.
        let right =
            egui::Rect::from_min_size(egui::pos2(420.0, 80.0), egui::vec2(300.0, super::ROW_H));
        let right_band = super::note_line_band(right, right.left() + super::GUTTER_W);
        assert!((right_band.width() - 300.0).abs() < 0.5);
        assert!((right_band.left() - 420.0).abs() < 0.5);
        assert!(right_band.width() > super::GUTTER_W + 40.0);
    }

    #[test]
    fn a_three_line_selection_is_full_rows_without_a_gap() {
        let width = 640.0;
        let text_x = super::GUTTER_W + 12.0;
        let bands: Vec<_> = (0..3)
            .map(|index| {
                let row = egui::Rect::from_min_size(
                    egui::pos2(16.0, 40.0 + index as f32 * super::ROW_H),
                    egui::vec2(width, super::ROW_H),
                );
                super::note_line_band(row, text_x)
            })
            .collect();
        for band in &bands {
            assert!((band.width() - width).abs() < 0.5);
            assert!(band.right() > text_x + 100.0);
            assert!((band.height() - super::ROW_H).abs() < 0.5);
        }
        assert!((bands[0].bottom() - bands[1].top()).abs() < 0.5);
        assert!((bands[1].bottom() - bands[2].top()).abs() < 0.5);
        let covered = bands[2].bottom() - bands[0].top();
        assert!((covered - 3.0 * super::ROW_H).abs() < 0.5);
    }

    #[test]
    fn split_block_column_does_not_cross_the_divider() {
        let full = 500.0;
        let (left_x, left_w) = super::block_column(full, 0.35, 0);
        let (right_x, right_w) = super::block_column(full, 0.35, 1);
        assert!(left_w > 40.0);
        assert!(right_w > 40.0);
        assert!(left_x + left_w <= right_x + 0.01);
        assert!((left_x + left_w + super::SPLIT_GAP - right_x).abs() < 0.01);
        assert!((right_x + right_w - full).abs() < 0.01);
    }

    #[test]
    fn self_method_call_is_the_hover_target_and_an_unknown_show_is_not() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-ui-self-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let source = "\
struct ReviewApp;
impl super::ReviewApp {
    fn poll_index(&mut self) {}
    fn poll_highlight(&mut self) {}
}
impl eframe::App for super::ReviewApp {
    fn logic(&mut self) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }
}
fn show() {}
fn foreign() {
    something.show();
}
";
        std::fs::write(dir.join("src/app.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let call = "        self.poll_index(ctx);";
        let call_line = source[..source.find(call).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count() as u32
            + 1;
        let call_col = call.find("poll_index").unwrap() as u32;
        let method = index
            .symbols
            .iter()
            .find(|symbol| symbol.name == "poll_index" && symbol.path == "src/app.rs")
            .expect("poll_index");
        let resolved = index
            .resolve_at_byte("poll_index", "src/app.rs", call_line, call_col)
            .expect("self.poll_index( resolves");
        assert!(resolved.unique);
        assert_eq!(resolved.best.address, method.address);
        assert_eq!(
            super::hovered_underline_names(
                call,
                &[],
                &index,
                "src/app.rs",
                call_line,
                Some("poll_index"),
                Some(call_col),
            ),
            vec!["poll_index".to_owned()]
        );
        let show = "    something.show();";
        let show_line = source[..source.find(show).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count() as u32
            + 1;
        let show_col = show.find("show").unwrap() as u32;
        assert!(
            super::hovered_underline_names(
                show,
                &[],
                &index,
                "src/app.rs",
                show_line,
                Some("show"),
                Some(show_col),
            )
            .is_empty()
        );
        assert!(
            index
                .resolve_at_byte("show", "src/app.rs", show_line, show_col)
                .is_none_or(|hit| !hit.unique)
        );
    }

    #[test]
    fn wheel_over_the_toolbar_changes_code_scroll_and_a_scrollbar_does_not() {
        let offset = egui::vec2(8.0, 120.0);
        let delta = egui::vec2(0.0, -36.0);
        let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(240.0, 68.0));
        let scrollbar = egui::Rect::from_min_max(egui::pos2(880.0, 40.0), egui::pos2(896.0, 520.0));
        assert!(!toolbar.intersects(scrollbar));
        let moved =
            super::code_scroll_after_wheel(offset, delta, toolbar.center(), toolbar, &[scrollbar]);
        assert_ne!(moved, offset);
        assert_eq!(moved, offset - delta);
        let held = super::code_scroll_after_wheel(
            offset,
            delta,
            scrollbar.center(),
            toolbar,
            &[scrollbar],
        );
        assert_eq!(held, offset);
    }

    #[test]
    fn wheel_over_the_painted_toolbar_scrolls_and_the_scrollbar_stays_the_same() {
        let over_toolbar = wheel_delta(true, false);
        assert!(
            over_toolbar.abs() > 0.5,
            "a wheel whose pointer is inside the toolbar should move the code, got {over_toolbar}"
        );
        let bar = wheel_delta(false, true);
        let bar_with_toolbar = wheel_delta(true, true);
        assert!(
            (bar - bar_with_toolbar).abs() < 0.5,
            "a wheel on the scrollbar changed from {bar} to {bar_with_toolbar} when the toolbar was open"
        );
    }

    fn wheel_delta(toolbar: bool, on_scrollbar: bool) -> f32 {
        let mut app = open_file_app();
        let ctx = egui::Context::default();
        let _ = run_wheel_frame(&mut app, &ctx, 0.20, None, None, None);
        let viewport = app.code.viewport.expect("code viewport");
        let requested = egui::Rect::from_min_size(
            egui::pos2(viewport.left() + 96.0, viewport.top() + 40.0),
            egui::vec2(180.0, 28.0),
        );
        assert!(viewport.contains(requested.center()));
        let painted = if toolbar {
            let painted = run_wheel_frame(&mut app, &ctx, 0.30, None, None, Some(requested))
                .expect("toolbar");
            app.hover = Some(super::super::Hover {
                name: "line".to_owned(),
                file: "src/demo.rs".to_owned(),
                line: Some(2),
                start: 0,
                end: 4,
                side: 0,
                token: egui::Rect::from_min_size(
                    egui::pos2(requested.left(), requested.bottom() + 8.0),
                    egui::vec2(48.0, super::ROW_H),
                ),
                bar: Some(painted),
                explain: None,
            });
            Some(painted)
        } else {
            None
        };
        let before = app.code.scroll_offset.unwrap_or(egui::Vec2::ZERO);
        let pointer = if on_scrollbar {
            let at = egui::pos2(viewport.right() - 4.0, viewport.center().y);
            assert!(
                painted.is_none_or(|bar| !bar.contains(at)),
                "the scrollbar probe must sit outside the toolbar"
            );
            at
        } else {
            painted.expect("toolbar wheel").center()
        };
        let _ = run_wheel_frame(
            &mut app,
            &ctx,
            0.40,
            Some(pointer),
            Some(egui::vec2(0.0, -4.0)),
            toolbar.then_some(requested),
        );
        let after = app.code.scroll_offset.expect("scroll offset");
        after.y - before.y
    }

    fn run_wheel_frame(
        app: &mut super::super::ReviewApp,
        ctx: &egui::Context,
        time: f64,
        pointer: Option<egui::Pos2>,
        wheel: Option<egui::Vec2>,
        toolbar: Option<egui::Rect>,
    ) -> Option<egui::Rect> {
        let mut events = Vec::new();
        if let Some(pos) = pointer {
            events.push(egui::Event::PointerMoved(pos));
        }
        if let Some(delta) = wheel {
            events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 640.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut painted = None;
        let output = ctx.run_ui(input, |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            app.begin_frame_selection(ui.ctx());
            paint_open_file(app, ui);
            if let Some(rect) = toolbar {
                let shown = egui::Area::new(egui::Id::unique("test-hover-toolbar"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(rect.left_top())
                    .pivot(egui::Align2::LEFT_TOP)
                    .interactable(true)
                    .movable(false)
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(rect.size());
                        let _ = ui.button("Call path to here");
                        let _ = ui.add_enabled(false, egui::Button::new("Explain"));
                        let _ = ui.add_enabled(false, egui::Button::new("References"));
                    });
                painted = Some(shown.response.rect);
            }
            app.finish_frame_selection(ui.ctx());
        });
        output.drop_without_applying_deltas();
        painted
    }
}
