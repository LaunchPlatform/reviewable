//! Workspace widths, the drag handles between columns, and the jump pulse.

use crate::ui::JumpMotion;

pub(super) const SIDEBAR_MIN: f32 = 180.0;
pub(super) const SIDEBAR_MAX: f32 = 520.0;
pub(super) const DOCUMENT_MIN: f32 = 360.0;
pub(super) const TOOL_DOCK_MIN: f32 = 240.0 + TOOL_RAIL_WIDTH;
pub(super) const TOOL_RAIL_WIDTH: f32 = crate::ui::tool_dock::WIDTH;

#[derive(Clone, Copy)]
pub(super) struct WorkspaceWidths {
    sidebar: f32,
    document: f32,
    tool_dock: f32,
}

pub(super) struct WorkspaceRects {
    pub(super) sidebar: egui::Rect,
    pub(super) document: egui::Rect,
    pub(super) tool_dock: egui::Rect,
}

#[derive(Clone, Copy)]
pub(super) enum ToolDockMode {
    Collapsed,
    Open,
    Expanded,
}

/// Fullscreen hides the navigation sidebar. The tool dock keeps its open, collapsed, or
/// expanded width, and the code column takes what remains.
pub(super) fn fullscreen_widths(
    total: f32,
    tool_dock_pref: f32,
    dock_mode: ToolDockMode,
) -> WorkspaceWidths {
    let total = total.max(0.0);
    if matches!(dock_mode, ToolDockMode::Expanded) {
        return WorkspaceWidths {
            sidebar: 0.0,
            document: 0.0,
            tool_dock: total,
        };
    }
    let mut sidebar = 0.0;
    let mut tool_dock = if matches!(dock_mode, ToolDockMode::Open) {
        tool_dock_pref.max(TOOL_DOCK_MIN)
    } else {
        TOOL_RAIL_WIDTH.min(total)
    };
    // Negative until the tool dock gives width back, matching the three-column layout.
    let mut document = total - tool_dock;
    if matches!(dock_mode, ToolDockMode::Open) && document < DOCUMENT_MIN {
        let from_dock = (DOCUMENT_MIN - document).min((tool_dock - TOOL_DOCK_MIN).max(0.0));
        tool_dock -= from_dock;
        document += from_dock;
    }
    fit_workspace(total, &mut sidebar, &mut document, &mut tool_dock);
    WorkspaceWidths {
        sidebar,
        document,
        tool_dock,
    }
}

/// Partition the area under the top bar into three columns that share edges and do not overlap.
pub(super) fn workspace_widths(
    total: f32,
    sidebar_pref: f32,
    tool_dock_pref: f32,
    dock_mode: ToolDockMode,
) -> WorkspaceWidths {
    let total = total.max(0.0);
    if matches!(dock_mode, ToolDockMode::Expanded) {
        return WorkspaceWidths {
            sidebar: 0.0,
            document: 0.0,
            tool_dock: total,
        };
    }
    let tool_dock_open = matches!(dock_mode, ToolDockMode::Open);
    let mut sidebar = sidebar_pref.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
    let mut tool_dock = if tool_dock_open {
        tool_dock_pref.max(TOOL_DOCK_MIN)
    } else {
        TOOL_RAIL_WIDTH.min(total)
    };
    // Negative until the side columns give width back, so a wide stored tool dock shrinks enough.
    let mut document = total - sidebar - tool_dock;
    if tool_dock_open && document < DOCUMENT_MIN {
        let need = DOCUMENT_MIN - document;
        let from_dock = need.min((tool_dock - TOOL_DOCK_MIN).max(0.0));
        tool_dock -= from_dock;
        document += from_dock;
        let from_sidebar = (DOCUMENT_MIN - document).min((sidebar - SIDEBAR_MIN).max(0.0));
        sidebar -= from_sidebar;
        document += from_sidebar;
    }
    fit_workspace(total, &mut sidebar, &mut document, &mut tool_dock);
    WorkspaceWidths {
        sidebar,
        document,
        tool_dock,
    }
}

