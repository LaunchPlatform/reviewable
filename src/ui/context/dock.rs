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

/// Detached tools retain the original stacking order until they return.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum Windows {
    #[default]
    None,
    One {
        tool: Tool,
        top: Tool,
    },
    Both {
        top: Tool,
    },
}

impl Windows {
    pub(in crate::ui) fn contains(self, tool: Tool) -> bool {
        match self {
            Self::None => false,
            Self::One { tool: detached, .. } => detached == tool,
            Self::Both { .. } => true,
        }
    }

    fn sidebar(self, selected: Tool) -> Option<Tool> {
        match self {
            Self::None => Some(selected),
            Self::One { tool, .. } => Some(tool.other()),
            Self::Both { .. } => None,
        }
    }
}

impl ContextUiState {
    pub(in crate::ui) fn reveal(&mut self, tool: Tool) {
        if !self.windows.contains(tool) {
            self.open = true;
        }
    }

    pub(super) fn pop_out(&mut self, tool: Tool) {
        if self.windows.contains(tool) {
            return;
        }
        self.windows = match self.windows {
            Windows::None => Windows::One {
                tool,
                top: self.top.unwrap_or(Tool::Context),
            },
            Windows::One { top, .. } => Windows::Both { top },
            Windows::Both { .. } => return,
        };
        self.open = self.top.take().is_some();
        self.expanded = false;
    }

    pub(super) fn dock_back(&mut self, tool: Tool) {
        if !self.windows.contains(tool) {
            return;
        }
        self.windows = match self.windows {
            Windows::None => return,
            Windows::One { top, .. } => {
                self.top = self.open.then_some(top);
                Windows::None
            }
            Windows::Both { top } => Windows::One {
                tool: tool.other(),
                top,
            },
        };
        self.open = true;
        self.expanded = false;
    }
}

