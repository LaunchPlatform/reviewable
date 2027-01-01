//! Deletion marks in the unified gutter and the floating frame they open.

use super::PaintEnv;
use super::selection;
use crate::diff::DeletedLine;
use crate::diff::DeletionClick;
use crate::diff::DeletionMark;
use crate::diff::LineKind;
use crate::diff::UnifiedModel;
use crate::highlight::Highlighted;
use crate::symbols::NameRole;
use crate::ui::CodeSelection;
use crate::ui::IdentHit;
use crate::ui::RowGeom;
use crate::ui::kit;

/// Inset of the After pane while split is opening or closing.
///
/// `reveal` is `None` for unified, which keeps the deletion gutter. A split
/// passes how far the left pane has opened: `0.0` is still one column and
/// `1.0` is the resting split, where the inset is gone so the panes line up.
/// Dropping the inset on the first split frame slides the column to the left
/// edge, and the opening pane then pushes it back.
pub(super) fn review_gutter_inset(full: f32, reveal: Option<f32>) -> f32 {
    if !full.is_finite() || full <= 0.0 {
        return 0.0;
    }
    let Some(reveal) = reveal else {
        return full;
    };
    let reveal = if reveal.is_finite() {
        reveal.clamp(0.0, 1.0)
    } else {
        0.0
    };
    full * (1.0 - reveal)
}

pub(super) fn deletion_gutter_extra(ui: &egui::Ui, model: &UnifiedModel) -> f32 {
    let slots = model.max_row_marks;
    if slots == 0 || model.max_deleted_run == 0 {
        return 0.0;
    }
    let chip = deletion_chip_width(
        ui,
        &crate::diff::deletion_mark_label(model.max_deleted_run),
        deletion_paint(ui).chip_text,
    );
    let gaps = 2.0 * crate::count_f32(slots.saturating_sub(1));
    chip * crate::count_f32(slots) + gaps + 4.0
}

fn active_metrics(ui: &egui::Ui) -> crate::ui::appearance::CodeMetrics {
    crate::ui::appearance::code_metrics(ui.ctx())
}

fn deletion_chip_width(ui: &egui::Ui, label: &str, color: egui::Color32) -> f32 {
    mark_galley(ui, label, color).rect.width() + 8.0
}

fn mark_galley(ui: &egui::Ui, text: &str, color: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.append(
        text,
        0.0,
        egui::TextFormat::simple(active_metrics(ui).font, color),
    );
    ui.painter().layout_job(job)
}

struct DeletionPaint {
    chip_open: egui::Color32,
    chip_idle: egui::Color32,
    chip_text: egui::Color32,
    frame_fill: egui::Color32,
    frame_stroke: egui::Color32,
    frame_text: egui::Color32,
}

fn deletion_paint(ui: &egui::Ui) -> DeletionPaint {
    match crate::ui::appearance::Shade::current(ui) {
        crate::ui::appearance::Shade::Dark => DeletionPaint {
            chip_open: egui::Color32::from_rgb(128, 46, 54),
            chip_idle: egui::Color32::from_rgb(92, 34, 40),
            chip_text: egui::Color32::from_rgb(255, 206, 206),
            frame_fill: egui::Color32::from_rgb(48, 20, 24),
            frame_stroke: egui::Color32::from_rgb(168, 84, 90),
            frame_text: egui::Color32::from_rgb(255, 214, 214),
        },
        crate::ui::appearance::Shade::Light => DeletionPaint {
            chip_open: egui::Color32::from_rgb(186, 48, 58),
            chip_idle: egui::Color32::from_rgb(168, 56, 64),
            chip_text: egui::Color32::WHITE,
            frame_fill: egui::Color32::from_rgb(255, 242, 242),
            frame_stroke: egui::Color32::from_rgb(196, 120, 124),
            frame_text: egui::Color32::from_rgb(110, 28, 36),
        },
    }
}