pub(super) fn clamp_width(value: f32, min: f32, max: f32) -> f32 {
    if max < min {
        value.min(min).max(0.0)
    } else {
        value.clamp(min, max)
    }
}

pub(super) fn fit_workspace(
    total: f32,
    sidebar: &mut f32,
    document: &mut f32,
    tool_dock: &mut f32,
) {
    *sidebar = sidebar.max(0.0);
    *document = document.max(0.0);
    *tool_dock = tool_dock.max(0.0);
    let sum = *sidebar + *document + *tool_dock;
    if sum > total {
        let mut overflow = sum - total;
        let take = overflow.min(*document);
        *document -= take;
        overflow -= take;
        let take = overflow.min(*tool_dock);
        *tool_dock -= take;
        overflow -= take;
        *sidebar = (*sidebar - overflow).max(0.0);
    }
    let sum = *sidebar + *document + *tool_dock;
    if sum < total {
        *document += total - sum;
    }
}

#[cfg(test)]
pub(super) fn areas_overlap(first: egui::Rect, second: egui::Rect) -> bool {
    first.left() < second.right()
        && second.left() < first.right()
        && first.top() < second.bottom()
        && second.top() < first.bottom()
}

pub(super) fn workspace_rects(area: egui::Rect, widths: &WorkspaceWidths) -> WorkspaceRects {
    let sidebar_end = (area.left() + widths.sidebar).min(area.right());
    let from_document = (sidebar_end + widths.document).min(area.right());
    let from_dock = (area.right() - widths.tool_dock).max(sidebar_end);
    let document_end = from_document.min(from_dock).max(sidebar_end);
    let sidebar = egui::Rect::from_min_max(area.left_top(), egui::pos2(sidebar_end, area.bottom()));
    let document = egui::Rect::from_min_max(
        egui::pos2(sidebar_end, area.top()),
        egui::pos2(document_end, area.bottom()),
    );
    let tool_dock =
        egui::Rect::from_min_max(egui::pos2(document_end, area.top()), area.right_bottom());
    WorkspaceRects {
        sidebar,
        document,
        tool_dock,
    }
}

pub(super) fn handle_rect(x: f32, area: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(x - 3.0, area.top()),
        egui::pos2(x + 3.0, area.bottom()),
    )
}