impl Tool {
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
        paint: &mut impl FnMut(&mut Ui, Self) -> Option<ContextEvent>,
    ) -> Option<ContextEvent> {
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{} · Reviewable", self.name()))
            .with_inner_size([500., 660.])
            .with_min_inner_size([300., 280.]);
        ctx.show_viewport_immediate(self.viewport(), builder, |ui, class| {
            if class == egui::ViewportClass::Immediate
                && ui.input(|i| i.viewport().close_requested())
            {
                return Some(ContextEvent::DockBack(self));
            }
            super::widgets::style(ui);
            let action = egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .inner_margin(egui::Margin::symmetric(CONTEXT_PAD, 7))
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
            (Tool::Ai, "sparkle", "AI · Conversations"),
        ] {
            let detached = state.windows.contains(tool);
            let active = detached
                || state.open
                    && (state.top.is_some() || state.windows.sidebar(selected) == Some(tool));
            let button = egui::Button::new(kit::icon_control(icon, tool.name(), 19.))
                .min_size(egui::Vec2::splat(32.))
                .frame(false)
                .sense(if state.windows == Windows::None {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                });
            let tip = if detached {
                format!("Focus {} window", tool.name())
            } else if state.windows == Windows::None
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
                        state.windows.sidebar(selected).unwrap_or(selected),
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
    target: impl FnOnce(Tool, egui::Pos2) -> (Rect, Option<ContextEvent>),
) -> Option<ContextEvent> {
    let tool = *egui::DragAndDrop::payload::<Tool>(ui.ctx())?;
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
    state: ContextUiState,
    selected: Tool,
    mut paint: impl FnMut(&mut Ui, Tool) -> Option<ContextEvent>,
) -> Option<ContextEvent> {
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
        && let Some(selected) = state.windows.sidebar(selected)
    {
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
                event = Some(ContextEvent::DockRatio(size / height));
            }
        } else {
            pane(selected, body);
        }
        if !state.expanded && state.windows == Windows::None {
            event = drop_target(ui, body, |tool, pos| {
                if state.top.is_none() && selected == tool {
                    (body, None)
                } else if pos.y < divider.center().y {
                    (upper, Some(ContextEvent::Stack(tool)))
                } else {
                    (lower, Some(ContextEvent::Stack(tool.other())))
                }
            })
            .or(event);
        }
    } else if !state.open && state.windows == Windows::None {
        event = drop_target(ui, area, |tool, _| (area, Some(ContextEvent::Show(tool)))).or(event);
    }
    for tool in [Tool::Context, Tool::Ai] {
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

#[cfg(test)]
mod tests {
    use super::{ContextUiState, Tool};
    use crate::ui::context::panel::{ContextProps, show};
    use egui::{Event, Pos2, pos2};

    fn panel_frame(
        ctx: &egui::Context,
        state: &mut ContextUiState,
        width: f32,
        events: Vec<Event>,
    ) -> Vec<(String, Pos2)> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(width, 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                for event in show(
                    ui,
                    *state,
                    &ContextProps {
                        repo: None,
                        editor_symbol: None,
                    },
                )
                .events
                {
                    state.on_event(&event);
                }
            },
        );
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    }

    #[test]
    fn only_the_hovered_title_bar_shows_controls() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = ContextUiState {
            top: Some(Tool::Ai),
            ..Default::default()
        };
        let mut frame = |events| panel_frame(&ctx, &mut state, 800., events);
        let idle = frame(vec![]);
        for title in ["AI", "Context"] {
            let heading = idle.iter().find(|(text, _)| text == title).unwrap();
            let hovered = frame(vec![Event::PointerMoved(pos2(300., heading.1.y))]);
            assert!(hovered.contains(heading), "heading shifted on hover");
            frame(vec![Event::PointerGone]);
            // Allow the same fade-out interval as other contextual actions.
            for _ in 0..10 {
                frame(vec![]);
            }
            let away = frame(vec![]);
            for name in ["arrow-square-out", "corners-out", "x"] {
                let glyph = crate::ui::kit::phosphor_icon(name).unwrap().0;
                assert!(
                    !idle
                        .iter()
                        .chain(&away)
                        .any(|(text, _)| text.contains(glyph)),
                    "{name} visible outside the title bar: {idle:?} {away:?}"
                );
                let mut icons = hovered.iter().filter(|(text, _)| text.contains(glyph));
                assert!((icons.next().unwrap().1.y - heading.1.y).abs() < 5.);
                assert!(icons.next().is_none());
            }
            assert!(
                !idle
                    .iter()
                    .chain(&hovered)
                    .any(|(text, _)| text == "History")
            );
        }
    }

    #[test]
    fn detached_tools_show_only_the_dock_icon_on_hover() {
        let glyph = crate::ui::kit::phosphor_icon("arrow-square-in").unwrap().0;
        for tool in [Tool::Ai, Tool::Context] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut state = ContextUiState::default();
            state.pop_out(tool);
            let mut frame = |events| panel_frame(&ctx, &mut state, 400., events);
            // The embedded test viewport measures its contents on the first frame.
            frame(vec![]);
            let idle = frame(vec![]);
            assert!(!idle.iter().any(|(text, _)| text.contains(glyph)));
            let title = idle
                .iter()
                .find(|(text, _)| text == tool.name())
                .expect("detached title")
                .1;
            let hovered = frame(vec![Event::PointerMoved(title)]);
            let icon = glyph.to_string();
            assert!(hovered.iter().any(|(text, _)| text == &icon), "{hovered:?}");
            assert!(
                !hovered
                    .iter()
                    .any(|(text, _)| text.contains("Dock back") || text == "History")
            );
        }
    }

    #[test]
    fn expanding_either_panel_uses_the_whole_window_and_restores_the_stack() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = ContextUiState {
            top: Some(Tool::Ai),
            dock_ratio: 0.4,
            ..Default::default()
        };
        let mut frame = |events| panel_frame(&ctx, &mut state, 800., events);
        let mut press = |icon: &str, index: usize| {
            let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0;
            let title = frame(vec![])
                .into_iter()
                .filter(|(s, _)| s == "AI" || s == "Context")
                .nth(index)
                .expect("panel title")
                .1;
            let pos = frame(vec![Event::PointerMoved(title)])
                .into_iter()
                .find(|(s, pos)| s.contains(glyph) && (pos.y - title.y).abs() < 5.)
                .expect("panel control")
                .1;
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            frame(vec![])
                .into_iter()
                .filter(|(s, _)| s == "Context" || s == "AI")
                .collect::<Vec<_>>()
        };
        for (index, title) in [(0, "AI"), (1, "Context")] {
            let expanded = press("corners-out", index);
            assert_eq!(
                expanded.len(),
                1,
                "Only {title} should be visible: {expanded:?}"
            );
            assert_eq!(expanded[0].0, title);
            assert!(expanded[0].1.y < 50.);
            let restored = press("corners-in", 0);
            assert_eq!(restored[0].0, "AI");
            assert_eq!(restored[1].0, "Context");
            assert!((320.0..360.0).contains(&restored[1].1.y));
        }
    }

    #[test]
    fn detaching_both_tools_returns_each_once_and_restores_the_split() {
        use super::{ContextEvent, Windows};
        for first in [Tool::Ai, Tool::Context] {
            for returning in [Tool::Context, Tool::Ai] {
                let mut state = ContextUiState {
                    top: Some(Tool::Ai),
                    expanded: true,
                    dock_ratio: 0.62,
                    ..Default::default()
                };
                state.on_event(&ContextEvent::PopOut(first));
                assert!(state.open && !state.expanded);
                assert_eq!(state.windows.sidebar(first), Some(first.other()));
                state.on_event(&ContextEvent::PopOut(first.other()));
                assert!(!state.open);
                assert_eq!(state.windows.sidebar(first), None);
                state.on_event(&ContextEvent::DockBack(returning));
                assert!(state.open && state.top.is_none());
                assert_eq!(state.windows.sidebar(returning.other()), Some(returning));
                state.on_event(&ContextEvent::DockBack(returning.other()));
                assert_eq!(state.windows, Windows::None);
                assert_eq!(state.top, Some(Tool::Ai));
                assert!((state.dock_ratio - 0.62).abs() < 0.01);
            }
        }
    }

    #[test]
    fn dragging_the_only_heading_preserves_the_panel_without_selecting_text() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = ContextUiState::default();
        let mut frame = |events| panel_frame(&ctx, &mut state, 400., events);
        let start = frame(vec![])
            .into_iter()
            .find(|(text, _)| text == "Context")
            .expect("Context header")
            .1;
        let end = pos2(160., 660.);
        frame(vec![Event::PointerMoved(start)]);
        frame(vec![Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![Event::PointerMoved(end)]);
        assert!(
            !ctx.plugin::<egui::text_selection::LabelSelectionState>()
                .lock()
                .has_selection(),
            "dragging the heading selected text"
        );
        frame(vec![Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(state.open && state.top.is_none());
        super::super::with(&ctx, |s| {
            assert!(s.chat_and_notes.tool_tabs.chats.is_empty());
            assert_eq!(s.chat_and_notes.tool_tabs.tool(), Tool::Context);
        });
    }

    #[test]
    fn drop_preview_and_release_agree_for_single_and_stacked_tools() {
        use super::ContextEvent;
        for selected in [Tool::Context, Tool::Ai] {
            for (dragged, top, y, expected) in [
                (selected, None, 120., None),
                (selected, None, 680., None),
                (selected.other(), None, 120., Some(selected.other())),
                (selected.other(), None, 680., Some(selected)),
                (selected, Some(selected), 680., Some(selected.other())),
            ] {
                let ctx = egui::Context::default();
                crate::ui::kit::install_fonts(&ctx);
                let state = ContextUiState {
                    top,
                    ..Default::default()
                };
                let pos = pos2(160., y);
                let frame = |pressed| {
                    let mut event = None;
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(400., 800.),
                        )),
                        events: vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    };
                    let output = ctx.run_ui(input, |ui| {
                        egui::DragAndDrop::set_payload(&ctx, dragged);
                        event = super::show(ui, state, selected, |_, _| None);
                    });
                    let preview = output
                        .shapes
                        .iter()
                        .rev()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r)
                                if r.rect.width() > 300. && r.stroke.width > 0. =>
                            {
                                Some(r.rect)
                            }
                            _ => None,
                        })
                        .expect("drop preview");
                    output.drop_without_applying_deltas();
                    (preview, event)
                };
                let (preview, pending) = frame(true);
                assert!(pending.is_none());
                assert!(preview.contains(pos));
                assert_eq!(
                    preview.contains(pos2(pos.x, 800. - y)),
                    expected.is_none(),
                    "{selected:?} dragging {dragged:?}: {preview:?}"
                );
                assert_eq!(frame(false).1, expected.map(ContextEvent::Stack));
            }
        }
    }

    #[test]
    fn settings_keeps_both_tools_when_an_inspection_gets_focus() {
        let ctx = egui::Context::default();
        let mut app = crate::ui::ReviewApp::new(None);
        app.tabs.active_mut().view = crate::shell::InternalPage::Settings.snapshot();
        super::super::with(&ctx, |s| {
            s.chat_and_notes.tool_tabs.create();
            s.chat_and_notes
                .tool_tabs
                .select(super::super::ToolTab::References);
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
            panel_frame(&ctx, &mut state, 400., events);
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
            s.chat_and_notes
                .tool_tabs
                .select(super::super::ToolTab::References);
        });
        let ai = pos2(380., 60.);
        assert_eq!(drag(ai, pos2(150., 150.)).top, Some(Tool::Ai));
        super::super::with(&ctx, |s| {
            s.chat_and_notes.tool_tabs.chats[0].input.text = "unfinished".into();
        });
        assert_eq!(drag(ai, pos2(150., 640.)).top, Some(Tool::Context));
        let resized = drag(pos2(180., 400.), pos2(180., 540.));
        assert!(resized.dock_ratio > 0.65 && (resized.stack_ratio - 0.5).abs() < 0.01);
        // The point lies below the column midpoint but above the resized divider.
        assert_eq!(drag(ai, pos2(150., 480.)).top, Some(Tool::Ai));
        assert_eq!(drag(ai, ai).top, None);
        super::super::with(&ctx, |s| {
            assert_eq!(
                s.chat_and_notes.tool_tabs.selected_tool_tab,
                super::super::ToolTab::References
            );
        });
        let context = pos2(380., 22.);
        assert_eq!(drag(context, pos2(160., 670.)).top, None);
        assert!(!drag(context, context).open);
        let reopened = drag(ai, pos2(380., 640.));
        assert!(reopened.open && reopened.top.is_none());
        assert!(!drag(ai, ai).open);
        assert!(drag(ai, ai).open);
        super::super::with(&ctx, |s| {
            assert_eq!(s.chat_and_notes.tool_tabs.chats.len(), 1);
            assert_eq!(s.chat_and_notes.tool_tabs.chats[0].input.text, "unfinished");
            assert_eq!(s.chat_and_notes.tool_tabs.tool(), Tool::Ai);
        });
    }
}