pub(super) fn paint_deletion_marks(
    ui: &mut egui::Ui,
    env: &mut PaintEnv<'_>,
    row_marks: &[usize],
    marks: &[DeletionMark],
) {
    if row_marks.is_empty() {
        return;
    }
    let Some(row) = env.code.geoms.last() else {
        return;
    };
    let row_rect = row.rect;
    // All chips on this row share the same gutter, regardless of chip width.
    let gutter_left = row.text_left - env.metrics.gutter_w;
    let paint = deletion_paint(ui);
    let mut x = row_rect.left() + 2.0;
    for &index in row_marks {
        let Some(mark) = marks.get(index) else {
            continue;
        };
        let label = crate::diff::deletion_mark_label(mark.lines.len());
        let galley = mark_galley(ui, &label, paint.chip_text);
        let width = galley.rect.width() + 8.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, row_rect.top() + 1.0),
            egui::vec2(width, active_metrics(ui).row_h - 2.0),
        );
        let id = ui.make_persistent_id(("unified-deletion-mark", index));
        let open = *env.open_deletion == Some(index);
        if open && !env.wrap.is_wrap() {
            ui.set_min_width(ui.clip_rect().width() + env.code.deletion_position.popup_overflow);
        }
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
            paint.chip_open
        } else {
            paint.chip_idle
        };
        ui.painter().rect_filled(rect, 4.0, bg);
        ui.painter().galley(
            egui::pos2(rect.left() + 4.0, rect.top() + 1.0),
            galley,
            paint.chip_text,
        );
        env.code.deletion_marks.push(crate::ui::DeletionGeom {
            gutter_left,
            id: response.id,
            index,
            rect,
        });
        x += width + 2.0;
    }
}

#[derive(Default)]
pub(in crate::ui) struct DeletionPosition {
    // Both edges in code rows, relative to the initial top of the popup.
    rows: Option<egui::Rangef>,
    motion: Motion,
    // Wrapped lines have no corresponding horizontal position.
    pub(super) painted_x: Option<f32>,
    popup_overflow: f32,
    pub(super) pending_x: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Grip {
    Move,
    Top,
    Bottom,
}

#[derive(Default)]
enum Motion {
    #[default]
    Resting,
    Dragging {
        grip: Grip,
        pointer_y: f32,
        rows: egui::Rangef,
    },
    Snapping {
        grip: Grip,
        started: f64,
        from: egui::Rangef,
    },
}

struct RowBounds {
    min: f32,
    max: f32,
    count: f32,
}

impl RowBounds {
    fn nearest(&self, rows: egui::Rangef, grip: Grip) -> egui::Rangef {
        let whole_rows = Self {
            min: self.min.ceil(),
            max: self.max.floor(),
            count: self.count,
        };
        let height = rows.span().round();
        // A top-edge drag keeps the bottom fixed, even at half-row ties.
        let top = if grip == Grip::Top {
            rows.max.round() - height
        } else {
            rows.min.round()
        };
        whole_rows.fit(egui::Rangef::new(top, top + height))
    }

    fn fit(&self, rows: egui::Rangef) -> egui::Rangef {
        let height = rows.span().clamp(1.0, self.count.min(self.max - self.min));
        let top = rows.min.clamp(self.min, (self.max - height).max(self.min));
        egui::Rangef::new(top, top + height)
    }

    fn drag(&self, grip: Grip, rows: egui::Rangef, delta: f32) -> egui::Rangef {
        let mut next = self.fit(rows);
        match grip {
            Grip::Move => {
                next.min += delta;
                next.max += delta;
            }
            Grip::Top => {
                next.min = (next.min + delta).clamp(
                    self.min.max(next.max - self.count),
                    (next.max - 1.0).max(self.min),
                );
            }
            Grip::Bottom => {
                next.max = (next.max + delta).clamp(
                    next.min + 1.0,
                    self.max.min(next.min + self.count).max(next.min + 1.0),
                );
            }
        }
        self.fit(next)
    }
}

impl DeletionPosition {
    fn layout(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        metrics: &crate::ui::appearance::CodeMetrics,
        anchor: egui::Rect,
        margin_y: f32,
        line_count: usize,
    ) -> (f32, f32) {
        let screen = ctx.content_rect();
        let row_h = metrics.row_h;
        let available = ((screen.height() - margin_y) / row_h).max(1.0);
        let count = crate::count_f32(line_count).max(1.0);
        let initial = f32::from(metrics.deleted_lines_popup_height)
            .min(count)
            .min(available.floor());
        let height = initial * row_h + margin_y;
        let top = if screen.bottom() - anchor.bottom() > 80.0 {
            anchor.bottom() + 2.0
        } else {
            anchor.top() - 2.0 - height
        }
        .clamp(screen.top(), (screen.bottom() - height).max(screen.top()));
        let min = (screen.top() - top) / row_h;
        let bounds = RowBounds {
            min,
            max: (min + available).max(initial),
            count,
        };
        let rows = self.update(ctx, id, row_h, &bounds, initial);
        (top + rows.min * row_h, rows.span() * row_h)
    }

