//! Hover previews are independent of the gutter drag and the current draft.
use super::{CodeState, DiffMode};
use crate::diff::HunkMark;
use crate::shell::ComposerMode;
use crate::ui::{GutterDrag, RowGeom, kit};
use egui::{Rect, Ui, pos2, vec2};

const BAR_WIDTH: f32 = 184.;

#[derive(Clone, Copy)]
pub(in crate::ui) struct Preview {
    side: u8,
    first: u32,
    last: u32,
    gutter: Rect,
    pub(super) bar: Rect,
}

impl Preview {
    fn at(
        code: &CodeState,
        row: &RowGeom,
        marks: &[HunkMark],
        mode: DiffMode,
        viewport: Rect,
    ) -> Option<Self> {
        let mark = &marks[super::scroll::hunk_near_row(marks, mode, row.row)?];
        let (first, last) = if mode == DiffMode::Split && row.side == 0 {
            mark.removed?
        } else {
            mark.added?
        };
        // Nearest-hunk navigation also covers context and empty-side anchors.
        if !(first..=last).contains(&row.line_no?) {
            return None;
        }
        let gutter = Rect::from_x_y_ranges(row.rect.left()..=row.text_left, row.rect.y_range());
        // Prefer open code space. Use the area to the left of a narrow
        // right pane, or icon buttons when neither side fits both labels.
        let right_space = row.rect.right().min(viewport.right()) - row.text_left;
        let left_space = gutter.left() - viewport.left() - gutter.width();
        let place_left = row.side == 1 && right_space < BAR_WIDTH && left_space > right_space;
        let space = if place_left { left_space } else { right_space };
        let size = if space >= BAR_WIDTH {
            vec2(BAR_WIDTH, 32.)
        } else if space >= 68. {
            vec2(68., 32.)
        } else {
            vec2(34., 60.)
        };
        let left = if space < size.x {
            row.rect.right().min(viewport.right()) - size.x
        } else if place_left {
            gutter.left() - size.x
        } else {
            row.text_left
        };
        // Only visible rows have geometry. Pin a clipped hunk's toolbar below
        // the sticky headers, even if the hunk begins far above the viewport.
        let visible_top = code
            .sticky_rects
            .iter()
            .flatten()
            .filter(|pin| pin.left() < left + size.x && pin.right() > left)
            .fold(viewport.top(), |top, pin| top.max(pin.bottom()));
        let first_row = code
            .geoms
            .iter()
            .find(|r| r.side == row.side && r.line_no == Some(first));
        let above = first_row.map_or(visible_top, |r| r.rect.top() - size.y - 2.);
        let top = if space < size.x && above <= visible_top {
            // With no room above or beside the hunk, keep the drag target clear.
            // Prefer a stable position below the hunk if its end is visible.
            code.geoms
                .iter()
                .find(|r| r.side == row.side && r.line_no == Some(last))
                .filter(|r| r.rect.bottom() + size.y <= viewport.bottom())
                .map_or_else(
                    || {
                        if gutter.top() < visible_top + size.y {
                            gutter.bottom()
                        } else {
                            visible_top
                        }
                    },
                    |r| r.rect.bottom(),
                )
        } else {
            above
        };
        let top = top.min(viewport.bottom() - size.y).max(visible_top);
        Some(Self {
            side: row.side,
            first,
            last,
            gutter,
            bar: Rect::from_min_size(pos2(left, top), size),
        })
    }

    fn paint_range(self, ui: &Ui, rows: &[RowGeom], viewport: Rect, opacity: f32) {
        let color = kit::accent(ui).gamma_multiply(opacity);
        // Full-width hunk headers have no number and cannot define a split pane.
        let pane_rows = rows
            .iter()
            .filter(|r| r.side == self.side && r.line_no.is_some());
        let Some(row) = pane_rows.clone().next() else {
            return;
        };
        let pane = Rect::from_x_y_ranges(row.rect.x_range(), viewport.y_range());
        let painter = ui.painter_at(viewport.intersect(pane));
        let metrics = crate::ui::appearance::code_metrics(ui.ctx());
        // The sign precedes a four-column number. Mirror the bracket when
        // there are fewer than two blank columns between them.
        let cell = ui.fonts_mut(|fonts| fonts.glyph_width(&metrics.font, '0'));
        let (x, tip) = if self.last < 100 {
            let sign = self.gutter.right() - metrics.gutter_w + super::GUTTER_MARK_X;
            (sign + 1.5 * cell, sign + 2.65 * cell)
        } else {
            let right = self.gutter.right().min(row.rect.right());
            (right - 3., right - cell)
        };
        let stroke = (2., color);
        let cap = x.min(tip)..=x.max(tip);
        let mut top = viewport.top();
        let mut bottom = viewport.bottom();
        // Wrapped rows still paint their number on the first visual line.
        let inset = if self.first == self.last {
            3.
        } else {
            metrics.row_h / 2.
        };
        for row in pane_rows {
            if row.line_no == Some(self.first) {
                top = row.rect.top() + inset;
                painter.hline(cap.clone(), top, stroke);
            }
            if row.line_no == Some(self.last) {
                bottom = row.rect.top() + metrics.row_h - inset;
                painter.hline(cap.clone(), bottom, stroke);
            }
        }
        painter.vline(x, top..=bottom, stroke);
    }

