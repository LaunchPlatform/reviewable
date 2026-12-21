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

/// Inset of the review column while split is opening or closing.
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
    let gutter_left = row.origin.x - env.metrics.gutter_w;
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
    rows: f32,
    motion: Motion,
}

#[derive(Default)]
enum Motion {
    #[default]
    Resting,
    Dragging {
        pointer_y: f32,
        rows: f32,
    },
    Snapping {
        started: f64,
        from: f32,
    },
}

impl DeletionPosition {
    fn update(
        &mut self,
        ctx: &egui::Context,
        handle: egui::Id,
        row_h: f32,
        frame: egui::Rect,
    ) -> f32 {
        // Measure from the opening position after fitting the popup on screen.
        let screen = ctx.content_rect();
        let last_top = (screen.bottom() - frame.height()).max(screen.top());
        let top = frame.top().clamp(screen.top(), last_top);
        let min = (screen.top() - top) / row_h;
        let max = (last_top - top) / row_h;
        let nearest = |rows: f32| rows.round().clamp(min.ceil(), max.floor());

        // A re-grab starts at the last painted position, even mid-snap.
        let pointer = super::pointer_frame(ctx);
        if pointer.button.pressed
            && let Some(pos) = pointer.press_origin
            && let Some(response) = ctx.read_response(handle)
            && response.rect.contains(pos)
            && ctx.layer_id_at(pos) == Some(response.layer_id)
        {
            self.motion = Motion::Dragging {
                pointer_y: pos.y,
                rows: self.rows,
            };
        }
        let now = ctx.input(|i| i.time);
        match self.motion {
            Motion::Resting => self.rows = nearest(self.rows),
            Motion::Dragging { pointer_y, rows } => {
                if let Some(pos) = pointer.pos {
                    self.rows = (rows + (pos.y - pointer_y) / row_h).clamp(min, max);
                }
                if !pointer.button.down {
                    self.motion = Motion::Snapping {
                        started: now,
                        from: self.rows,
                    };
                    ctx.request_repaint();
                }
            }
            Motion::Snapping { started, from } => {
                let t = crate::ui::kit::narrow_f32(((now - started) / 0.14).clamp(0.0, 1.0));
                let target = nearest(from);
                if t >= 1.0 || (target - from).abs() < f32::EPSILON {
                    self.rows = target;
                    self.motion = Motion::Resting;
                } else {
                    self.rows = target + (from - target) * (1.0 - t).powi(3);
                    ctx.request_repaint();
                }
            }
        }
        self.rows = self.rows.clamp(min, max);
        top + self.rows * row_h - frame.top()
    }
}

