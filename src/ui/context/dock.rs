//! Right-hand tool rail and independently resizable Context and AI panels.
use super::panel::{CONTEXT_PAD, ContextEvent, ContextUiState};
use crate::ui::kit;
use egui::{CursorIcon, Rect, Sense, Ui};

pub(in crate::ui) const WIDTH: f32 = 40.;
const GAP: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Tool {
    Context,
    Ai,
}

impl Tool {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Context => "Context",
            Self::Ai => "AI",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Context => Self::Ai,
            Self::Ai => Self::Context,
        }
    }
}

fn toggle(state: ContextUiState, selected: Tool, tool: Tool) -> ContextEvent {
    if state.open && state.top.is_some() {
        ContextEvent::Show(tool.other())
    } else if state.open && selected == tool {
        ContextEvent::Hide
    } else {
        ContextEvent::Show(tool)
    }
}

fn rail(ui: &mut Ui, state: ContextUiState, selected: Tool) -> Option<ContextEvent> {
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
            (Tool::Context, "path", "Context · Call paths and references"),
            (Tool::Ai, "sparkle", "AI · Chat sessions"),
        ] {
            let active = state.open && (state.top.is_some() || selected == tool);
            let button = egui::Button::new(kit::icon_control(icon, tool.name(), 19.))
                .min_size(egui::Vec2::splat(32.))
                .frame(false)
                .sense(Sense::click_and_drag());
            let r = kit::describe(
                ui.add(kit::animated(button)),
                &format!("{hint}\nDrag above or below to stack"),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
            r.dnd_set_drag_payload(tool);
            let amount = kit::selection(ui, r.id, active.into());
            ui.painter().vline(
                area.left() + 1.,
                r.rect.y_range().shrink(3.),
                (2., kit::accent(ui).gamma_multiply(amount)),
            );
            if r.clicked() {
                event = Some(toggle(state, selected, tool));
            }
        }
    });
    event
}

fn drop_target(ui: &Ui, body: Rect, upper: Rect, lower: Rect) -> Option<ContextEvent> {
    let tool = *egui::DragAndDrop::payload::<Tool>(ui.ctx())?;
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if !body.intersect(ui.clip_rect()).contains(pos) {
        return None;
    }
    let (top, target) = if pos.y < body.center().y {
        (tool, upper)
    } else {
        (tool.other(), lower)
    };
    let color = kit::accent(ui);
    ui.painter().rect(
        target.shrink(3.),
        5.,
        color.gamma_multiply(0.16),
        (2., color),
        egui::StrokeKind::Inside,
    );
    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    ui.input(|i| i.pointer.primary_released())
        .then_some(ContextEvent::Stack(top))
}

pub(in crate::ui) fn show(
    ui: &mut Ui,
    state: ContextUiState,
    selected: Tool,
    mut paint: impl FnMut(&mut Ui, Tool) -> Option<ContextEvent>,
) -> Option<ContextEvent> {
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 0., ui.visuals().panel_fill);
    let (body, bar) = area.split_left_right_at_x((area.right() - WIDTH).max(area.left()));
    let mut event = None;
    kit::column_ui(ui, bar, "tool-rail", |ui| event = rail(ui, state, selected));
    if state.open && body.is_positive() {
        let height = (body.height() - GAP).max(0.);
        let min = 220_f32.min(height * 0.5);
        let y = body.top() + (height * state.dock_ratio).clamp(min, height - min);
        let (upper, rest) = body.split_top_bottom_at_y(y);
        let (divider, lower) = rest.split_top_bottom_at_y((y + GAP).min(body.bottom()));
        let mut pane = |tool: Tool, rect| {
            kit::column_ui(ui, rect, tool.name(), |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(CONTEXT_PAD, 7))
                    .show(ui, |ui| {
                        if let Some(action) = paint(ui, tool) {
                            event = Some(if action == ContextEvent::Hide {
                                toggle(state, selected, tool)
                            } else {
                                action
                            });
                        }
                    });
            });
        };
        if let Some(top) = state.top {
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
                event = Some(ContextEvent::DockRatio(size / height));
            }
        } else {
            pane(selected, body);
        }
        event = drop_target(ui, body, upper, lower).or(event);
    }
    ui.advance_cursor_after_rect(area);
    event
}

#[cfg(test)]
mod tests {
    use super::{ContextUiState, Tool};
    use crate::ui::context::panel::{ContextProps, show};
    use egui::{Event, Pos2, pos2};

    #[test]
    fn settings_keeps_both_tools_when_an_inspection_gets_focus() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        app.tabs.active_mut().view = crate::shell::InternalPage::Settings.snapshot();
        super::super::with(&ctx, |s| {
            s.book.sessions.create();
            s.book.sessions.select(super::super::Tab::References);
        });
        app.context_ui.top = Some(Tool::Context);
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(1280., 800.),
                    )),
                    ..Default::default()
                },
                |ui| app.paint_ui(ui),
            );
            output.textures_delta.clear();
            for title in ["Context", "Chat 1"] {
                assert!(
                    output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == title)
                    }),
                    "missing {title} on Settings"
                );
            }
        }
    }

    #[test]
    fn rail_drag_reorders_tools_and_resizes_without_changing_the_comparison() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = ContextUiState::default();
        let mut frame = |events| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(400., 800.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let report = show(
                        ui,
                        state,
                        &ContextProps {
                            repo: None,
                            editor_symbol: None,
                        },
                    );
                    for event in report.events {
                        state.on_event(&event);
                    }
                },
            );
            out.drop_without_applying_deltas();
            state
        };
        let mut drag = |start, end| {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![]);
            frame(vec![Event::PointerMoved(start)]);
            frame(vec![button(start, true)]);
            frame(vec![Event::PointerMoved(end)]);
            frame(vec![button(end, false)]);
            frame(vec![])
        };
        super::super::with(&ctx, |s| {
            s.book.sessions.select(super::super::Tab::References);
        });
        let ai = pos2(380., 60.);
        assert_eq!(drag(ai, pos2(150., 150.)).top, Some(Tool::Ai));
        super::super::with(&ctx, |s| {
            s.book.sessions.chats[0].input.draft = "unfinished".into();
        });
        assert_eq!(drag(ai, pos2(150., 640.)).top, Some(Tool::Context));
        let resized = drag(pos2(180., 400.), pos2(180., 540.));
        assert!(resized.dock_ratio > 0.65 && (resized.stack_ratio - 0.5).abs() < 0.01);
        assert_eq!(drag(ai, ai).top, None);
        super::super::with(&ctx, |s| {
            assert_eq!(s.book.sessions.selected, super::super::Tab::References);
        });
        let context = pos2(380., 22.);
        assert!(!drag(context, context).open);
        assert!(drag(ai, ai).open);
        super::super::with(&ctx, |s| {
            assert_eq!(s.book.sessions.chats.len(), 1);
            assert_eq!(s.book.sessions.chats[0].input.draft, "unfinished");
            assert_eq!(s.book.sessions.tool(), Tool::Ai);
        });
    }
}