    fn active(&self) -> Option<Grip> {
        match self.motion {
            Motion::Dragging { grip, .. } => Some(grip),
            _ => None,
        }
    }

    fn update(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        row_h: f32,
        bounds: &RowBounds,
        initial: f32,
    ) -> egui::Rangef {
        let mut rows = self.rows.unwrap_or(egui::Rangef::new(0.0, initial));
        let pointer = super::pointer_frame(ctx);
        if pointer.button.pressed
            && let Some(pos) = pointer.press_origin
        {
            for grip in [Grip::Move, Grip::Top, Grip::Bottom] {
                if let Some(response) = ctx.read_response(id.with(grip))
                    && response.rect.contains(pos)
                    && ctx.layer_id_at(pos) == Some(response.layer_id)
                {
                    self.motion = Motion::Dragging {
                        grip,
                        pointer_y: pos.y,
                        rows,
                    };
                    break;
                }
            }
        }
        let now = ctx.input(|i| i.time);
        match self.motion {
            Motion::Resting => rows = bounds.nearest(rows, Grip::Move),
            Motion::Dragging {
                grip,
                pointer_y,
                rows: start,
            } => {
                if let Some(pos) = pointer.pos {
                    rows = bounds.drag(grip, start, (pos.y - pointer_y) / row_h);
                }
                if !pointer.button.down {
                    self.motion = Motion::Snapping {
                        grip,
                        started: now,
                        from: rows,
                    };
                    ctx.request_repaint();
                }
            }
            Motion::Snapping {
                grip,
                started,
                from,
            } => {
                let t = crate::ui::kit::narrow_f32(((now - started) / 0.14).clamp(0.0, 1.0));
                let target = bounds.nearest(from, grip);
                if t >= 1.0 || target == from {
                    rows = target;
                    self.motion = Motion::Resting;
                } else {
                    let remaining = (1.0 - t).powi(3);
                    rows.min = egui::lerp(target.min..=from.min, remaining);
                    rows.max = egui::lerp(target.max..=from.max, remaining);
                    ctx.request_repaint();
                }
            }
        }
        rows = bounds.fit(rows);
        self.rows = Some(rows);
        rows
    }
}

fn paint_resize_grips(
    ui: &mut egui::Ui,
    id: egui::Id,
    rect: egui::Rect,
    paint: &DeletionPaint,
    active: Option<Grip>,
) {
    for (grip, y) in [
        (Grip::Top, rect.top() + 3.5),
        (Grip::Bottom, rect.bottom() - 3.5),
    ] {
        let region = egui::Rect::from_min_max(
            egui::pos2(rect.left() + f32::from(HANDLE_WIDTH), y - 3.5),
            egui::pos2(rect.right(), y + 3.5),
        );
        let response = ui
            .interact(region, id.with(grip), egui::Sense::drag())
            .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
            .on_hover_text("Drag to resize deleted lines");
        let (width, color): (f32, _) = if active == Some(grip) {
            (64.0, paint.frame_text)
        } else if response.hovered() {
            (48.0, paint.frame_text)
        } else {
            (36.0, paint.frame_stroke)
        };
        let bar = egui::Rect::from_center_size(
            region.center(),
            egui::vec2(width.min(region.width()), 3.0),
        );
        ui.painter().rect_filled(bar, 1.5, color);
    }
}

fn paint_handle(
    ui: &mut egui::Ui,
    id: egui::Id,
    mut rect: egui::Rect,
    paint: &DeletionPaint,
    active: Option<Grip>,
) {
    rect.set_width(HANDLE_WIDTH.into());
    let response = ui
        .interact(rect, id, egui::Sense::drag())
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
        .on_hover_text("Drag to move deleted lines up or down");
    let color = if active == Some(Grip::Move) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        ui.painter()
            .rect_filled(rect.shrink(1.0), 4.0, paint.chip_open);
        paint.chip_text
    } else if response.hovered() {
        paint.frame_text
    } else {
        paint.frame_stroke
    };
    for x in [-2.0, 2.0] {
        for y in [-5.0, 0.0, 5.0] {
            ui.painter()
                .circle_filled(rect.center() + egui::vec2(x, y), 1.5, color);
        }
    }
}