    fn toolbar(
        self,
        ui: &mut Ui,
        fade: kit::HoverActions,
        active: kit::Toggle,
    ) -> Option<ComposerMode> {
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("hunk-actions", self.side, self.first))
                .max_rect(self.bar.shrink(4.))
                .layout(if self.bar.height() > self.bar.width() {
                    egui::Layout::top_down(egui::Align::Center)
                } else {
                    egui::Layout::left_to_right(egui::Align::Center)
                }),
        );
        if !active.is_on() {
            bar.disable();
        }
        fade.show(&mut bar, |ui| {
            ui.painter().rect(
                self.bar,
                6.,
                ui.visuals().window_fill(),
                (1., kit::accent(ui).gamma_multiply(0.65)),
                egui::StrokeKind::Inside,
            );
            let button = if self.bar.width() < BAR_WIDTH {
                kit::icon_button
            } else {
                kit::menu_button
            };
            let ask = button(ui, "sparkle", "Ask AI");
            let comment = button(ui, "chat-circle", "Comment");
            if ask.clicked() {
                Some(ComposerMode::Ask)
            } else if comment.clicked() {
                Some(ComposerMode::Review)
            } else {
                None
            }
        })
    }
}

impl CodeState {
    pub(super) fn over_hunk_bar(&self, pos: Option<egui::Pos2>) -> bool {
        self.hunk_preview
            .is_some_and(|p| pos.is_some_and(|pos| p.bar.contains(pos)))
    }

    pub(super) fn show_hunk_actions(&mut self, ui: &mut Ui, marks: &[HunkMark], mode: DiffMode) {
        let Some(viewport) = self.viewport else {
            self.hunk_preview = None;
            return;
        };
        // A drag release leaves the pointer in the gutter. Wait for a new hover
        // before covering the selected code or its composer.
        if self.hunk_preview.is_none()
            && !ui.input(|i| {
                i.events
                    .iter()
                    .any(|event| matches!(event, egui::Event::PointerMoved(_)))
            })
        {
            return;
        }
        let input = super::pointer_frame(ui.ctx());
        let on_bar = self.over_hunk_bar(input.pos);
        if self.frame.scrolled
            || self.divider_drag
            || input.pos.is_some_and(|pos| {
                self.deletion_marks
                    .iter()
                    .any(|mark| mark.rect.contains(pos))
            })
            || egui::Popup::is_any_open(ui.ctx())
            || (!on_bar
                && (input.button.released
                    || input.button.down
                    || input.button.pressed
                    || self.frame.suppress_press))
        {
            self.hunk_preview = None;
            return;
        }
        let hovered = input
            .pos
            .filter(|pos| viewport.contains(*pos) && ui.rect_contains_pointer(viewport))
            .and_then(|pos| {
                if on_bar {
                    return self.hunk_preview;
                }
                if let Some(row) = self
                    .geoms
                    .iter()
                    .find(|r| r.rect.contains(pos) && pos.x < r.text_left)
                    && let Some(preview) = Preview::at(self, row, marks, mode, viewport)
                {
                    return Some(preview);
                }
                // Preserve the target while crossing code diagonally to a button.
                self.hunk_preview
                    .filter(|preview| preview.gutter.union(preview.bar).contains(pos))
            });
        let Some(preview) = hovered.or(self.hunk_preview) else {
            return;
        };
        let region = hovered.map_or(preview.bar, |p| p.gutter.union(p.bar));
        let fade = kit::HoverActions::for_rect(ui, region);
        let opacity = fade.opacity(ui);
        self.hunk_preview = (opacity > 0.).then_some(preview);
        if opacity > 0. {
            preview.paint_range(ui, &self.geoms, viewport, opacity);
            if let Some(mode) = preview.toolbar(ui, fade, hovered.is_some().into()) {
                self.hunk_action = Some((
                    GutterDrag {
                        side: preview.side,
                        anchor: preview.first,
                        head: preview.last,
                    },
                    mode,
                ));
                self.hunk_preview = None;
                ui.ctx().request_repaint();
            }
        }
    }
}

#[test]
fn bracket_tracks_numbered_rows_inside_a_narrow_split() {
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let gutter = Rect::from_min_size(pos2(0., 0.), vec2(super::GUTTER_W, super::ROW_H));
        let preview = Preview {
            side: 0,
            first: 100,
            last: 101,
            gutter,
            bar: Rect::NOTHING,
        };
        // A full-width hunk header precedes two wrapped lines on the left.
        let rows = [
            (None, 0., 900.),
            (Some(100), 72., 48.),
            (Some(101), 144., 48.),
        ]
        .map(|(line, top, width)| {
            let rect = Rect::from_min_size(pos2(0., top), vec2(width, 72.));
            RowGeom {
                id: egui::Id::NULL,
                row: 0,
                side: 0,
                text_left: gutter.right(),
                origin: pos2(gutter.right(), top),
                rect,
                galley: ui.painter().layout_no_wrap(
                    "x".into(),
                    egui::FontId::default(),
                    egui::Color32::WHITE,
                ),
                line_no: line,
            }
        });
        preview.paint_range(ui, &rows, ui.clip_rect(), 1.);
    });
    let caps: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, .. } if (points[0].y - points[1].y).abs() < 0.1 => {
                Some(*points)
            }
            _ => None,
        })
        .collect();
    output.drop_without_applying_deltas();
    assert_eq!(caps.len(), 2);
    for (cap, top) in caps.iter().zip([72., 144.]) {
        assert!(cap[0].y < top + super::ROW_H, "cap below number: {cap:?}");
        assert!(cap[1].x < 48., "cap outside pane: {cap:?}");
    }
}
