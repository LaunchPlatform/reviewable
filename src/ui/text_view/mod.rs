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
mod hover;
mod idents;
mod input;
mod pointer;
mod row;
mod selection;
#[cfg(test)]
mod tests;
mod wheel;

pub(super) use cells::PaneFrame;
pub(super) use cells::line_at;
pub(super) use cells::painted_cells;
pub(super) use hover::HoverAnchor;
pub(super) use hover::HoverHit;
pub(super) use hover::anchored_underline;
pub(super) use hover::finish_hover;
pub(super) use hover::relocated_token;
pub(super) use hover::settle_hover;
pub(super) use hover::toolbar_underline_name;
pub(in crate::ui) use idents::column_byte;
pub(super) use pointer::ctrl_or_cmd;
#[cfg(test)]
pub(super) use pointer::jump_modifiers;
#[cfg(test)]
pub(super) use pointer::pointer_wants_jump;
#[cfg(test)]
pub(super) use selection::range_text;
pub(super) use selection::selected_text;
pub(super) use selection::selection_nonempty;
#[cfg(test)]
pub(super) use selection::span_selection;

pub(super) const ROW_H: f32 = 18.0;
pub(super) const GUTTER_W: f32 = 68.0;
pub(super) const CODE_SIZE: f32 = 13.0;
pub(super) const SPLIT_GAP: f32 = 6.0;
pub(super) const HOVER_PAD: f32 = 6.0;

pub(super) struct PaintEnv<'a> {
    code: &'a mut CodeState,
    pointer: PointerFrame,
    line: Option<u32>,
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
    /// 0..1 brightness added to the jump target while the scroll eases in.
    pulse: f32,
    scroll_line: Option<u32>,
    split_ratio: f32,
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
    pub(super) symbol_marks: &'a [crate::symbols::SymbolMark],
    pub(super) pin_washes: &'a [super::PinWash],
    pub(super) pins: &'a [super::SymbolPin],
    pub(super) gutter_span: Option<(u8, u32, u32)>,
    pub(super) hunk_at: u32,
    pub(super) note_count: usize,
    pub(super) find_hits: &'a [super::find::TextHit],
    pub(super) find_active: Option<usize>,
    pub(super) find_frame: &'a mut Option<PaneFrame>,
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
        symbol_marks,
        pin_washes,
        pins,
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
            crate::ui::app::events::hunk_bar(ui, &parsed.lines, hunk_at, split, cmds);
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
                prior_viewport,
            };
            show_diff(
                ui,
                path,
                parsed,
                split,
                side(session.highlights.as_ref(), path, true),
                side(session.highlights.as_ref(), path, false),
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
                prior_viewport,
            };
            show_file(
                ui,
                path,
                lines,
                side(session.highlights.as_ref(), path, true),
                &mut env,
            )
        }
    }
}

pub(super) fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a repository.");
    ui.label("Type a path above, or use Browse.");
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
            *env.find_frame = Some(PaneFrame::split(viewport, left_w));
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
            *env.find_frame = Some(PaneFrame::unified(viewport));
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
            let (rect, deleted) = show_deletion_frame(ui, anchor, mark, env.tab_id, index, path);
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
        *env.find_frame = Some(PaneFrame::unified(viewport));
    }
    hit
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
    highlights: Option<&'a FileHighlights>,
    path: &str,
    new_side: bool,
) -> Option<&'a Highlighted> {
    let highlights = highlights?;
    if highlights.path != path {
        return None;
    }
    if new_side {
        highlights.new_side.as_ref()
    } else {
        highlights.old_side.as_ref()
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
