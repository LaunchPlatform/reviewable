//! Painting one code row: gutter, colors, find hits, and underlines.

use super::CODE_SIZE;
use super::GUTTER_W;
use super::PaintEnv;
use super::ROW_H;
use super::SPLIT_GAP;
use super::Span;
use super::document::note_line_band;
use super::idents::column_byte;
use super::idents::ident_at_byte;
use super::idents::ident_at_cursor;
use super::idents::in_string_or_comment;
use super::idents::path_keyword_at_byte;
use super::idents::path_keyword_at_cursor;
use super::idents::path_keywords;
use super::idents::scan_idents;
use super::pointer::PointerClaim;
use super::pointer::PointerIntent;
use super::pointer::hover_code_cursor;
use super::pointer::pointer_intent;
use super::pointer::pointer_reaches_code;
use super::pointer::pointer_wants_jump;
use super::pointer::press_started_in_code;
use super::pointer::response_owns_pointer;
use super::selection::SelPaint;
use super::selection::apply_press;
use super::selection::char_at;
use super::selection::paint_text_selection;
use super::selection::selection_nonempty;
use super::selection::word_selection;
use super::split_left_width;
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
        let link = ui.visuals().hyperlink_color;
        let quiet = quiet_occurrence_color(link);
        let frame = occurrence_frame(link);
        let mut covered = Vec::new();
        for wash in env.pin_washes {
            for (start, end) in pin_ranges(env.index, file, &wash.marks, span, spans) {
                if in_string_or_comment(span.text, span.tokens, start, end) {
                    continue;
                }
                covered.push((start, end));
                paint_token_wash(
                    &painter,
                    &galley,
                    text_pos,
                    start,
                    end,
                    wash.color.fill(),
                    Some(wash.color.frame()),
                );
            }
        }
        for (start, end) in mark_ranges(env.symbol_marks, span, spans) {
            if in_string_or_comment(span.text, span.tokens, start, end) {
                continue;
            }
            if covered
                .iter()
                .any(|range| ranges_overlap(*range, (start, end)))
            {
                continue;
            }
            paint_token_wash(&painter, &galley, text_pos, start, end, quiet, Some(frame));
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
            && let Some((name, start, end)) = jump_token(
                span.text,
                &galley,
                pos - text_pos,
                env.index,
                file,
                span.nav_line,
            )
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
            && let Some((name, start, end)) = jump_token(
                span.text,
                &galley,
                pos - text_pos,
                env.index,
                file,
                span.nav_line,
            )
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
            let explain = crate::ui::explain::explain_pane_for_span(split, side, span.kind);
            if response.secondary_clicked() {
                env.code.menu_ident = Some(MenuIdent {
                    name: name.clone(),
                    file: file.to_owned(),
                    line: span.nav_line,
                    column,
                    role,
                    explain,
                    removed_line: (span.kind == Some(LineKind::Removed))
                        .then(|| span.text.to_owned()),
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
                removed_line: (span.kind == Some(LineKind::Removed)).then(|| span.text.to_owned()),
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
            let mut showed_colors = false;
            if let Some(ident) = env.code.menu_ident.clone() {
                if menu_offers_call_path(env.index, &ident)
                    && ui.button("Call path to here").clicked()
                {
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
                        name: ident.name.clone(),
                        file: ident.file.clone(),
                        line: ident.line,
                        column: ident.column,
                        new_tab: true,
                        role: ident.role,
                        explain: ident.explain,
                    });
                    ui.close();
                }
                if let Some(address) = menu_pin_address(env.index, &ident) {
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
                if ui.button("Clear highlights").clicked() {
                    env.code.menu_pick = Some(MenuPick::ClearPins);
                    ui.close();
                }
            }
        });
    }
    hit
}