pub(super) fn workspace_drag(ui: &mut egui::Ui, id: &str, rect: egui::Rect) -> Option<f32> {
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
    use super::ToolDockMode;

    #[test]
    fn expanded_tool_dock_covers_the_workspace() {
        let total = 1680.0;
        let full = super::workspace_widths(total, 280.0, 360.0, ToolDockMode::Expanded);
        assert!(full.sidebar < 1.0);
        assert!(full.document < 1.0);
        assert!((full.tool_dock - total).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::workspace_rects(area, &full);
        assert!(rects.tool_dock.left() <= area.left() + 0.5);
        assert!(rects.tool_dock.right() >= area.right() - 0.5);
        assert!(!super::areas_overlap(rects.sidebar, rects.tool_dock));
        let normal = super::workspace_widths(total, 280.0, 900.0, ToolDockMode::Open);
        assert!(normal.tool_dock > 420.0);
        assert!(normal.document >= super::DOCUMENT_MIN - 0.5);
        assert!(normal.sidebar > 1.0);
    }

    #[test]
    fn columns_fill_the_window_and_keep_the_center_minimum_when_it_fits() {
        let fits = super::SIDEBAR_MIN + super::DOCUMENT_MIN + super::TOOL_DOCK_MIN;
        for total in [0.0, 200.0, 600.0, fits, 1000.0, 1680.0, 3000.0] {
            for sidebar_pref in [0.0, 280.0, 2000.0] {
                for tool_dock_pref in [0.0, 360.0, 5000.0] {
                    for tool_dock_open in [false, true] {
                        let dock_mode = if tool_dock_open {
                            ToolDockMode::Open
                        } else {
                            ToolDockMode::Collapsed
                        };
                        let widths =
                            super::workspace_widths(total, sidebar_pref, tool_dock_pref, dock_mode);
                        let case =
                            format!("{total} {sidebar_pref} {tool_dock_pref} {tool_dock_open}");
                        assert!(
                            widths.sidebar >= 0.0
                                && widths.document >= 0.0
                                && widths.tool_dock >= 0.0
                        );
                        let sum = widths.sidebar + widths.document + widths.tool_dock;
                        assert!((sum - total).abs() < 0.01, "{case}: sum {sum}");
                        assert!(widths.sidebar <= super::SIDEBAR_MAX + 0.01, "{case}");
                        if tool_dock_open && total >= fits {
                            assert!(widths.document >= super::DOCUMENT_MIN - 0.01, "{case}");
                        }
                        if !tool_dock_open && total >= fits {
                            assert!(
                                (widths.tool_dock - super::TOOL_RAIL_WIDTH).abs() < 0.01,
                                "{case}"
                            );
                        }
                        let area =
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(total, 600.0));
                        let rects = super::workspace_rects(area, &widths);
                        assert!(
                            !super::areas_overlap(rects.sidebar, rects.document),
                            "{case}"
                        );
                        assert!(
                            !super::areas_overlap(rects.document, rects.tool_dock),
                            "{case}"
                        );
                        assert!(
                            !super::areas_overlap(rects.sidebar, rects.tool_dock),
                            "{case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fullscreen_hides_the_sidebar_and_keeps_tool_dock() {
        let total = 1680.0;
        let open = super::fullscreen_widths(total, 360.0, ToolDockMode::Open);
        assert!(open.sidebar < 1.0);
        assert!((open.tool_dock - 360.0).abs() < 1.0);
        assert!((open.document - (total - 360.0)).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::workspace_rects(area, &open);
        assert!(rects.document.left() <= area.left() + 0.5);
        assert!((rects.tool_dock.left() - (total - 360.0)).abs() < 1.0);
        assert!(rects.tool_dock.right() >= area.right() - 0.5);
        assert!(rects.sidebar.width() < 0.5);
        assert!(!super::areas_overlap(rects.document, rects.tool_dock));

        let collapsed = super::fullscreen_widths(total, 360.0, ToolDockMode::Collapsed);
        assert!(collapsed.sidebar < 1.0);
        assert!((collapsed.tool_dock - super::TOOL_RAIL_WIDTH).abs() < 1.0);
        assert!(
            (collapsed.sidebar + collapsed.document + collapsed.tool_dock - total).abs() < 0.01
        );

        let expanded = super::fullscreen_widths(total, 360.0, ToolDockMode::Expanded);
        assert!(expanded.sidebar < 1.0);
        assert!(expanded.document < 1.0);
        assert!((expanded.tool_dock - total).abs() < 1.0);

        let wide = super::fullscreen_widths(total, 5000.0, ToolDockMode::Open);
        assert!(wide.sidebar < 1.0);
        assert!(wide.document >= super::DOCUMENT_MIN - 0.5);
        assert!(wide.tool_dock >= super::TOOL_DOCK_MIN - 0.5);
        assert!((wide.sidebar + wide.document + wide.tool_dock - total).abs() < 0.01);

        let narrow = super::fullscreen_widths(200.0, 360.0, ToolDockMode::Open);
        assert!(narrow.sidebar < 1.0);
        assert!(narrow.document >= 0.0 && narrow.tool_dock >= 0.0);
        assert!((narrow.sidebar + narrow.document + narrow.tool_dock - 200.0).abs() < 0.01);
    }

    #[test]
    fn a_clamp_with_an_impossible_range_stays_at_or_under_the_minimum() {
        assert!((super::clamp_width(500.0, 100.0, 300.0) - 300.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(50.0, 100.0, 300.0) - 100.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(500.0, 300.0, 100.0) - 300.0).abs() < f32::EPSILON);
        assert!((super::clamp_width(-5.0, 300.0, 100.0)).abs() < f32::EPSILON);
    }
}
