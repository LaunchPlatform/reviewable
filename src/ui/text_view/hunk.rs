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
        let (first, last) = if mode == DiffMode::Split && row.display_pane.index() == 0 {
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
        let place_left =
            row.display_pane.index() == 1 && right_space < BAR_WIDTH && left_space > right_space;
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
            .find(|r| r.display_pane == row.display_pane && r.line_no == Some(first));
        let above = first_row.map_or(visible_top, |r| r.rect.top() - size.y - 2.);
        let top = if space < size.x && above <= visible_top {
            // With no room above or beside the hunk, keep the drag target clear.
            // Prefer a stable position below the hunk if its end is visible.
            code.geoms
                .iter()
                .find(|r| r.display_pane == row.display_pane && r.line_no == Some(last))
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
            side: row.display_pane.index(),
            first,
            last,
            gutter,
            bar: Rect::from_min_size(pos2(left, top), size),
        })
    }

    fn paint_range(self, ui: &Ui, rows: &[RowGeom], viewport: Rect, opacity: f32) {
        let color = kit::accent(ui).gamma_multiply(opacity);
        // Use the hovered side's numbered rows, never a full-width diff header.
        let mut visible = rows.iter().filter(|row| {
            row.display_pane.index() == self.side
                && row
                    .line_no
                    .is_some_and(|n| (self.first..=self.last).contains(&n))
        });
        let Some(first) = visible.next() else {
            return;
        };
        let last = visible.next_back().unwrap_or(first);
        let pane =
            Rect::from_x_y_ranges(first.rect.x_range(), viewport.y_range()).intersect(viewport);
        let painter = ui.painter_at(pane);
        let stroke = (2., color);
        let cap = 10_f32.min(pane.width() / 4.);
        // Continue through the clip edge when an endpoint is offscreen.
        let top = if first.line_no == Some(self.first) {
            first.rect.top() + 1.
        } else {
            pane.top()
        };
        let bottom = if last.line_no == Some(self.last) {
            last.rect.bottom() - 1.
        } else {
            pane.bottom()
        };
        for (x, tip) in [
            (pane.left() + 1., pane.left() + cap),
            (pane.right() - 1., pane.right() - cap),
        ] {
            painter.vline(x, top..=bottom, stroke);
            if first.line_no == Some(self.first) {
                painter.hline(x.min(tip)..=x.max(tip), top, stroke);
            }
            if last.line_no == Some(self.last) {
                painter.hline(x.min(tip)..=x.max(tip), bottom, stroke);
            }
        }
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
                Some(ComposerMode::AskAi)
            } else if comment.clicked() {
                Some(ComposerMode::ReviewComment)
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
fn brackets_frame_both_edges_of_wrapped_rows_inside_a_narrow_split() {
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
                display_pane: crate::ui::CodePane::Single,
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
    assert_eq!(caps.len(), 4);
    for y in [73., 215.] {
        let mut ends = caps.iter().filter(|cap| (cap[0].y - y).abs() < 0.1);
        assert!(ends.clone().any(|cap| cap[0].x < 2. && cap[1].x < 24.));
        assert!(ends.any(|cap| cap[0].x > 24. && (46.0..48.0).contains(&cap[1].x)));
    }
}
