//! Right-hand tool rail and independently resizable Inspection and AI panels.
use crate::ui::inspection::{InspectionEvent, InspectionLayoutState, PANEL_PAD};
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum ToolDockEvent {
    Hide,
    PopOut(DockTool),
    DockBack(DockTool),
    Show(DockTool),
    Stack(DockTool),
    TopToolHeightShare(f32),
    Expand(DockTool),
    Restore,
}
/// Window state for the panel, kept by the host across frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct ToolDockState {
    pub open: bool,
    /// Kept for the life of the window. Collapse returns to the side column.
    pub expanded: bool,
    pub inspection: InspectionLayoutState,
    /// None shows only the selected tool. Otherwise both tools are visible.
    pub top: Option<DockTool>,
    pub top_tool_height_share: f32,
    pub windows: DetachedTools,
}

impl Default for ToolDockState {
    fn default() -> Self {
        Self {
            open: true,
            expanded: false,
            inspection: InspectionLayoutState::default(),
            top: None,
            top_tool_height_share: 0.5,
            windows: DetachedTools::None,
        }
    }
}

impl ToolDockState {
    pub(in crate::ui) fn on_event(&mut self, event: &ToolDockEvent) {
        match event {
            ToolDockEvent::Hide => {
                self.open = false;
                self.expanded = false;
            }
            ToolDockEvent::Show(_) => {
                self.open = true;
                self.expanded = false;
                self.top = None;
            }
            ToolDockEvent::Stack(top) => self.top = Some(*top),
            ToolDockEvent::TopToolHeightShare(ratio) => self.top_tool_height_share = *ratio,
            ToolDockEvent::PopOut(tool) => self.pop_out(*tool),
            ToolDockEvent::DockBack(tool) => self.dock_back(*tool),
            ToolDockEvent::Expand(_) => self.expanded = true,
            ToolDockEvent::Restore => self.expanded = false,
        }
    }

    pub(in crate::ui) fn apply_inspection(&mut self, event: &InspectionEvent) -> bool {
        match event {
            InspectionEvent::AfterInspectionHeightShare(ratio) => {
                self.inspection.after_inspection_height_share = *ratio;
            }
            InspectionEvent::CycleEdge { .. } => {
                self.expanded = false;
                return false;
            }
            InspectionEvent::OpenSymbol { .. }
            | InspectionEvent::RefreshPath
            | InspectionEvent::Retarget { .. }
            | InspectionEvent::OpenReference { .. } => return false,
        }
        true
    }
}

use crate::ui::kit;
use egui::{CursorIcon, Rect, Sense, Ui};

pub(in crate::ui) const WIDTH: f32 = 40.;
const GAP: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DockTool {
    Inspection,
    Ai,
}

impl DockTool {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Inspection => "Inspection",
            Self::Ai => "AI",
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Inspection => "Inspect",
            Self::Ai => "AI",
        }
    }

    pub(super) fn other(self) -> Self {
        match self {
            Self::Inspection => Self::Ai,
            Self::Ai => Self::Inspection,
        }
    }
}

/// Detached tools retain the original stacking order until they return.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum DetachedTools {
    #[default]
    None,
    One {
        tool: DockTool,
        top: DockTool,
    },
    Both {
        top: DockTool,
    },
}

impl DetachedTools {
    pub(in crate::ui) fn contains(self, tool: DockTool) -> bool {
        match self {
            Self::None => false,
            Self::One { tool: detached, .. } => detached == tool,
            Self::Both { .. } => true,
        }
    }

    pub(super) fn docked(self, selected: DockTool) -> Option<DockTool> {
        match self {
            Self::None => Some(selected),
            Self::One { tool, .. } => Some(tool.other()),
            Self::Both { .. } => None,
        }
    }
}

impl ToolDockState {
    pub(in crate::ui) fn reveal(&mut self, tool: DockTool) {
        if !self.windows.contains(tool) {
            self.open = true;
        }
    }

