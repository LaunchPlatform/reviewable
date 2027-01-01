//! Painting one code row: gutter, colors, find hits, and underlines.

use super::PaintEnv;
use super::Span;
use super::document::annotation_line_band;
use super::idents::column_byte;
use super::idents::ident_at_byte;
use super::idents::ident_at_cursor;
use super::idents::in_string_or_comment;
use super::idents::is_path_keyword;
use super::idents::other_keyword;
use super::idents::rust_keyword;
use super::idents::scan_idents;
use super::pointer::ClickKind;
use super::pointer::CodeActivity;
use super::pointer::JumpModifier;
use super::pointer::OriginFallback;
use super::pointer::PointerClaim;
use super::pointer::PointerIntent;
use super::pointer::PointerOwnership;
use super::pointer::PointerTarget;
use super::pointer::hover_code_cursor;
use super::pointer::pointer_intent;
use super::pointer::pointer_reaches_code;
use super::pointer::pointer_wants_jump;
use super::pointer::press_started_in_code;
use super::pointer::response_owns_pointer;
use super::selection::SelPaint;
use super::selection::SelectionExtend;
use super::selection::apply_press;
use super::selection::char_at;
use super::selection::paint_text_selection;
use super::selection::selection_nonempty;
use super::selection::word_selection;
use super::split_columns;
use crate::diff::LineKind;
use crate::highlight::TokenKind;
use crate::highlight::TokenSpan;
use crate::shell::SymbolActivation;
use crate::shell::symbol_activation;
use crate::symbols::NameRole;
use crate::symbols::SymbolIndex;
use crate::symbols::SymbolMark;
use crate::ui::IdentHit;
use crate::ui::LocHit;
use crate::ui::MenuIdent;
use crate::ui::MenuPick;
use crate::ui::PinColor;
use crate::ui::RowGeom;
use crate::ui::SymbolPin;
use crate::ui::TextLoc;
use crate::ui::hover_toolbar::ExplainTarget;
use crate::ui::inspection::InspectionSource;
use crate::ui::kit;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) enum LineHighlight {
    Normal,
    Active { pulse: f32 },
}

struct SpanContext<'a> {
    file: &'a str,
    row: usize,
    display_pane: crate::ui::CodePane,
    span_rect: egui::Rect,
    text_left: f32,
    text_pos: egui::Pos2,
    galley: &'a egui::Galley,
}

fn handle_span_pointer(
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    ownership: PointerOwnership,
    env: &mut PaintEnv<'_>,
) {
    let over_text = env
        .pointer
        .pos
        .is_some_and(|pos| ctx.span_rect.contains(pos) && pos.x >= ctx.text_left);
    let over_gutter = env
        .pointer
        .pos
        .is_some_and(|pos| ctx.span_rect.contains(pos) && pos.x < ctx.text_left);
    let target = if over_text {
        PointerTarget::Text
    } else if over_gutter {
        PointerTarget::Gutter
    } else {
        PointerTarget::None
    };
    let activity = if env
        .code
        .selection
        .is_some_and(|selection| selection.dragging)
    {
        CodeActivity::Selecting
    } else {
        CodeActivity::Idle
    };
    let claim = PointerClaim {
        button: env.pointer.button,
        ownership,
        target,
        activity,
        click: env.pointer.click,
        jump: env.pointer.modifiers.jump,
        alt: env.pointer.modifiers.alt,
        suppress: env.code.frame.suppress_press,
    };
    if env.pointer.click == ClickKind::Double
        && !env.pointer.modifiers.jump
        && pointer_reaches_code(&claim)
        && over_text
        && let Some(pos) = env.pointer.pos
    {
        let col = char_at(ctx.galley, ctx.text_pos, pos);
        if let Some(selection) = word_selection(span.text, col, ctx.row, ctx.display_pane) {
            env.code.selection = Some(selection);
            env.code.focused = true;
            env.code.frame.pressed_inside = true;
        }
    } else if pointer_intent(claim) == PointerIntent::SelectText
        && let Some(pos) = env.pointer.pos
    {
        let extend = if env.pointer.modifiers.shift {
            SelectionExtend::Extend
        } else {
            SelectionExtend::Replace
        };
        apply_press(
            &mut env.code.selection,
            LocHit {
                loc: TextLoc {
                    row: ctx.row,
                    col: char_at(ctx.galley, ctx.text_pos, pos),
                },
                display_pane: ctx.display_pane,
            },
            extend,
        );
        if !env.pointer.button.down
            && let Some(selection) = &mut env.code.selection
        {
            selection.dragging = false;
        }
        env.code.focused = true;
        env.code.frame.pressed_inside = true;
    }
}

fn paint_nav_line_pulse(
    painter: &egui::Painter,
    ctx: &SpanContext<'_>,
    pane_line: Option<u32>,
    pulse: Option<(Option<u8>, u32, f32)>,
) -> bool {
    let Some((pulse_side, pulse_line, intensity)) = pulse else {
        return false;
    };
    if intensity <= 0.005
        || pane_line != Some(pulse_line)
        || (ctx.display_pane.is_split()
            && pulse_side.is_some_and(|target| target != ctx.display_pane.index()))
    {
        return false;
    }
    let level = intensity.clamp(0.0, 1.0);
    let wash = super::super::kit::clamped_u8(level * 130.0);
    painter.rect_filled(
        ctx.span_rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(150, 205, 255, wash),
    );
    let alpha = super::super::kit::clamped_u8(90.0 + level * 165.0);
    painter.rect_stroke(
        ctx.span_rect,
        0.0,
        egui::Stroke::new(
            2.0,
            egui::Color32::from_rgba_unmultiplied(132, 208, 255, alpha),
        ),
        egui::StrokeKind::Inside,
    );
    true
}

/// Outline around the current line. A solid fill would hide the green or red diff color.
///
/// `emphasis` is 1 when the line just became current and eases to 0. The arrival is a
/// tint over the whole row plus a thicker stroke. Both fade, and a thin outline stays.
fn paint_active_line_border(painter: &egui::Painter, rect: egui::Rect, emphasis: f32) {
    let emphasis = emphasis.clamp(0.0, 1.0);
    if emphasis > 0.02 {
        let wash = super::super::kit::clamped_u8(emphasis * 130.0);
        painter.rect_filled(
            rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(150, 205, 255, wash),
        );
    }
    paint_focus_border(painter, rect, emphasis, 0);
}