const HANDLE_WIDTH: i8 = 16;

#[derive(Clone, Copy, Default)]
pub(super) struct DeletedHighlights<'a> {
    pub(super) before_highlights: Option<&'a Highlighted>,
    pub(super) edits: Option<&'a crate::diff::Intraline>,
}

/// The floating frame of deleted lines. Its id is salted from `ui`, the diff that owns the mark.
pub(super) fn show_deletion_frame(
    ui: &egui::Ui,
    anchor: &crate::ui::DeletionGeom,
    mark: &DeletionMark,
    tab_id: u64,
    file: &str,
    highlights: DeletedHighlights<'_>,
    code: &mut super::CodeState,
) -> (egui::Rect, Option<IdentHit>) {
    let ctx = ui.ctx();
    let metrics = active_metrics(ui);
    let paint = deletion_paint(ui);
    let mut frame = egui::Frame::popup(ui.style());
    frame.fill = paint.frame_fill;
    frame.stroke = egui::Stroke::new(1.0, paint.frame_stroke);
    frame.inner_margin.left += HANDLE_WIDTH;
    let margin = frame.total_margin();
    let pane = code.viewport.unwrap_or_else(|| ui.max_rect());
    let left = pane.left();
    let width = (pane.width() - margin.sum().x).max(1.0);
    let inset = anchor.gutter_left - left - margin.left;
    let id = ui.make_persistent_id(("unified-deletion-frame", tab_id, anchor.index));
    let (top, height) = code.deletion_position.layout(
        ctx,
        id,
        &metrics,
        anchor.rect,
        margin.sum().y,
        mark.lines.len(),
    );
    let pos = egui::pos2(left, top);
    let active = code.deletion_position.active();
    let mut picked = None;
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .movable(false)
        .interactable(true)
        .constrain(false)
        .show(ctx, |ui| {
            let popup = frame.show(ui, |ui| {
                ui.set_width(width);
                // The area's previous size must not cap a growing scroll viewport.
                ui.set_height(height);
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut area = egui::ScrollArea::both();
                let shared_x = code.deletion_position.painted_x;
                if let Some(x) = shared_x {
                    area = area.horizontal_scroll_offset(x);
                }
                let output = area
                    .min_scrolled_width(1.0)
                    .min_scrolled_height(1.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut rows = DeletedRows {
                            metrics: &metrics,
                            visible: Vec::new(),
                            before_highlights: highlights.before_highlights,
                            color: paint.frame_text,
                            inset,
                        };
                        for (row, line) in mark.lines.iter().enumerate() {
                            let response = rows.layout(ui, row, line);
                            if response.clicked() {
                                picked = deleted_hit(file, line, response.rect);
                            }
                            if response.secondary_clicked() || response.context_menu_opened() {
                                response.context_menu(|ui| {
                                    code.asked_deleted =
                                        deleted_menu(ui, mark, row, code.deletion_selection);
                                });
                            }
                        }
                        rows.select(ui, &mut code.deletion_selection);
                        rows.paint(ui, mark, code.deletion_selection, highlights.edits);
                        // Share the larger travel distance, accounting for the
                        // floating frame's own margins and scrollbar.
                        let natural = ui.min_size().x;
                        if shared_x.is_some() {
                            let widest = code
                                .geoms
                                .iter()
                                .map(|g| g.rect.width())
                                .fold(pane.width(), f32::max);
                            ui.set_min_width(ui.clip_rect().width() + (widest - pane.width()));
                        }
                        natural
                    });
                if let Some(x) = shared_x {
                    let position = &mut code.deletion_position;
                    let overflow = (output.inner - output.inner_rect.width()).max(0.);
                    if (overflow - position.popup_overflow).abs() > 0.01 {
                        position.popup_overflow = overflow;
                        ctx.request_repaint();
                    }
                    let next = output.state.unclamped_offset().x;
                    // The popup also springs back during a diff overscroll.
                    // Only its own gesture should drive the document.
                    if (next - x).abs() > 0.01
                        && (ui.ui_contains_pointer()
                            || ctx
                                .dragged_id()
                                .and_then(|id| ctx.read_response(id))
                                .is_some_and(|drag| drag.layer_id == ui.layer_id()))
                    {
                        position.pending_x = Some(next);
                        ctx.request_repaint();
                    }
                }
            });
            paint_handle(ui, id.with(Grip::Move), popup.response.rect, &paint, active);
            if mark.lines.len() > 1 {
                paint_resize_grips(ui, id, popup.response.rect, &paint, active);
            }
        });
    if let Some(sel) = &mut code.deletion_selection {
        code.selection = None;
        if !ctx.input(|i| i.pointer.primary_down()) {
            sel.dragging = false;
        }
        if sel.anchor != sel.head
            && !ctx.text_edit_focused()
            && ctx.input(|i| i.events.contains(&egui::Event::Copy))
        {
            copy_deleted(ctx, mark, *sel);
        }
    }
    (shown.response.rect, picked)
}