/// The symbol under the pointer, when that name resolves to one address.
fn menu_pin_address(index: Option<&SymbolIndex>, ident: &MenuIdent) -> Option<String> {
    let index = index?;
    let line = ident.line?;
    let column = ident.column?;
    index.symbol_address(&ident.file, line, column, &ident.name)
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

/// One row: "Keep highlight", the colors, and a clear icon at the right edge.
pub(super) fn paint_pin_row(ui: &mut egui::Ui, current: Option<PinColor>) -> Option<PinRowChoice> {
    ui.set_min_width(pin_row_width(ui));
    let mut choice = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label("Keep highlight");
        for color in PinColor::ALL {
            if color_label(ui, color, current == Some(color)).clicked() {
                choice = Some(PinRowChoice::Color(color));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if current.is_some() && clear_icon(ui, true).clicked() {
                choice = Some(PinRowChoice::Clear);
            } else if current.is_none() {
                let _ = clear_icon(ui, false);
            }
        });
    });
    choice
}

fn pin_row_width(ui: &egui::Ui) -> f32 {
    let label_font = egui::TextStyle::Body.resolve(ui.style());
    let label = ui.painter().layout_no_wrap(
        "Keep highlight".to_owned(),
        label_font,
        egui::Color32::WHITE,
    );
    let chip_font = egui::FontId::proportional(12.0);
    let gap = 4.0;
    let mut width = label.size().x + gap;
    for color in PinColor::ALL {
        let text =
            ui.painter()
                .layout_no_wrap(color.name().to_owned(), chip_font.clone(), color.ink());
        width += text.size().x + 12.0 + gap;
    }
    width + 18.0 + 8.0
}

fn color_label(ui: &mut egui::Ui, color: PinColor, selected: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        color.name().to_owned(),
        egui::FontId::proportional(12.0),
        color.ink(),
    );
    let pad = egui::vec2(6.0, 3.0);
    let (rect, response) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, color.solid());
        if selected {
            painter.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(2.0, egui::Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }
        painter.galley(rect.min + pad, galley, color.ink());
    }
    response
}

fn clear_icon(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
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
fn menu_offers_call_path(index: Option<&SymbolIndex>, ident: &MenuIdent) -> bool {
    let Some(index) = index else {
        return false;
    };
    if let Some(text) = &ident.removed_line {
        // The menu has this line, not the rest of the diff. A definition on
        // the line, or a function the index still knows, is enough.
        return super::super::explain::removed_line_offers_toolbar(
            index,
            &ident.file,
            &ident.name,
            text,
            &[],
        );
    }
    index.shows_toolbar(
        &ident.name,
        &ident.file,
        ident.line,
        ident.column,
        ident.role,
    )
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

fn indexed_line(index: &SymbolIndex, file: &str, line: u32, text: &str) -> bool {
    index.line_text(file, line) == Some(text)
}

/// Char ranges on this span. The other side of a split row is included when
/// it shows the same text.
fn mark_ranges(marks: &[SymbolMark], span: &Span<'_>, spans: &[Span<'_>]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    collect_marks(&mut found, marks, span.no.or(span.nav_line), span.text);
    if !found.is_empty() {
        return found;
    }
    for other in spans {
        if other.text != span.text {
            continue;
        }
        let other_line = other.no.or(other.nav_line);
        if other_line == span.no.or(span.nav_line) {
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

/// An identifier, or `crate` / `self` / `super` when that keyword is a module path.
fn jump_token(
    text: &str,
    galley: &egui::Galley,
    local: egui::Vec2,
    index: Option<&SymbolIndex>,
    file: &str,
    line: Option<u32>,
) -> Option<(String, usize, usize)> {
    if let Some(ident) = ident_at_cursor(text, galley, local) {
        return Some(ident);
    }
    let (name, start, end) = path_keyword_at_cursor(text, galley, local)?;
    let line = line?;
    let byte = column_byte(text, start);
    index?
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
        let Some((name, start, end)) =
            ident_at_byte(text, byte).or_else(|| path_keyword_at_byte(text, byte))
        else {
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
    let mut names = scan_idents(text, tokens);
    for (name, start, end) in path_keywords(text) {
        if !in_string_or_comment(text, tokens, start, end) {
            names.push((name, start, end));
        }
    }
    for (name, start, end) in names {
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
