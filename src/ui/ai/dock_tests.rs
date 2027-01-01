use crate::ui::inspection::{InspectionProps, show};
use crate::ui::tool_dock::{DockTool, ToolDockState};
use egui::{Event, Pos2, pos2};

fn panel_frame(
    ctx: &egui::Context,
    state: &mut ToolDockState,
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
            if let Some(event) = show(
                ui,
                *state,
                &InspectionProps {
                    repo: None,
                    editor_symbol: None,
                },
            )
            .dock_event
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
    let mut state = ToolDockState {
        top: Some(DockTool::Ai),
        ..Default::default()
    };
    let mut frame = |events| panel_frame(&ctx, &mut state, 800., events);
    let idle = frame(vec![]);
    for title in ["AI", "Inspection"] {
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
    for tool in [DockTool::Ai, DockTool::Inspection] {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut state = ToolDockState::default();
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
    let mut state = ToolDockState {
        top: Some(DockTool::Ai),
        top_tool_height_share: 0.4,
        ..Default::default()
    };
    let mut frame = |events| panel_frame(&ctx, &mut state, 800., events);
    let mut press = |icon: &str, index: usize| {
        let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0;
        let title = frame(vec![])
            .into_iter()
            .filter(|(s, _)| s == "AI" || s == "Inspection")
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
            .filter(|(s, _)| s == "Inspection" || s == "AI")
            .collect::<Vec<_>>()
    };
    for (index, title) in [(0, "AI"), (1, "Inspection")] {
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
        assert_eq!(restored[1].0, "Inspection");
        assert!((320.0..360.0).contains(&restored[1].1.y));
    }
}

#[test]
fn detaching_both_tools_returns_each_once_and_restores_the_split() {
    use crate::ui::tool_dock::{DetachedTools, ToolDockEvent};
    for first in [DockTool::Ai, DockTool::Inspection] {
        for returning in [DockTool::Inspection, DockTool::Ai] {
            let mut state = ToolDockState {
                top: Some(DockTool::Ai),
                expanded: true,
                top_tool_height_share: 0.62,
                ..Default::default()
            };
            state.on_event(&ToolDockEvent::PopOut(first));
            assert!(state.open && !state.expanded);
            assert_eq!(state.windows.docked(first), Some(first.other()));
            state.on_event(&ToolDockEvent::PopOut(first.other()));
            assert!(!state.open);
            assert_eq!(state.windows.docked(first), None);
            state.on_event(&ToolDockEvent::DockBack(returning));
            assert!(state.open && state.top.is_none());
            assert_eq!(state.windows.docked(returning.other()), Some(returning));
            state.on_event(&ToolDockEvent::DockBack(returning.other()));
            assert_eq!(state.windows, DetachedTools::None);
            assert_eq!(state.top, Some(DockTool::Ai));
            assert!((state.top_tool_height_share - 0.62).abs() < 0.01);
        }
    }
}

#[test]
fn dragging_the_only_heading_preserves_the_panel_without_selecting_text() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut state = ToolDockState::default();
    let mut frame = |events| panel_frame(&ctx, &mut state, 400., events);
    let start = frame(vec![])
        .into_iter()
        .find(|(text, _)| text == "Inspection")
        .expect("Inspection header")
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
    super::with(&ctx, |s| {
        assert!(s.chat_and_notes.tool_tabs.chats.is_empty());
        assert_eq!(s.chat_and_notes.tool_tabs.tool(), DockTool::Inspection);
    });
}

#[test]
fn drop_preview_and_release_agree_for_single_and_stacked_tools() {
    use crate::ui::tool_dock::ToolDockEvent;
    for selected in [DockTool::Inspection, DockTool::Ai] {
        for (dragged, top, y, expected) in [
            (selected, None, 120., None),
            (selected, None, 680., None),
            (selected.other(), None, 120., Some(selected.other())),
            (selected.other(), None, 680., Some(selected)),
            (selected, Some(selected), 680., Some(selected.other())),
        ] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let state = ToolDockState {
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
                    event = crate::ui::tool_dock::show(ui, state, selected, |_, _| None);
                });
                let preview = output
                    .shapes
                    .iter()
                    .rev()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.rect.width() > 300. && r.stroke.width > 0. => {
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
            assert_eq!(frame(false).1, expected.map(ToolDockEvent::Stack));
        }
    }
}

#[test]
fn settings_keeps_both_tools_when_an_inspection_gets_focus() {
    let ctx = egui::Context::default();
    let mut app = crate::ui::ReviewApp::new(None);
    app.tabs.active_mut().view = crate::shell::InternalPage::Settings.snapshot();
    super::with(&ctx, |s| {
        s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes
            .tool_tabs
            .select(super::ToolTab::References);
    });
    app.tool_dock.top = Some(DockTool::Inspection);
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
        for title in ["Inspection", "Chat 1"] {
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
    let mut state = ToolDockState::default();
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
    super::with(&ctx, |s| {
        s.chat_and_notes
            .tool_tabs
            .select(super::ToolTab::References);
    });
    let ai = pos2(380., 60.);
    assert_eq!(drag(ai, pos2(150., 150.)).top, Some(DockTool::Ai));
    super::with(&ctx, |s| {
        s.chat_and_notes.tool_tabs.chats[0].input.text = "unfinished".into();
    });
    assert_eq!(drag(ai, pos2(150., 640.)).top, Some(DockTool::Inspection));
    let resized = drag(pos2(180., 400.), pos2(180., 540.));
    assert!(
        resized.top_tool_height_share > 0.65
            && (resized.inspection.after_inspection_height_share - 0.5).abs() < 0.01
    );
    // The point lies below the column midpoint but above the resized divider.
    assert_eq!(drag(ai, pos2(150., 480.)).top, Some(DockTool::Ai));
    assert_eq!(drag(ai, ai).top, None);
    super::with(&ctx, |s| {
        assert_eq!(
            s.chat_and_notes.tool_tabs.selected_tool_tab,
            super::ToolTab::References
        );
    });
    let inspect_button = pos2(380., 22.);
    assert_eq!(drag(inspect_button, pos2(160., 670.)).top, None);
    assert!(!drag(inspect_button, inspect_button).open);
    let reopened = drag(ai, pos2(380., 640.));
    assert!(reopened.open && reopened.top.is_none());
    assert!(!drag(ai, ai).open);
    assert!(drag(ai, ai).open);
    super::with(&ctx, |s| {
        assert_eq!(s.chat_and_notes.tool_tabs.chats.len(), 1);
        assert_eq!(s.chat_and_notes.tool_tabs.chats[0].input.text, "unfinished");
        assert_eq!(s.chat_and_notes.tool_tabs.tool(), DockTool::Ai);
    });
}