fn deleted_hit(file: &str, line: &DeletedLine, token: egui::Rect) -> Option<IdentHit> {
    let name = crate::ui::inspection::deleted_line_query(&line.text)?;
    let byte = line.text.find(&name);
    let start = byte.map_or(0, |byte| line.text[..byte].chars().count());
    Some(IdentHit {
        // This click selects a row, not a hovered occurrence.
        can_show_type: false,
        explain: None,
        name: name.clone(),
        file: file.to_owned(),
        line: line.old_no,
        column: byte.and_then(|byte| u32::try_from(byte).ok()),
        start,
        end: start + name.chars().count(),
        side: 0,
        token,
        role: NameRole::Value,
        definition: crate::shell::LocalDefinition::Missing,
        jump: false,
        new_tab: false,
        inspection_source: crate::ui::inspection::inspection_source_for_span(
            crate::ui::CodePane::Single,
            Some(LineKind::Removed),
        ),
        removed_line: Some(line.text.clone()),
    })
}

fn deleted_menu(
    ui: &mut egui::Ui,
    mark: &DeletionMark,
    row: usize,
    selection: Option<CodeSelection>,
) -> Option<(u32, u32)> {
    let selected = selection.filter(|s| s.anchor != s.head);
    if let Some(sel) = selected
        && kit::menu_button(ui, "copy", "Copy").clicked()
    {
        copy_deleted(ui.ctx(), mark, sel);
        ui.close();
    }
    let (first, last) = selected.map_or((row, row), |s| {
        (s.anchor.row.min(s.head.row), s.anchor.row.max(s.head.row))
    });
    if let Some(sel) = selected
        && let Some(action) = crate::ui::ai::quotes::actions(ui)
    {
        let lines = mark
            .lines
            .get(first)
            .and_then(|l| l.old_no)
            .zip(mark.lines.get(last).and_then(|l| l.old_no))
            .map(|(start, end)| (true, start, end));
        crate::ui::ai::quotes::code(ui.ctx(), deleted_text(mark, sel), action, lines);
    }
    if let Some(start) = mark.lines.get(first).and_then(|l| l.old_no)
        && let Some(end) = mark.lines.get(last).and_then(|l| l.old_no)
        && ui
            .add(kit::button(kit::AnnotationKind::Ai.marker(ui, "Ask AI")))
            .clicked()
    {
        ui.close();
        return Some((start, end));
    }
    None
}

fn copy_deleted(ctx: &egui::Context, mark: &DeletionMark, sel: CodeSelection) {
    ctx.copy_text(deleted_text(mark, sel));
}

fn deleted_text(mark: &DeletionMark, sel: CodeSelection) -> String {
    let lines: Vec<_> = mark.lines.iter().map(|line| line.text.as_str()).collect();
    selection::range_text(&lines, sel.anchor, sel.head)
}

struct DeletedRows<'a> {
    visible: Vec<RowGeom>,
    before_highlights: Option<&'a Highlighted>,
    metrics: &'a crate::ui::appearance::CodeMetrics,
    color: egui::Color32,
    inset: f32,
}