    pub(super) fn pop_out(&mut self, tool: DockTool) {
        if self.windows.contains(tool) {
            return;
        }
        self.windows = match self.windows {
            DetachedTools::None => DetachedTools::One {
                tool,
                top: self.top.unwrap_or(DockTool::Inspection),
            },
            DetachedTools::One { top, .. } => DetachedTools::Both { top },
            DetachedTools::Both { .. } => return,
        };
        self.open = self.top.take().is_some();
        self.expanded = false;
    }

    pub(super) fn dock_back(&mut self, tool: DockTool) {
        if !self.windows.contains(tool) {
            return;
        }
        self.windows = match self.windows {
            DetachedTools::None => return,
            DetachedTools::One { top, .. } => {
                self.top = self.open.then_some(top);
                DetachedTools::None
            }
            DetachedTools::Both { top } => DetachedTools::One {
                tool: tool.other(),
                top,
            },
        };
        self.open = true;
        self.expanded = false;
    }
}

impl DockTool {
    pub(super) fn viewport(self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("review-tool", self.name()))
    }

    pub(in crate::ui) fn focus(self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(self.viewport(), egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd_to(self.viewport(), egui::ViewportCommand::Focus);
    }

    fn window(
        self,
        ctx: &egui::Context,
        paint: &mut impl FnMut(&mut Ui, Self) -> Option<ToolDockEvent>,
    ) -> Option<ToolDockEvent> {
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{} · Reviewable", self.name()))
            .with_inner_size([500., 660.])
            .with_min_inner_size([300., 280.]);
        ctx.show_viewport_immediate(self.viewport(), builder, |ui, class| {
            if class == egui::ViewportClass::Immediate
                && ui.input(|i| i.viewport().close_requested())
            {
                return Some(ToolDockEvent::DockBack(self));
            }
            crate::ui::ai::widgets::style(ui);
            let action = egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .inner_margin(egui::Margin::symmetric(PANEL_PAD, 7))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.push_id(self.name(), |ui| paint(ui, self)).inner
                })
                .inner;
            if class == egui::ViewportClass::Immediate {
                crate::ui::copy_menu::show(ui.ctx());
            }
            action
        })
    }
}

fn toggle(state: ToolDockState, selected: DockTool, tool: DockTool) -> ToolDockEvent {
    if state.open && state.top.is_some() {
        ToolDockEvent::Show(tool.other())
    } else if state.open && selected == tool {
        ToolDockEvent::Hide
    } else {
        ToolDockEvent::Show(tool)
    }
}