/// Hunk arrivals use only this stroke so the diff colors remain steady.
pub(super) fn paint_focus_border(
    painter: &egui::Painter,
    rect: egui::Rect,
    emphasis: f32,
    radius: u8,
) {
    let emphasis = emphasis.clamp(0.0, 1.0);
    let alpha = super::super::kit::clamped_u8(176.0 + emphasis * 79.0);
    let red = super::super::kit::clamped_u8(72.0 + emphasis * 58.0);
    let green = super::super::kit::clamped_u8(148.0 + emphasis * 62.0);
    let blue = super::super::kit::clamped_u8(232.0 + emphasis * 23.0);
    painter.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(
            2.0 + emphasis * 1.5,
            egui::Color32::from_rgba_unmultiplied(red, green, blue, alpha),
        ),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn line_highlight_matches(
    layout: crate::diff::DiffLayout,
    ctx_side: u8,
    active_line: Option<u32>,
    active_side: Option<u8>,
    span_nav_line: Option<u32>,
) -> bool {
    let side_matches = match layout {
        crate::diff::DiffLayout::Unified => true,
        crate::diff::DiffLayout::Split => active_side.unwrap_or(1) == ctx_side,
    };
    side_matches && active_line.is_some() && active_line == span_nav_line
}

fn span_line_highlight(
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    env: &PaintEnv<'_>,
) -> LineHighlight {
    let layout = if ctx.display_pane.is_split() {
        crate::diff::DiffLayout::Split
    } else {
        crate::diff::DiffLayout::Unified
    };
    // The outline follows the number drawn in this pane.
    if line_highlight_matches(
        layout,
        ctx.display_pane.index(),
        env.line,
        env.line_side,
        span.no,
    ) {
        LineHighlight::Active { pulse: env.pulse }
    } else {
        LineHighlight::Normal
    }
}

fn span_column(span_count: usize, index: usize) -> super::wrap::WrapSpan {
    if span_count > 1 {
        super::wrap::WrapSpan::Side(index)
    } else {
        super::wrap::WrapSpan::Full
    }
}

fn span_pane(ctx: &SpanContext<'_>, span: &Span<'_>) -> Option<InspectionSource> {
    crate::ui::inspection::inspection_source_for_span(ctx.display_pane, span.kind)
}

impl<'a> PaintEnv<'a> {
    fn source<'b>(
        &self,
        pane: Option<InspectionSource>,
        path: &'b str,
    ) -> (Option<&'a SymbolIndex>, &'b str)
    where
        'a: 'b,
    {
        if pane == Some(InspectionSource::Before) {
            (self.before_index, self.before_path.unwrap_or(path))
        } else {
            (self.index, path)
        }
    }
}

pub(super) fn code_clip(mut rect: egui::Rect, text_left: f32) -> egui::Rect {
    rect.min.x = rect.left().max(text_left);
    rect
}

/// Fade only the visible continuation of a clipped line. Ramp up over
/// roughly two characters as the first glyph slips behind the gutter.
pub(super) fn paint_left_fade(
    painter: &egui::Painter,
    origin: egui::Pos2,
    galley: &egui::Galley,
    background: egui::Color32,
) {
    let mut edge = painter.clip_rect();
    let offset = edge.left() - origin.x;
    let hidden = offset - galley.mesh_bounds.left().max(0.);
    if hidden <= 0. || offset >= galley.mesh_bounds.right() {
        return;
    }
    let width = galley.rows[0].height();
    edge.set_width(width.min(edge.width()));
    let strength = 0.8 * (hidden / width).min(1.);
    painter.add(egui::Shape::gradient_rect(
        edge,
        egui::Direction::LeftToRight,
        [
            background.gamma_multiply(strength),
            egui::Color32::TRANSPARENT,
        ],
    ));
}