impl DeletedRows<'_> {
    fn layout(&mut self, ui: &mut egui::Ui, row: usize, line: &DeletedLine) -> egui::Response {
        let metrics = self.metrics;
        let color = self.color;
        let span = super::Span {
            kind: Some(LineKind::Removed),
            no: line.old_no,
            text: &line.text,
            nav_line: None,
            tokens: super::line_tokens(self.before_highlights, line.old_no),
        };
        let galley = ui.painter().layout_job(super::row::line_job(
            span.kind,
            span.text,
            span.tokens,
            color,
            super::wrap::CodeWrap::Scroll,
            &metrics.font,
            crate::ui::appearance::Shade::current(ui),
        ));
        let text_x = self.inset + metrics.gutter_w;
        let width = ui.available_width().max(text_x + galley.size().x);
        let (rect, response, scroll_x) =
            super::row::allocate_code_row(ui, egui::vec2(width, metrics.row_h));
        let response = response.on_hover_cursor(egui::CursorIcon::Text);
        response.widget_info(|| {
            let label = super::row::gutter_label(span.kind, span.no);
            egui::WidgetInfo::labeled(
                egui::Role::Label,
                ui.is_enabled(),
                format!("{label}  {}", span.text),
            )
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let origin = rect.min + egui::vec2(text_x - scroll_x, 1.0);
        super::row::paint_gutter_label(ui.painter(), rect, self.inset, &span, &metrics.font, color);
        self.visible.push(RowGeom {
            text_left: rect.left() + text_x,
            id: response.id,
            row,
            display_pane: crate::ui::CodePane::Single,
            origin,
            rect,
            galley,
            line_no: line.old_no,
        });
        response
    }

    fn select(&self, ui: &egui::Ui, selection: &mut Option<CodeSelection>) {
        let pointer = super::pointer_frame(ui.ctx());
        // The first frame of a drag may already have crossed several lines.
        // Resolve both endpoints independently, including for upward drags.
        if pointer.button.pressed
            && let Some(start) = pointer.press_origin
            && ui.clip_rect().contains(start)
            && ui.ctx().layer_id_at(start) == Some(ui.layer_id())
            && self.visible.iter().any(|g| g.rect.contains(start))
            && let Some(loc) = selection::loc_on_side(&self.visible, start, 0)
        {
            let hit = crate::ui::LocHit {
                loc,
                display_pane: crate::ui::CodePane::Single,
            };
            selection::apply_press(selection, hit, selection::SelectionExtend::Replace);
            ui.memory_mut(egui::Memory::stop_text_input);
        }
        if let Some(sel) = selection
            && sel.dragging
            && let Some(pos) = pointer.pos
            && let Some(head) = selection::loc_on_side(&self.visible, pos, 0)
        {
            sel.head = head;
            if pointer.button.down && !ui.clip_rect().contains(pos) {
                ui.scroll_to_rect(
                    egui::Rect::from_center_size(pos, egui::Vec2::splat(4.0)),
                    None,
                );
            }
        }
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        mark: &DeletionMark,
        selection: Option<CodeSelection>,
        edits: Option<&crate::diff::Intraline>,
    ) {
        for geom in &self.visible {
            let painter = ui
                .painter()
                .with_clip_rect(super::row::code_clip(geom.rect, geom.text_left));
            if let (Some(edits), Some(no)) = (edits, geom.line_no) {
                super::row::paint_edits(
                    &painter,
                    &geom.galley,
                    geom.origin,
                    edits,
                    LineKind::Removed,
                    no,
                    crate::ui::appearance::Shade::current(ui),
                );
            }
            selection::paint_text_selection(
                &painter,
                &selection::SelPaint {
                    galley: &geom.galley,
                    origin: geom.origin,
                    row_rect: geom.rect,
                    text: &mark.lines[geom.row].text,
                    row: geom.row,
                    display_pane: crate::ui::CodePane::Single,
                    selection,
                    focused: false,
                },
                crate::ui::appearance::Shade::current(ui),
            );
            painter.galley(geom.origin, std::sync::Arc::clone(&geom.galley), self.color);
            super::row::paint_left_fade(
                &painter,
                geom.origin,
                &geom.galley,
                deletion_paint(ui).frame_fill,
            );
        }
    }
}

pub(super) fn deletion_target(
    marks: &[crate::ui::DeletionGeom],
    popup: Option<egui::Rect>,
    open: Option<usize>,
    pos: egui::Pos2,
) -> Option<DeletionClick> {
    // The full-width popup can cover other deletion chips in the same gutter.
    if open.is_some() && popup.is_some_and(|rect| rect.contains(pos)) {
        return Some(DeletionClick::InsideFrame);
    }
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
