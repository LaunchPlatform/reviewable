//! Column widths, the drag handles between columns, and the jump pulse.

use crate::ui::JumpMotion;

pub(super) const LEFT_MIN: f32 = 180.0;
pub(super) const LEFT_MAX: f32 = 520.0;
pub(super) const CENTER_MIN: f32 = 360.0;
pub(super) const CONTEXT_MIN: f32 = 240.0 + CONTEXT_COLLAPSED;
pub(super) const CONTEXT_COLLAPSED: f32 = crate::ui::context::dock::WIDTH;

#[derive(Clone, Copy)]
pub(super) struct ColumnWidths {
    left: f32,
    center: f32,
    right: f32,
}

pub(super) struct ColumnRects {
    pub(super) left: egui::Rect,
    pub(super) center: egui::Rect,
    pub(super) right: egui::Rect,
}

#[derive(Clone, Copy)]
pub(super) enum ContextColumn {
    Collapsed,
    Open,
    Expanded,
}

/// Fullscreen hides the left sidebar. Context keeps its open, collapsed, or
/// expanded width, and the code column takes what remains.
pub(super) fn fullscreen_widths(
    total: f32,
    context_pref: f32,
    context: ContextColumn,
) -> ColumnWidths {
    let total = total.max(0.0);
    if matches!(context, ContextColumn::Expanded) {
        return ColumnWidths {
            left: 0.0,
            center: 0.0,
            right: total,
        };
    }
    let mut left = 0.0;
    let mut right = if matches!(context, ContextColumn::Open) {
        context_pref.max(CONTEXT_MIN)
    } else {
        CONTEXT_COLLAPSED.min(total)
    };
    // Negative until Context gives width back, matching the three-column layout.
    let mut center = total - right;
    if matches!(context, ContextColumn::Open) && center < CENTER_MIN {
        let from_right = (CENTER_MIN - center).min((right - CONTEXT_MIN).max(0.0));
        right -= from_right;
        center += from_right;
    }
    fit_columns(total, &mut left, &mut center, &mut right);
    ColumnWidths {
        left,
        center,
        right,
    }
}

/// Partition the area under the top bar into three columns that share edges and do not overlap.
pub(super) fn column_widths(
    total: f32,
    left_pref: f32,
    context_pref: f32,
    context: ContextColumn,
) -> ColumnWidths {
    let total = total.max(0.0);
    if matches!(context, ContextColumn::Expanded) {
        return ColumnWidths {
            left: 0.0,
            center: 0.0,
            right: total,
        };
    }
    let context_open = matches!(context, ContextColumn::Open);
    let mut left = left_pref.clamp(LEFT_MIN, LEFT_MAX);
    let mut right = if context_open {
        context_pref.max(CONTEXT_MIN)
    } else {
        CONTEXT_COLLAPSED.min(total)
    };
    // Negative until the side columns give width back, so a wide stored Context shrinks enough.
    let mut center = total - left - right;
    if context_open && center < CENTER_MIN {
        let need = CENTER_MIN - center;
        let from_right = need.min((right - CONTEXT_MIN).max(0.0));
        right -= from_right;
        center += from_right;
        let from_left = (CENTER_MIN - center).min((left - LEFT_MIN).max(0.0));
        left -= from_left;
        center += from_left;
    }
    fit_columns(total, &mut left, &mut center, &mut right);
    ColumnWidths {
        left,
        center,
        right,
    }
}

pub(super) fn clamp_width(value: f32, min: f32, max: f32) -> f32 {
    if max < min {
        value.min(min).max(0.0)
    } else {
        value.clamp(min, max)
    }
}

pub(super) fn fit_columns(total: f32, left: &mut f32, center: &mut f32, right: &mut f32) {
    *left = left.max(0.0);
    *center = center.max(0.0);
    *right = right.max(0.0);
    let sum = *left + *center + *right;
    if sum > total {
        let mut overflow = sum - total;
        let take = overflow.min(*center);
        *center -= take;
        overflow -= take;
        let take = overflow.min(*right);
        *right -= take;
        overflow -= take;
        *left = (*left - overflow).max(0.0);
    }
    let sum = *left + *center + *right;
    if sum < total {
        *center += total - sum;
    }
}

#[cfg(test)]
pub(super) fn areas_overlap(left: egui::Rect, right: egui::Rect) -> bool {
    left.left() < right.right()
        && right.left() < left.right()
        && left.top() < right.bottom()
        && right.top() < left.bottom()
}

pub(super) fn column_rects(area: egui::Rect, widths: &ColumnWidths) -> ColumnRects {
    let left_right = (area.left() + widths.left).min(area.right());
    let from_center = (left_right + widths.center).min(area.right());
    let from_right = (area.right() - widths.right).max(left_right);
    let center_right = from_center.min(from_right).max(left_right);
    let left = egui::Rect::from_min_max(area.left_top(), egui::pos2(left_right, area.bottom()));
    let center = egui::Rect::from_min_max(
        egui::pos2(left_right, area.top()),
        egui::pos2(center_right, area.bottom()),
    );
    let right = egui::Rect::from_min_max(egui::pos2(center_right, area.top()), area.right_bottom());
    ColumnRects {
        left,
        center,
        right,
    }
}

pub(super) fn handle_rect(x: f32, area: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(x - 3.0, area.top()),
        egui::pos2(x + 3.0, area.bottom()),
    )
}