fn rail(ui: &mut Ui, state: ToolDockState, selected: DockTool) -> Option<ToolDockEvent> {
    let mut event = None;
    let area = ui.available_rect_before_wrap();
    ui.painter().vline(
        area.left(),
        area.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    ui.vertical_centered(|ui| {
        ui.add_space(6.);
        ui.spacing_mut().button_padding = egui::vec2(4., 4.);
        for (tool, icon, hint) in [
            (
                DockTool::Inspection,
                "path",
                "Inspect symbol references and call paths",
            ),
            (DockTool::Ai, "sparkle", "AI · Conversations"),
        ] {
            let detached = state.windows.contains(tool);
            let active = detached
                || state.open
                    && (state.top.is_some() || state.windows.docked(selected) == Some(tool));
            let button = egui::Button::new(kit::icon_control(icon, tool.action(), 19.))
                .min_size(egui::Vec2::splat(32.))
                .frame(false)
                .sense(if state.windows == DetachedTools::None {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                });
            let tip = if detached {
                format!("Focus {} window", tool.name())
            } else if state.windows == DetachedTools::None
                && state.open
                && (!active || state.top.is_some())
            {
                format!("{hint}\nDrag above or below to stack")
            } else {
                hint.to_owned()
            };
            let r = kit::describe(ui.add(kit::animated(button)), &tip)
                .on_hover_cursor(CursorIcon::PointingHand);
            r.dnd_set_drag_payload(tool);
            let amount = kit::selection(ui, r.id, active.into());
            ui.painter().vline(
                area.left() + 1.,
                r.rect.y_range().shrink(3.),
                (2., kit::accent(ui).gamma_multiply(amount)),
            );
            if r.clicked() {
                if detached {
                    tool.focus(ui.ctx());
                } else {
                    event = Some(toggle(
                        state,
                        state.windows.docked(selected).unwrap_or(selected),
                        tool,
                    ));
                }
            }
        }
    });
    event
}

fn drop_target(
    ui: &Ui,
    body: Rect,
    target: impl FnOnce(DockTool, egui::Pos2) -> (Rect, Option<ToolDockEvent>),
) -> Option<ToolDockEvent> {
    let tool = *egui::DragAndDrop::payload::<DockTool>(ui.ctx())?;
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if !body.intersect(ui.clip_rect()).contains(pos) {
        return None;
    }
    let (target, action) = target(tool, pos);
    let color = kit::accent(ui);
    ui.painter().rect(
        target.shrink(3.),
        5.,
        color.gamma_multiply(0.16),
        (2., color),
        egui::StrokeKind::Inside,
    );
    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    action.filter(|_| ui.input(|i| i.pointer.primary_released()))
}

pub(in crate::ui) fn show(
    ui: &mut Ui,
    state: ToolDockState,
    selected: DockTool,
    mut paint: impl FnMut(&mut Ui, DockTool) -> Option<ToolDockEvent>,
) -> Option<ToolDockEvent> {
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 0., ui.visuals().panel_fill);
    let mut event = None;
    let body = if state.expanded {
        area
    } else {
        let (body, bar) = area.split_left_right_at_x((area.right() - WIDTH).max(area.left()));
        kit::column_ui(ui, bar, "tool-rail", |ui| event = rail(ui, state, selected));
        body
    };
    if state.open
        && body.is_positive()
        && let Some(selected) = state.windows.docked(selected)
    {
        let height = (body.height() - GAP).max(0.);
        let min = 220_f32.min(height * 0.5);
        let y = body.top() + (height * state.top_tool_height_share).clamp(min, height - min);
        let (upper, rest) = body.split_top_bottom_at_y(y);
        let (divider, lower) = rest.split_top_bottom_at_y((y + GAP).min(body.bottom()));
        let mut pane = |tool: DockTool, rect| {
            kit::column_ui(ui, rect, tool.name(), |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(PANEL_PAD, 7))
                    .show(ui, |ui| {
                        if let Some(action) = paint(ui, tool) {
                            event = Some(if action == ToolDockEvent::Hide {
                                toggle(state, selected, tool)
                            } else {
                                action
                            });
                        }
                    });
            });
        };
        if let Some(top) = state.top.filter(|_| !state.expanded) {
            pane(top, upper);
            pane(top.other(), lower);
            ui.painter().hline(
                divider.x_range(),
                divider.center().y,
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            if let Some(pos) =
                kit::drag_handle(ui, "tool-height", divider, CursorIcon::ResizeVertical)
                && height > 2. * min
            {
                let size = (pos.y - body.top() - GAP * 0.5).clamp(min, height - min);
                event = Some(ToolDockEvent::TopToolHeightShare(size / height));
            }
        } else {
            pane(selected, body);
        }
        if !state.expanded && state.windows == DetachedTools::None {
            event = drop_target(ui, body, |tool, pos| {
                if state.top.is_none() && selected == tool {
                    (body, None)
                } else if pos.y < divider.center().y {
                    (upper, Some(ToolDockEvent::Stack(tool)))
                } else {
                    (lower, Some(ToolDockEvent::Stack(tool.other())))
                }
            })
            .or(event);
        }
    } else if !state.open && state.windows == DetachedTools::None {
        event = drop_target(ui, area, |tool, _| (area, Some(ToolDockEvent::Show(tool)))).or(event);
    }
    for tool in [DockTool::Inspection, DockTool::Ai] {
        if state.windows.contains(tool) {
            event = tool.window(ui.ctx(), &mut paint).or(event);
        }
    }
    if event.is_some() {
        ui.ctx().request_repaint();
    }
    ui.advance_cursor_after_rect(area);
    event
}