fn paint_span_visuals(
    ui: &egui::Ui,
    painter: &egui::Painter,
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    spans: &[Span<'_>],
    galley: &Arc<egui::Galley>,
    env: &PaintEnv<'_>,
) {
    let shade = crate::ui::appearance::Shade::current(ui);
    let (bg, fg) = line_colors(span.kind, shade);
    if bg != egui::Color32::TRANSPARENT {
        painter.rect_filled(ctx.span_rect, 0.0, bg);
    }
    let code = painter.with_clip_rect(code_clip(ctx.span_rect, ctx.text_left));
    if let (Some(edits), Some(kind), Some(no)) = (env.edits, span.kind, span.no) {
        paint_edits(&code, galley, ctx.text_pos, edits, kind, no, shade);
    }
    // Avoid stacking two blue washes over an active destination.
    let flashed = paint_nav_line_pulse(painter, ctx, span.no, env.nav_line_pulse);
    if let Some(cursor) = env.zen_cursor {
        if let Some(line) = span.no
            && (!ctx.display_pane.is_split()
                || env.nav_split_focus.unwrap_or(1) == ctx.display_pane.index())
        {
            super::cursor::Row {
                line,
                rect: ctx.span_rect,
                origin: ctx.text_pos,
                galley,
            }
            .paint(
                ui,
                if cursor.mode == crate::ui::nav::LineMode::Lines {
                    painter
                } else {
                    &code
                },
                cursor,
                ui.make_persistent_id(("zen-cursor", env.tab_id, ctx.display_pane.index())),
            );
        }
    } else if !flashed
        && env.nav_hunk.is_none()
        && let LineHighlight::Active { pulse } = span_line_highlight(ctx, span, env)
    {
        paint_active_line_border(painter, ctx.span_rect, pulse);
    }
    if !env.zen_cursor.is_some_and(|c| {
        matches!(c.mode, crate::ui::nav::LineMode::Free { .. }) && c.anchor.is_some()
    }) && let Some((marked_side, start, end)) = env.gutter_span
        && marked_side == ctx.display_pane.index()
        && let Some(line_no) = span.no
        && (start..=end).contains(&line_no)
    {
        painter.rect_filled(
            annotation_line_band(ctx.span_rect, ctx.text_left),
            0.0,
            egui::Color32::from_rgba_unmultiplied(120, 160, 255, 80),
        );
    }
    let span_extra = env.wrap.text_inset(
        span_column(spans.len(), usize::from(ctx.display_pane.index())),
        env.gutter_extra,
    );
    paint_gutter_label(
        painter,
        ctx.span_rect,
        span_extra,
        span,
        &env.metrics.font,
        gutter_color(shade),
    );
    let painter = &code;
    if let Some(name) = env.occurrence {
        paint_occurrences(painter, ctx.galley, ctx.text_pos, span.text, name);
    }
    paint_source_flash(ui, painter, ctx, span, env);
    paint_symbol_washes(ui, painter, ctx, span, spans, env);
    if !env.find_hits.is_empty() {
        paint_find_hits(
            painter,
            ctx.galley,
            ctx.text_pos,
            ctx.span_rect,
            env.find_hits,
            env.find_active,
            (ctx.row, ctx.display_pane.index()),
        );
    }
    painter.galley(ctx.text_pos, Arc::clone(galley), fg);
    paint_text_selection(
        painter,
        &SelPaint {
            galley: ctx.galley,
            origin: ctx.text_pos,
            row_rect: ctx.span_rect,
            text: span.text,
            row: ctx.row,
            display_pane: ctx.display_pane,
            selection: env.code.selection,
            focused: env.code.focused && env.zen_cursor.is_none(),
        },
        shade,
    );
    let background = if bg == egui::Color32::TRANSPARENT {
        ui.visuals().extreme_bg_color
    } else {
        bg
    };
    paint_left_fade(painter, ctx.text_pos, galley, background);
}

fn paint_source_flash(
    ui: &egui::Ui,
    painter: &egui::Painter,
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    env: &PaintEnv<'_>,
) {
    let side = if ctx.display_pane.is_split() {
        ctx.display_pane.index()
    } else {
        u8::from(span.kind != Some(LineKind::Removed))
    };
    if let Some(flash) = &env.code.source_flash
        && let Some(line) = span.no
        && let Some(cols) = flash.columns(line, side, ctx.galley.end().index.0)
    {
        if (!ctx.display_pane.is_split() || env.wrap.is_wrap())
            && flash.start(side) == Some((line, cols.start))
        {
            let mut target = super::cursor::Row {
                line,
                rect: ctx.span_rect,
                origin: ctx.text_pos,
                galley: ctx.galley,
            }
            .block(cols.clone());
            // Keep the start visible when the selection exceeds the viewport.
            let width = (painter.clip_rect().width() - 24.).max(1.);
            target.set_width(target.width().min(width));
            super::cursor::reveal(ui, painter, target, 8.);
        }
        paint_token_wash(
            painter,
            ctx.galley,
            ctx.text_pos,
            cols.start,
            cols.end,
            ui.visuals().selection.bg_fill,
            None,
        );
    }
}

fn paint_symbol_washes(
    ui: &egui::Ui,
    painter: &egui::Painter,
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    spans: &[Span<'_>],
    env: &PaintEnv<'_>,
) {
    let link = ui.visuals().hyperlink_color;
    let quiet = quiet_occurrence_color(link);
    let frame = occurrence_frame(link);
    let mut covered = Vec::new();
    let pane = span_pane(ctx, span);
    let (index, file) = env.source(pane, ctx.file);
    for wash in env.pin_washes {
        if wash.pane != pane.unwrap_or(InspectionSource::After) {
            continue;
        }
        for (start, end) in pin_ranges(index, file, &wash.marks, span, &[]) {
            if in_string_or_comment(span.text, span.tokens, start, end) {
                continue;
            }
            covered.push((start, end));
            paint_token_wash(
                painter,
                ctx.galley,
                ctx.text_pos,
                start,
                end,
                wash.color.fill(),
                Some(wash.color.frame()),
            );
        }
    }
    let ranges = match env.mark_pane {
        Some(origin) if Some(origin) != pane => Vec::new(),
        Some(_) => pin_ranges(index, file, env.symbol_marks, span, &[]),
        None => mark_ranges(env.index, ctx.file, env.symbol_marks, span, spans),
    };
    for (start, end) in ranges {
        if in_string_or_comment(span.text, span.tokens, start, end) {
            continue;
        }
        if covered
            .iter()
            .any(|range| ranges_overlap(*range, (start, end)))
        {
            continue;
        }
        paint_token_wash(
            painter,
            ctx.galley,
            ctx.text_pos,
            start,
            end,
            quiet,
            Some(frame),
        );
    }
}

fn span_activation(
    pointer: super::pointer::PointerFrame,
    definition: crate::shell::LocalDefinition,
) -> SymbolActivation {
    let modifiers = if pointer.modifiers.alt {
        crate::shell::ClickModifiers::Alt
    } else if pointer.modifiers.jump {
        crate::shell::ClickModifiers::CtrlOrCmd
    } else {
        crate::shell::ClickModifiers::None
    };
    let click = match pointer.click {
        ClickKind::Double => crate::shell::ClickCount::Double,
        ClickKind::Single => crate::shell::ClickCount::Single,
    };
    symbol_activation(modifiers, click, definition)
}

fn hover_target(
    index: Option<&SymbolIndex>,
    file: &str,
    name: &str,
    line: Option<u32>,
    byte: u32,
    role: NameRole,
) -> (crate::shell::LocalDefinition, Option<ExplainTarget>) {
    use crate::shell::LocalDefinition;
    let Some(line) = line else {
        return (LocalDefinition::Missing, None);
    };
    let symbol = index.and_then(|i| i.resolve_at_column(name, file, Some(line), Some(byte), role));
    match symbol.filter(|r| r.unique) {
        Some(r) => (
            LocalDefinition::Present,
            Some(ExplainTarget::resolved(r.best, file)),
        ),
        None => (LocalDefinition::Missing, Some(ExplainTarget::SYMBOL)),
    }
}

fn inspect_span_ident(
    ui: &egui::Ui,
    response: &egui::Response,
    pointer: Option<egui::Pos2>,
    ctx: &SpanContext<'_>,
    span: &Span<'_>,
    env: &mut PaintEnv<'_>,
    saw_secondary_ident: &mut bool,
) -> Option<IdentHit> {
    let pos = pointer?;
    if !ctx.span_rect.contains(pos) || pos.x < ctx.text_left {
        return None;
    }
    let inspection_source = span_pane(ctx, span);
    let (index, file) = env.source(inspection_source, ctx.file);
    if let (Some(index), Some(line)) = (index, span.nav_line)
        && index
            .line_text(file, line)
            .is_some_and(|text| text != span.text)
    {
        return None;
    }
    let (name, start, end) = hover_token(span, ctx.galley, pos - ctx.text_pos, index, file)?;
    if env.pointer.modifiers.jump
        && let Some(line_no) = span.nav_line
        && let Some(index) = index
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
        paint_underline(ui, ctx, start, end);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let token = token_fragments(ctx.galley, ctx.text_pos, start, end)
        .into_iter()
        .find(|rect| rect.contains(pos))
        .unwrap_or_else(|| token_rect(ctx.galley, ctx.text_pos, start, end))
        .intersect(code_clip(ctx.span_rect, ctx.text_left).intersect(ui.clip_rect()));
    let byte = column_byte(span.text, start);
    let role = span.nav_line.map_or(NameRole::Value, |line_no| {
        index.map_or(NameRole::Value, |index| index.role_at(file, line_no, byte))
    });
    // Highlight queries may color an entire template, including its expressions.
    let code_line = span.nav_line.filter(|&line| match index {
        Some(index) => index.identifier_at(file, line, byte),
        None => !in_string_or_comment(span.text, span.tokens, start, end),
    });
    let (definition, explain) = hover_target(index, file, &name, code_line, byte, role);
    let activation = span_activation(env.pointer, definition);
    let column = span.nav_line.map(|_| byte);
    if response.secondary_clicked() {
        env.code.menu_ident = Some(MenuIdent {
            view_key: env.code.view_key.clone(),
            name: name.clone(),
            file: ctx.file.to_owned(),
            line: span.nav_line,
            column,
            role,
            inspection_source,
            removed_line: (span.kind == Some(LineKind::Removed)).then(|| span.text.to_owned()),
        });
        *saw_secondary_ident = true;
    }
    let jump_mod = if env.pointer.modifiers.jump {
        JumpModifier::Active
    } else {
        JumpModifier::None
    };
    Some(IdentHit {
        explain,
        name,
        file: ctx.file.to_owned(),
        line: span.nav_line,
        column,
        start,
        end,
        side: ctx.display_pane.index(),
        token,
        role,
        inspection_source,
        definition,
        jump: response.clicked()
            && activation == SymbolActivation::LocalJump
            && pointer_wants_jump(jump_mod, env.pointer.click),
        new_tab: response.clicked() && activation == SymbolActivation::NewTab,
        removed_line: (span.kind == Some(LineKind::Removed)).then(|| span.text.to_owned()),
    })
}

fn selection_menu(ui: &mut egui::Ui, code: &mut crate::ui::CodeState) {
    let can_copy = selection_nonempty(code.selection);
    if ui
        .add_enabled_ui(can_copy, |ui| kit::menu_button(ui, "copy", "Copy"))
        .inner
        .clicked()
    {
        code.copy_menu = true;
        ui.close();
    }
    if can_copy && let Some(action) = crate::ui::ai::quotes::actions(ui) {
        code.quote_menu = code.selection.map(|selection| (selection, action));
    }
}

fn show_code_context_menu(response: &egui::Response, env: &mut PaintEnv<'_>) {
    let show_menu = selection_nonempty(env.code.selection)
        || env.code.menu_ident.is_some()
        || response.secondary_clicked()
        || response.context_menu_opened();
    if !show_menu {
        return;
    }
    response.context_menu(|ui| {
        selection_menu(ui, env.code);
        let mut showed_colors = false;
        if let Some(ident) = env.code.menu_ident.clone()
            && ident.view_key == env.code.view_key
        {
            // Queries use the pane path. Queued commands retain the displayed
            // diff path and translate it once when applied.
            let (index, file) = env.source(ident.inspection_source, &ident.file);
            if menu_offers_call_path(index, file, &ident)
                && kit::menu_button(ui, "path", "Call path to here").clicked()
            {
                env.code.menu_pick = Some(MenuPick::CallPath {
                    name: ident.name.clone(),
                    file: ident.file.clone(),
                    line: ident.line,
                    column: ident.column,
                    role: ident.role,
                    inspection_source: ident.inspection_source,
                });
                ui.close();
            }
            if menu_offers_references(index, file, &ident)
                && kit::menu_button(ui, "list-magnifying-glass", "References").clicked()
            {
                env.code.menu_pick = Some(MenuPick::References {
                    name: ident.name.clone(),
                    file: ident.file.clone(),
                    line: ident.line,
                    column: ident.column,
                    role: ident.role,
                    inspection_source: ident.inspection_source,
                });
                ui.close();
            }
            if kit::menu_button(ui, "arrow-square-out", "Open definition").clicked() {
                env.code.menu_pick = Some(MenuPick::Open {
                    name: ident.name.clone(),
                    file: ident.file.clone(),
                    line: ident.line,
                    column: ident.column,
                    new_tab: false,
                    role: ident.role,
                    inspection_source: ident.inspection_source,
                });
                ui.close();
            }
            if kit::menu_button(ui, "tabs", "Open in new tab").clicked() {
                env.code.menu_pick = Some(MenuPick::Open {
                    name: ident.name.clone(),
                    file: ident.file.clone(),
                    line: ident.line,
                    column: ident.column,
                    new_tab: true,
                    role: ident.role,
                    inspection_source: ident.inspection_source,
                });
                ui.close();
            }
            if let Some(address) = menu_pin_address(index, file, &ident) {
                showed_colors = true;
                ui.separator();
                let current = pinned_color(env.pins, &ident.file, &address);
                if let Some(choice) = paint_pin_row(ui, current) {
                    env.code.menu_pick = Some(match choice {
                        PinRowChoice::Color(color) => MenuPick::Pin {
                            file: ident.file.clone(),
                            address,
                            color,
                        },
                        PinRowChoice::Clear => MenuPick::ClearPin {
                            file: ident.file,
                            address,
                        },
                    });
                    ui.close();
                }
            }
        }
        if !env.pins.is_empty() {
            if !showed_colors {
                ui.separator();
            }
            if kit::menu_button(ui, "eraser", "Clear highlights").clicked() {
                env.code.menu_pick = Some(MenuPick::ClearPins);
                ui.close();
            }
        }
    });
}

fn layout_row_spans(
    ui: &egui::Ui,
    spans: &[Span<'_>],
    available: f32,
    env: &PaintEnv<'_>,
) -> (Vec<Arc<egui::Galley>>, Vec<f32>, f32, f32) {
    let metrics = &env.metrics;
    let gutter_extra = env.gutter_extra;
    let wrap = env.wrap;
    let split = spans.len() > 1;
    let shade = crate::ui::appearance::Shade::current(ui);
    let galleys: Vec<_> = spans
        .iter()
        .enumerate()
        .map(|(index, span)| {
            let (_bg, fg) = line_colors(span.kind, shade);
            let column = if split {
                super::wrap::WrapSpan::Side(index)
            } else {
                super::wrap::WrapSpan::Full
            };
            ui.painter().layout_job(line_job(
                span.kind,
                span.text,
                span.tokens,
                fg,
                wrap.span_wrap(column),
                &metrics.font,
                shade,
            ))
        })
        .collect();
    let (widths, gap) = if split {
        let columns = split_columns(available, env.before_pane_width_share, env.split_reveal);
        (vec![columns.left, columns.right], columns.gap)
    } else if wrap.is_wrap() {
        (vec![available], 0.0)
    } else {
        let widths = galleys
            .iter()
            .map(|galley| {
                (metrics.gutter_w + gutter_extra + galley.rect.width() + 16.0).max(available)
            })
            .collect();
        (widths, 0.0)
    };
    let total = if split {
        available
    } else {
        widths.iter().copied().sum::<f32>().max(available)
    };
    (galleys, widths, total, gap)
}

fn row_ownership(response: &egui::Response, env: &PaintEnv<'_>) -> PointerOwnership {
    let row_owns = response_owns_pointer(response);
    // The viewport rect is stored after these rows paint, so it is empty here.
    // The row response is the press that began on this row. A scrollbar or a
    // nav button has its own response, and this one stays idle.
    let fallback = if env.pointer.button.pressed || env.pointer.click == ClickKind::Double {
        OriginFallback::UsePos
    } else {
        OriginFallback::Strict
    };
    let press_in_code = row_owns
        || press_started_in_code(
            env.pointer.press_origin,
            env.pointer.pos,
            fallback,
            env.code.viewport,
        );
    PointerOwnership {
        press_in_code,
        code_owns_pointer: row_owns,
        other_owns_pointer: env.pointer.pointer_in_use && !row_owns,
    }
}

/// Measure the full line for the scrollbar, but keep the row and its hit
/// target across the viewport even when a short line has scrolled out.
pub(super) fn allocate_code_row(
    ui: &mut egui::Ui,
    size: egui::Vec2,
) -> (egui::Rect, egui::Response, f32) {
    let (id, mut rect) = ui.allocate_space(size);
    let offset = ui.clip_rect().left() - rect.left();
    rect = rect.translate(egui::vec2(offset, 0.));
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    (rect, response, offset)
}

pub(super) fn paint_row(
    ui: &mut egui::Ui,
    file: &str,
    row: usize,
    spans: &[Span<'_>],
    height: f32,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let available = env.wrap.row_width(ui.available_width());
    let split = spans.len() > 1;
    let gutter_extra = env.gutter_extra;

    let (galleys, widths, total, gap) = layout_row_spans(ui, spans, available, env);
    let (rect, response, scroll_x) = allocate_code_row(ui, egui::vec2(total, height));
    let ownership = row_ownership(&response, env);
    let pointer = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos());
    let mut x = rect.left();
    let mut hit = None;
    let mut saw_secondary_ident = false;
    for (index, ((span, width), galley)) in spans.iter().zip(widths).zip(galleys).enumerate() {
        let side = u8::try_from(index).unwrap_or(u8::MAX);
        let span_rect =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(width, height));
        let span_painter = ui
            .painter()
            .with_clip_rect(span_rect.intersect(ui.clip_rect()));
        // Scroll mode keeps the deletion gutter on the After pane while the
        // split moves. Wrap mode is measured without it, so the glyphs stay put.
        let span_extra = env
            .wrap
            .text_inset(span_column(spans.len(), index), gutter_extra);
        // Wrap mode paints on the top of the strip. A folded line keeps two
        // points under the galley, so the last visual row stays inside the
        // clip. Scroll mode keeps its one-pixel inset.
        let text_y = if env.wrap.is_wrap() {
            span_rect.top()
        } else {
            span_rect.top() + 1.0
        };
        let text_left = span_rect.left() + env.metrics.gutter_w + span_extra;
        let offset = if split && !env.wrap.is_wrap() {
            super::cursor::split_offset(ui, env, span, &galley, span_rect.right() - text_left, side)
        } else {
            0.
        };
        let text_pos = egui::pos2(text_left - scroll_x - offset, text_y);
        if let Some(pos) = pointer {
            hover_code_cursor(ui, pos, span_rect, text_left, span.no);
        }
        let ctx = SpanContext {
            file,
            row,
            display_pane: if split {
                crate::ui::CodePane::split(side)
            } else {
                crate::ui::CodePane::Single
            },
            span_rect,
            text_left,
            text_pos,
            galley: &galley,
        };
        handle_span_pointer(&ctx, span, ownership, env);
        if ui.is_visible()
            && text_visible(
                span_painter.clip_rect(),
                galley.rect.translate(text_pos.to_vec2()),
            )
        {
            env.code.visible_tokens += span.tokens.len();
        }
        env.code.geoms.push(RowGeom {
            id: response.id,
            row,
            display_pane: ctx.display_pane,
            text_left,
            origin: text_pos,
            rect: span_rect,
            galley: Arc::clone(&galley),
            line_no: span.no,
        });
        paint_span_visuals(ui, &span_painter, &ctx, span, spans, &galley, env);
        if let Some(found) = inspect_span_ident(
            ui,
            &response,
            pointer,
            &ctx,
            span,
            env,
            &mut saw_secondary_ident,
        ) {
            hit = Some(found);
        }
        x += width;
        if split && index == 0 {
            x += gap;
        }
    }
    if response.secondary_clicked() && !saw_secondary_ident {
        env.code.menu_ident = None;
    }
    show_code_context_menu(&response, env);
    hit
}

/// The symbol under the pointer, when that name resolves to one address.
fn menu_pin_address(index: Option<&SymbolIndex>, file: &str, ident: &MenuIdent) -> Option<String> {
    let index = index?;
    let line = ident.line?;
    let column = ident.column?;
    index.symbol_address(file, line, column, &ident.name)
}

fn pinned_color(pins: &[SymbolPin], file: &str, address: &str) -> Option<PinColor> {
    pins.iter()
        .find(|pin| pin.file == file && pin.address == address)
        .map(|pin| pin.color)
}

pub(super) enum PinRowChoice {
    Color(PinColor),
    Clear,
}

/// "Keep highlight" on its own line. The next line is only as wide as the boxes and the clear icon.
///
/// A normal horizontal layout asks for the whole menu width. That stretched this row to the
/// code pane and parked the clear icon at the far edge.
pub(super) fn paint_pin_row(ui: &mut egui::Ui, current: Option<PinColor>) -> Option<PinRowChoice> {
    let mut choice = None;
    ui.label("Keep highlight");
    let gap = 4.0;
    let count = crate::count_f32(PinColor::ALL.len());
    let width = count * COLOR_BOX + count * gap + 18.0;
    ui.allocate_ui_with_layout(
        egui::vec2(width, COLOR_BOX.max(18.0)),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for color in PinColor::ALL {
                let selection = if current == Some(color) {
                    BoxSelection::Selected
                } else {
                    BoxSelection::Unselected
                };
                if color_box(ui, color, selection).clicked() {
                    choice = Some(PinRowChoice::Color(color));
                }
            }
            if current.is_some() && clear_icon(ui, IconState::Enabled).clicked() {
                choice = Some(PinRowChoice::Clear);
            } else if current.is_none() {
                let _ = clear_icon(ui, IconState::Disabled);
            }
        },
    );
    choice
}

const COLOR_BOX: f32 = 16.0;

#[derive(Clone, Copy)]
enum BoxSelection {
    Unselected,
    Selected,
}

#[derive(Clone, Copy)]
enum IconState {
    Disabled,
    Enabled,
}

fn color_box(ui: &mut egui::Ui, color: PinColor, selection: BoxSelection) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(COLOR_BOX, COLOR_BOX), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, color.solid());
        if matches!(selection, BoxSelection::Selected) {
            painter.rect_stroke(
                rect,
                3.0,
                egui::Stroke::new(2.0, egui::Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }
    }
    response
}