fn paint_handle(
    ui: &mut egui::Ui,
    id: egui::Id,
    mut rect: egui::Rect,
    paint: &DeletionPaint,
    motion: &Motion,
) {
    rect.set_width(HANDLE_WIDTH.into());
    let response = ui
        .interact(rect, id, egui::Sense::drag())
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
        .on_hover_text("Drag to move deleted lines up or down");
    let color = if matches!(motion, Motion::Dragging { .. }) {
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

/// The floating frame of deleted lines. Its id is salted from `ui`, the diff that owns the mark.
pub(super) fn show_deletion_frame(
    ui: &egui::Ui,
    anchor: &crate::ui::DeletionGeom,
    mark: &DeletionMark,
    tab_id: u64,
    file: &str,
    old_side: Option<&Highlighted>,
    code: &mut super::CodeState,
) -> (egui::Rect, Option<IdentHit>) {
    let ctx = ui.ctx();
    let screen = ctx.viewport_rect();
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
    let room_below = screen.bottom() - anchor.rect.bottom();
    let (mut pos, pivot) = if room_below > 80.0 {
        (
            egui::pos2(left, anchor.rect.bottom() + 2.0),
            egui::Align2::LEFT_TOP,
        )
    } else {
        (
            egui::pos2(left, anchor.rect.top() - 2.0),
            egui::Align2::LEFT_BOTTOM,
        )
    };
    let id = ui.make_persistent_id(("unified-deletion-frame", tab_id, anchor.index));
    let handle = id.with("handle");
    if let Some(size) = egui::AreaState::load(ctx, id).and_then(|area| area.size) {
        let bounds = pivot.anchor_size(pos, size);
        pos.y += code
            .deletion_position
            .update(ctx, handle, metrics.row_h, bounds);
    }
    let mut picked = None;
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .pivot(pivot)
        .movable(false)
        .interactable(true)
        .constrain(true)
        .show(ctx, |ui| {
            let popup = frame.show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::both()
                    .min_scrolled_width(1.0)
                    .max_height(240.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut rows = DeletedRows {
                            metrics: &metrics,
                            visible: Vec::new(),
                            old_side,
                            color: paint.frame_text,
                            inset,
                        };
                        for (row, line) in mark.lines.iter().enumerate() {
                            let response = rows.layout(ui, row, line);
                            if response.clicked() {
                                picked = deleted_hit(file, line, response.rect);
                            }
                            if let Some(sel) = code.deletion_selection
                                && sel.anchor != sel.head
                                && (response.secondary_clicked() || response.context_menu_opened())
                            {
                                response.context_menu(|ui| {
                                    if ui.button("Copy").clicked() {
                                        copy_deleted(ui.ctx(), mark, sel);
                                        ui.close();
                                    }
                                });
                            }
                        }
                        rows.select(ui, &mut code.deletion_selection);
                        rows.paint(ui, mark, code.deletion_selection);
                    });
            });
            paint_handle(
                ui,
                handle,
                popup.response.rect,
                &paint,
                &code.deletion_position.motion,
            );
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
    let name = crate::ui::explain::deleted_line_query(&line.text)?;
    let byte = line.text.find(&name);
    let start = byte.map_or(0, |byte| line.text[..byte].chars().count());
    Some(IdentHit {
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
        explain: crate::ui::explain::explain_pane_for_span(
            crate::diff::DiffLayout::Unified,
            0,
            Some(LineKind::Removed),
        ),
        removed_line: Some(line.text.clone()),
    })
}

fn copy_deleted(ctx: &egui::Context, mark: &DeletionMark, sel: CodeSelection) {
    let lines: Vec<_> = mark.lines.iter().map(|line| line.text.as_str()).collect();
    ctx.copy_text(selection::range_text(&lines, sel.anchor, sel.head));
}

struct DeletedRows<'a> {
    visible: Vec<RowGeom>,
    old_side: Option<&'a Highlighted>,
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
            tokens: super::line_tokens(self.old_side, line.old_no),
        };
        let galley = ui.painter().layout_job(super::row::code_job(
            span.text,
            span.tokens,
            color,
            super::wrap::CodeWrap::Scroll,
            &metrics.font,
            crate::ui::appearance::Shade::current(ui),
        ));
        let text_x = self.inset + metrics.gutter_w;
        let width = ui.available_width().max(text_x + galley.size().x);
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(width, metrics.row_h),
            egui::Sense::click_and_drag(),
        );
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
        let origin = rect.min + egui::vec2(text_x, 1.0);
        super::row::paint_gutter_label(ui.painter(), rect, self.inset, &span, &metrics.font, color);
        self.visible.push(RowGeom {
            id: response.id,
            row,
            side: 0,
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
            let hit = crate::ui::LocHit { loc, side: 0 };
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

    fn paint(&self, ui: &egui::Ui, mark: &DeletionMark, selection: Option<CodeSelection>) {
        for geom in &self.visible {
            selection::paint_text_selection(
                ui.painter(),
                &selection::SelPaint {
                    galley: &geom.galley,
                    origin: geom.origin,
                    row_rect: geom.rect,
                    text: &mark.lines[geom.row].text,
                    row: geom.row,
                    side: 0,
                    selection,
                    focused: false,
                },
                crate::ui::appearance::Shade::current(ui),
            );
            ui.painter()
                .galley(geom.origin, std::sync::Arc::clone(&geom.galley), self.color);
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