pub(super) fn column_drag(ui: &mut egui::Ui, id: &str, rect: egui::Rect) -> Option<f32> {
    crate::ui::kit::drag_handle(ui, id, rect, egui::CursorIcon::ResizeHorizontal).map(|pos| pos.x)
}

pub(super) fn jump_pulse(jump: Option<&JumpMotion>, now: f64) -> f32 {
    let Some(jump) = jump else {
        return 0.0;
    };
    let duration = f64::from(jump.duration).max(0.001);
    let t = crate::ui::kit::narrow_f32(((now - jump.started) / duration).clamp(0.0, 1.0));
    (t * std::f32::consts::PI).sin()
}

#[cfg(test)]
mod tests {
    use super::ContextColumn;

    #[test]
    fn fullscreen_covers_the_file_column() {
        let total = 1680.0;
        let full = super::column_widths(total, 280.0, 360.0, ContextColumn::Expanded);
        assert!(full.left < 1.0);
        assert!(full.center < 1.0);
        assert!((full.right - total).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::column_rects(area, &full);
        assert!(rects.right.left() <= area.left() + 0.5);
        assert!(rects.right.right() >= area.right() - 0.5);
        assert!(!super::areas_overlap(rects.left, rects.right));
        let normal = super::column_widths(total, 280.0, 900.0, ContextColumn::Open);
        assert!(normal.right > 420.0);
        assert!(normal.center >= super::CENTER_MIN - 0.5);
        assert!(normal.left > 1.0);
    }

    #[test]
    fn columns_fill_the_window_and_keep_the_center_minimum_when_it_fits() {
        let fits = super::LEFT_MIN + super::CENTER_MIN + super::CONTEXT_MIN;
        for total in [0.0, 200.0, 600.0, fits, 1000.0, 1680.0, 3000.0] {
            for left_pref in [0.0, 280.0, 2000.0] {
                for context_pref in [0.0, 360.0, 5000.0] {
                    for context_open in [false, true] {
                        let context = if context_open {
                            ContextColumn::Open
                        } else {
                            ContextColumn::Collapsed
                        };
                        let widths = super::column_widths(total, left_pref, context_pref, context);
                        let case = format!("{total} {left_pref} {context_pref} {context_open}");
                        assert!(widths.left >= 0.0 && widths.center >= 0.0 && widths.right >= 0.0);
                        let sum = widths.left + widths.center + widths.right;
                        assert!((sum - total).abs() < 0.01, "{case}: sum {sum}");
                        assert!(widths.left <= super::LEFT_MAX + 0.01, "{case}");
                        if context_open && total >= fits {
                            assert!(widths.center >= super::CENTER_MIN - 0.01, "{case}");
                        }
                        if !context_open && total >= fits {
                            assert!(
                                (widths.right - super::CONTEXT_COLLAPSED).abs() < 0.01,
                                "{case}"
                            );
                        }
                        let area =
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(total, 600.0));
                        let rects = super::column_rects(area, &widths);
                        assert!(!super::areas_overlap(rects.left, rects.center), "{case}");
                        assert!(!super::areas_overlap(rects.center, rects.right), "{case}");
                        assert!(!super::areas_overlap(rects.left, rects.right), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn fullscreen_hides_the_left_sidebar_and_keeps_context() {
        let total = 1680.0;
        let open = super::fullscreen_widths(total, 360.0, ContextColumn::Open);
        assert!(open.left < 1.0);
        assert!((open.right - 360.0).abs() < 1.0);
        assert!((open.center - (total - 360.0)).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::column_rects(area, &open);
        assert!(rects.center.left() <= area.left() + 0.5);
        assert!((rects.right.left() - (total - 360.0)).abs() < 1.0);
        assert!(rects.right.right() >= area.right() - 0.5);
        assert!(rects.left.width() < 0.5);
        assert!(!super::areas_overlap(rects.center, rects.right));

        let collapsed = super::fullscreen_widths(total, 360.0, ContextColumn::Collapsed);
        assert!(collapsed.left < 1.0);
        assert!((collapsed.right - super::CONTEXT_COLLAPSED).abs() < 1.0);
        assert!((collapsed.left + collapsed.center + collapsed.right - total).abs() < 0.01);

        let expanded = super::fullscreen_widths(total, 360.0, ContextColumn::Expanded);
        assert!(expanded.left < 1.0);
        assert!(expanded.center < 1.0);
        assert!((expanded.right - total).abs() < 1.0);

        let wide = super::fullscreen_widths(total, 5000.0, ContextColumn::Open);
        assert!(wide.left < 1.0);
        assert!(wide.center >= super::CENTER_MIN - 0.5);
        assert!(wide.right >= super::CONTEXT_MIN - 0.5);
        assert!((wide.left + wide.center + wide.right - total).abs() < 0.01);

        let narrow = super::fullscreen_widths(200.0, 360.0, ContextColumn::Open);
        assert!(narrow.left < 1.0);
        assert!(narrow.center >= 0.0 && narrow.right >= 0.0);
        assert!((narrow.left + narrow.center + narrow.right - 200.0).abs() < 0.01);
    }

    #[test]
    fn a_clamp_with_an_impossible_range_stays_at_or_under_the_minimum() {
        assert!((super::clamp_width(500.0, 100.0, 300.0) - 300.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(50.0, 100.0, 300.0) - 100.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(500.0, 300.0, 100.0) - 300.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(-5.0, 300.0, 100.0)).abs() < f32::EPSILON);
    }
}