fn clear_icon(ui: &mut egui::Ui, state: IconState) -> egui::Response {
    let enabled = matches!(state, IconState::Enabled);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    let response = if enabled {
        response
            .on_hover_text("Clear this highlight")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    if ui.is_rect_visible(rect) {
        let color = if enabled {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let (glyph, mut font) = super::super::kit::phosphor_icon("x")
            .unwrap_or(('×', egui::FontId::proportional(14.0)));
        font.size = 14.0;
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph.to_string(),
            font,
            color,
        );
    }
    response
}

/// Call path is who calls a function. The menu offers it on the same names the hover does.
fn menu_offers_call_path(index: Option<&SymbolIndex>, file: &str, ident: &MenuIdent) -> bool {
    let Some(index) = index else {
        return false;
    };
    if let Some(text) = &ident.removed_line
        && ident.line.is_none()
    {
        // The menu has this line, not the rest of the diff. A definition on
        // the line, or a function the index still knows, is enough.
        return super::super::inspection::removed_line_offers_toolbar(
            index,
            file,
            &ident.name,
            text,
            &[],
        );
    }
    index.shows_toolbar(&ident.name, file, ident.line, ident.column, ident.role)
}

/// A removed line can offer references from its own revision.
fn menu_offers_references(index: Option<&SymbolIndex>, file: &str, ident: &MenuIdent) -> bool {
    if ident.line.is_none() {
        return false;
    }
    let Some(index) = index else {
        return false;
    };
    index.offers_references(&ident.name, file, ident.line, ident.column, ident.role)
}

pub(in crate::ui) fn code_job(
    text: &str,
    tokens: &[TokenSpan],
    fallback: egui::Color32,
    wrap: super::wrap::CodeWrap,
    font: &egui::FontId,
    shade: crate::ui::appearance::Shade,
) -> egui::text::LayoutJob {
    line_job(None, text, tokens, fallback, wrap, font, shade)
}

pub(in crate::ui) fn line_job(
    kind: Option<LineKind>,
    text: &str,
    tokens: &[TokenSpan],
    fallback: egui::Color32,
    wrap: super::wrap::CodeWrap,
    font: &egui::FontId,
    shade: crate::ui::appearance::Shade,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let pitch = match wrap {
        super::wrap::CodeWrap::Scroll => {
            job.wrap.max_width = f32::INFINITY;
            None
        }
        super::wrap::CodeWrap::Pane { width, pitch } => {
            job.wrap.max_width = width.max(1.0);
            job.wrap.break_anywhere = true;
            Some(pitch)
        }
    };
    let format = |color| {
        let mut format = egui::TextFormat::simple(font.clone(), color);
        format.line_height = pitch;
        format
    };
    if text.is_empty() {
        job.append(" ", 0.0, format(fallback));
        return job;
    }
    let mut cursor = 0usize;
    for token in tokens {
        let start = crate::idx(token.start).min(text.len());
        let end = crate::idx(token.end).min(text.len());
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
        let ink = match kind {
            Some(LineKind::Added | LineKind::Removed) => diff_token_color(token.kind, shade),
            _ => token_color(token.kind, shade),
        };
        job.append(&text[start..end], 0.0, format(ink));
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        job.append(&text[cursor..], 0.0, format(fallback));
    }
    job
}

pub(in crate::ui) fn token_color(
    kind: TokenKind,
    shade: crate::ui::appearance::Shade,
) -> egui::Color32 {
    match shade {
        crate::ui::appearance::Shade::Dark => dark_token_color(kind),
        crate::ui::appearance::Shade::Light => light_token_color(kind),
    }
}

fn dark_token_color(kind: TokenKind) -> egui::Color32 {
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

/// Same hue roles as [`dark_token_color`], darkened so they read on white.
fn light_token_color(kind: TokenKind) -> egui::Color32 {
    match kind {
        TokenKind::Keyword => egui::Color32::from_rgb(121, 80, 190),
        TokenKind::Function => egui::Color32::from_rgb(0, 99, 177),
        TokenKind::Type => egui::Color32::from_rgb(0, 122, 110),
        TokenKind::String => egui::Color32::from_rgb(152, 96, 16),
        TokenKind::Number | TokenKind::Constant => egui::Color32::from_rgb(168, 78, 12),
        TokenKind::Comment => egui::Color32::from_rgb(106, 115, 125),
        TokenKind::Property => egui::Color32::from_rgb(0, 102, 168),
        TokenKind::Punct => egui::Color32::from_rgb(80, 88, 100),
        TokenKind::Variable => egui::Color32::from_rgb(36, 41, 46),
    }
}

pub(super) fn paint_find_hits(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    row_rect: egui::Rect,
    hits: &[crate::ui::find::TextHit],
    active: Option<usize>,
    place: (usize, u8),
) {
    let (row, side) = place;
    for (index, hit) in hits.iter().enumerate() {
        if hit.row != row || hit.side != side {
            continue;
        }
        let current = active == Some(index);
        let color = if current {
            egui::Color32::from_rgba_unmultiplied(255, 170, 40, 210)
        } else {
            egui::Color32::from_rgba_unmultiplied(255, 214, 80, 110)
        };
        for rect in find_hit_rects(galley, origin, row_rect, hit.start, hit.end) {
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
}

fn find_hit_rects(
    galley: &egui::Galley,
    origin: egui::Pos2,
    row_rect: egui::Rect,
    start: usize,
    end: usize,
) -> Vec<egui::Rect> {
    if galley.rows.len() > 1 {
        return super::wrap::visual_char_rects(galley, start, end)
            .into_iter()
            .map(|local| local.translate(origin.to_vec2()))
            .collect();
    }
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    let x0 = origin.x + start_pos.min.x;
    let mut x1 = origin.x + end_pos.min.x;
    if x1 < x0 + 2.0 {
        x1 = x0 + 4.0;
    }
    vec![egui::Rect::from_min_max(
        egui::pos2(x0, row_rect.top() + 1.0),
        egui::pos2(x1, row_rect.bottom() - 1.0),
    )]
}

pub(super) fn paint_occurrences(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    text: &str,
    name: &str,
) {
    for range in crate::shell::highlight_ranges_for_node(name, &[text]) {
        paint_token_wash(
            painter,
            galley,
            origin,
            range.start,
            range.end,
            egui::Color32::from_rgba_unmultiplied(255, 196, 64, 110),
            None,
        );
    }
}

/// Wash behind other occurrences. Strong enough to see, still behind a selection.
pub(super) fn quiet_occurrence_color(hyperlink: egui::Color32) -> egui::Color32 {
    let lift = |channel: u8| channel.saturating_add(36);
    egui::Color32::from_rgba_unmultiplied(
        lift(hyperlink.r()),
        lift(hyperlink.g()),
        lift(hyperlink.b()),
        108,
    )
}

/// Outline around one occurrence. The fill alone was too easy to miss.
pub(super) fn occurrence_frame(hyperlink: egui::Color32) -> egui::Stroke {
    egui::Stroke::new(1.25, hyperlink)
}

fn paint_token_wash(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
    color: egui::Color32,
    frame: Option<egui::Stroke>,
) {
    if galley.rows.len() > 1 {
        for local in super::wrap::visual_char_rects(galley, start, end) {
            let rect = local.translate(origin.to_vec2());
            painter.rect_filled(rect, 2.0, color);
            if let Some(frame) = frame {
                painter.rect_stroke(rect, 2.0, frame, egui::StrokeKind::Outside);
            }
        }
        return;
    }
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    let top = origin.y + start_pos.min.y + 1.0;
    let bottom = origin.y + start_pos.max.y - 1.0;
    let bottom = bottom.max(top + 1.0);
    let rect = egui::Rect::from_min_max(
        egui::pos2(origin.x + start_pos.min.x, top),
        egui::pos2(origin.x + end_pos.min.x.max(start_pos.min.x + 4.0), bottom),
    );
    painter.rect_filled(rect, 2.0, color);
    if let Some(frame) = frame {
        painter.rect_stroke(rect, 2.0, frame, egui::StrokeKind::Outside);
    }
}

fn ranges_overlap(left: (usize, usize), right: (usize, usize)) -> bool {
    left.0 < right.1 && right.0 < left.1
}

/// Pinned ranges on this span. A line is marked only when it is that indexed line.
fn pin_ranges(
    index: Option<&SymbolIndex>,
    file: &str,
    marks: &[SymbolMark],
    span: &Span<'_>,
    spans: &[Span<'_>],
) -> Vec<(usize, usize)> {
    let Some(index) = index else {
        return Vec::new();
    };
    indexed_mark_ranges(index, file, marks, span, spans)
}

fn indexed_line(index: &SymbolIndex, file: &str, line: u32, text: &str) -> bool {
    index.line_text(file, line) == Some(text)
}

/// Hover ranges on this span.
///
/// Unscoped marks belong to one source (a file or a standalone row).
/// In a comparison, marks are scoped to a pane and never borrowed by its peer.
fn mark_ranges(
    index: Option<&SymbolIndex>,
    file: &str,
    marks: &[SymbolMark],
    span: &Span<'_>,
    spans: &[Span<'_>],
) -> Vec<(usize, usize)> {
    match index {
        Some(index) => indexed_mark_ranges(index, file, marks, span, spans),
        None => numbered_mark_ranges(marks, span, spans),
    }
}

/// Ranges whose span text is the indexed line, including the other side of a
/// split row that shows that same text.
fn indexed_mark_ranges(
    index: &SymbolIndex,
    file: &str,
    marks: &[SymbolMark],
    span: &Span<'_>,
    spans: &[Span<'_>],
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let line = span.no.or(span.nav_line);
    if line.is_some_and(|line| indexed_line(index, file, line, span.text)) {
        collect_marks(&mut found, marks, line, span.text);
    }
    if !found.is_empty() {
        return found;
    }
    for other in spans {
        if other.text != span.text {
            continue;
        }
        let other_line = other.no.or(other.nav_line);
        if other_line == line {
            continue;
        }
        if other_line.is_some_and(|other_line| indexed_line(index, file, other_line, span.text)) {
            collect_marks(&mut found, marks, other_line, span.text);
        }
    }
    found
}

/// Line-number match, including the other side of a split row with the same text.
fn numbered_mark_ranges(
    marks: &[SymbolMark],
    span: &Span<'_>,
    spans: &[Span<'_>],
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let line = span.no.or(span.nav_line);
    collect_marks(&mut found, marks, line, span.text);
    if !found.is_empty() {
        return found;
    }
    for other in spans {
        if other.text != span.text {
            continue;
        }
        let other_line = other.no.or(other.nav_line);
        if other_line == line {
            continue;
        }
        collect_marks(&mut found, marks, other_line, span.text);
    }
    found
}

fn collect_marks(
    found: &mut Vec<(usize, usize)>,
    marks: &[SymbolMark],
    line: Option<u32>,
    text: &str,
) {
    let Some(line) = line else {
        return;
    };
    let count = text.chars().count();
    for mark in marks {
        if mark.line == line && mark.start < mark.end && mark.end <= count {
            found.push((mark.start, mark.end));
        }
    }
}

fn paint_underline(ui: &egui::Ui, ctx: &SpanContext<'_>, start: usize, end: usize) {
    let painter = ui
        .painter()
        .with_clip_rect(code_clip(ctx.span_rect, ctx.text_left));
    let galley = ctx.galley;
    let origin = ctx.text_pos;
    let color = ui.visuals().hyperlink_color;
    if galley.rows.len() > 1 {
        let stroke = egui::Stroke::new(1.0, color);
        for local in super::wrap::visual_char_rects(galley, start, end) {
            let rect = local.translate(origin.to_vec2());
            let y = rect.bottom() - 1.0;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                stroke,
            );
        }
        return;
    }
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    let y = origin.y + start_pos.max.y - 1.0;
    let x0 = origin.x + start_pos.min.x;
    let x1 = (origin.x + end_pos.min.x).max(x0 + 4.0);
    painter.line_segment(
        [egui::pos2(x0, y), egui::pos2(x1, y)],
        egui::Stroke::new(1.0, color),
    );
}

/// Identifiers, Rust receivers and resolved module keywords.
fn hover_token(
    span: &Span<'_>,
    galley: &egui::Galley,
    local: egui::Vec2,
    index: Option<&SymbolIndex>,
    file: &str,
) -> Option<(String, usize, usize)> {
    let (name, start, end) = ident_at_cursor(span.text, galley, local)?;
    let reserved = rust_keyword(&name);
    if !reserved && !other_keyword(&name) {
        return Some((name, start, end));
    }
    let line = span.nav_line?;
    let byte = column_byte(span.text, start);
    // Rust path keywords also have identifier spans. Require a receiver or resolved path.
    if !is_path_keyword(&name) {
        let rust = std::path::Path::new(file)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"));
        if rust && reserved {
            return None;
        }
        let identifier = match index {
            Some(index) if index.line_text(file, line).is_some() => {
                index.identifier_at(file, line, byte)
            }
            // A partial PR hunk can have highlights without a complete file to index.
            _ => rust && !in_string_or_comment(span.text, span.tokens, start, end),
        };
        return identifier.then_some((name, start, end));
    }
    let index = index?;
    if name == "self" && index.rust_receiver_at(file, line, byte) {
        return Some((name, start, end));
    }
    index
        .resolve_at_byte(&name, file, line, byte)
        .filter(|resolved| resolved.unique)
        .map(|_| (name, start, end))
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
        let Some((name, _, _)) = ident_at_byte(text, byte) else {
            return Vec::new();
        };
        if name != hovered {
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
    // Resolution checks the parsed identifier span at each byte, including module paths.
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

pub(super) fn token_fragments(
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) -> Vec<egui::Rect> {
    if galley.rows.len() > 1 {
        return super::wrap::visual_char_rects(galley, start, end)
            .into_iter()
            .map(|local| local.translate(origin.to_vec2()))
            .collect();
    }
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    vec![egui::Rect::from_min_max(
        origin + start_pos.min.to_vec2(),
        origin + egui::vec2(end_pos.min.x.max(start_pos.min.x + 6.0), start_pos.max.y),
    )]
}

pub(super) fn token_rect(
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) -> egui::Rect {
    token_fragments(galley, origin, start, end)
        .into_iter()
        .next()
        .unwrap_or(egui::Rect::from_min_size(origin, egui::Vec2::ZERO))
}

pub(super) fn paint_edits(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    edits: &crate::diff::Intraline,
    kind: LineKind,
    line: u32,
    shade: crate::ui::appearance::Shade,
) {
    for range in edits.ranges(kind, line) {
        paint_token_wash(
            painter,
            galley,
            origin,
            range.start,
            range.end,
            edit_color(kind, shade),
            None,
        );
    }
}

// Keep each syntax hue legible on both the row and the stronger edit fill.
pub(in crate::ui) fn diff_token_color(
    kind: TokenKind,
    shade: crate::ui::appearance::Shade,
) -> egui::Color32 {
    use crate::ui::appearance::Shade;
    let ink = token_color(kind, shade);
    match (shade, kind) {
        (Shade::Dark, TokenKind::Comment) => egui::Color32::from_rgb(196, 207, 217),
        (Shade::Dark, _) => ink.lerp_to_gamma(egui::Color32::WHITE, 0.25),
        (Shade::Light, TokenKind::Comment) => egui::Color32::from_rgb(69, 77, 89),
        (Shade::Light, _) => ink.lerp_to_gamma(egui::Color32::BLACK, 0.28),
    }
}

pub(in crate::ui) fn edit_color(
    kind: LineKind,
    shade: crate::ui::appearance::Shade,
) -> egui::Color32 {
    use crate::ui::appearance::Shade;
    match (kind, shade) {
        (LineKind::Added, Shade::Light) => egui::Color32::from_rgb(125, 217, 155),
        (LineKind::Removed, Shade::Light) => egui::Color32::from_rgb(255, 174, 170),
        (LineKind::Added, Shade::Dark) => egui::Color32::from_rgb(8, 90, 50),
        (LineKind::Removed, Shade::Dark) => egui::Color32::from_rgb(139, 41, 53),
        _ => egui::Color32::TRANSPARENT,
    }
}

pub(in crate::ui) fn line_colors(
    kind: Option<LineKind>,
    shade: crate::ui::appearance::Shade,
) -> (egui::Color32, egui::Color32) {
    match shade {
        crate::ui::appearance::Shade::Dark => dark_line_colors(kind),
        crate::ui::appearance::Shade::Light => light_line_colors(kind),
    }
}

fn dark_line_colors(kind: Option<LineKind>) -> (egui::Color32, egui::Color32) {
    match kind {
        Some(LineKind::Added) => (
            egui::Color32::from_rgb(13, 45, 32),
            egui::Color32::from_rgb(206, 242, 214),
        ),
        Some(LineKind::Removed) => (
            egui::Color32::from_rgb(59, 23, 31),
            egui::Color32::from_rgb(255, 206, 206),
        ),
        Some(LineKind::HunkHeader) => (
            egui::Color32::from_rgb(32, 40, 56),
            egui::Color32::from_rgb(186, 204, 232),
        ),
        _ => (egui::Color32::TRANSPARENT, egui::Color32::from_gray(220)),
    }
}

fn light_line_colors(kind: Option<LineKind>) -> (egui::Color32, egui::Color32) {
    match kind {
        Some(LineKind::Added) => (
            egui::Color32::from_rgb(234, 251, 239),
            egui::Color32::from_rgb(20, 72, 40),
        ),
        Some(LineKind::Removed) => (
            egui::Color32::from_rgb(255, 242, 241),
            egui::Color32::from_rgb(122, 32, 40),
        ),
        Some(LineKind::HunkHeader) => (
            egui::Color32::from_rgb(226, 236, 252),
            egui::Color32::from_rgb(36, 56, 104),
        ),
        _ => (
            egui::Color32::TRANSPARENT,
            egui::Color32::from_rgb(36, 41, 46),
        ),
    }
}

fn gutter_color(shade: crate::ui::appearance::Shade) -> egui::Color32 {
    match shade {
        crate::ui::appearance::Shade::Dark => egui::Color32::from_gray(145),
        crate::ui::appearance::Shade::Light => egui::Color32::from_gray(108),
    }
}

/// Paints the gutter number only when the whole label fits in the pane.
///
/// The pane clip shears glyphs. While a split pane is closing, "28" cut down
/// to "2" sits in the left margin beside the other pane's number, then pops
/// off when the pane is gone. That pop reads as the frame bouncing back.
pub(super) fn paint_gutter_label(
    painter: &egui::Painter,
    span_rect: egui::Rect,
    gutter_extra: f32,
    span: &Span<'_>,
    font: &egui::FontId,
    color: egui::Color32,
) {
    let label = gutter_label(span.kind, span.no);
    if label.is_empty() {
        return;
    }
    let galley = painter.layout_no_wrap(label, font.clone(), color);
    let origin = egui::pos2(
        span_rect.left() + gutter_extra + super::GUTTER_MARK_X,
        span_rect.top() + 1.0,
    );
    if origin.x + galley.size().x <= span_rect.right() - 2.0 {
        painter.galley(origin, galley, color);
    }
}

pub(super) fn gutter_label(kind: Option<LineKind>, no: Option<u32>) -> String {
    match (kind, no) {
        (Some(LineKind::Added), Some(number)) => format!("+{number:>4}"),
        (Some(LineKind::Removed), Some(number)) => format!("-{number:>4}"),
        (Some(LineKind::HunkHeader), _) => "  @@".to_owned(),
        (_, Some(number)) => format!(" {number:>4}"),
        (Some(LineKind::Added), None) => "+".to_owned(),
        (Some(LineKind::Removed), None) => "-".to_owned(),
        _ => String::new(),
    }
}

fn text_visible(clip: egui::Rect, text: egui::Rect) -> bool {
    clip.intersect(text).is_positive()
}

#[test]
fn collapsed_split_pane_is_not_visible() {
    let text = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120., 20.));
    let clip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(0., 20.));
    assert!(!text_visible(clip, text));
    assert!(text_visible(text, text));
}
