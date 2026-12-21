//! The floating toolbar over a hovered name.

/// Each action depends on the hovered occurrence. For example, a module
/// keyword can have a definition without a reference list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct ToolbarOffer {
    pub calls: bool,
    pub references: bool,
    pub definition: bool,
}

impl ToolbarOffer {
    pub(super) fn is_empty(self) -> bool {
        !self.calls && !self.references && !self.definition
    }
}

/// Where the name sits and where the bar painted last frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct HoverToolbarProps {
    /// Screen rect of the hovered name.
    pub token: egui::Rect,
    /// Toolbar rect from the previous frame, if it was open.
    pub previous: Option<egui::Rect>,
    pub offer: ToolbarOffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum HoverToolbarEvent {
    CallPath,
    References,
    Definition,
}

pub(in crate::ui) struct HoverToolbarReport {
    /// Painted rect. The host keeps it as `previous` for the next frame.
    pub rect: egui::Rect,
    pub event: Option<HoverToolbarEvent>,
}

pub(in crate::ui) fn show(
    ui: &egui::Ui,
    props: &HoverToolbarProps,
    signature: Option<&str>,
) -> HoverToolbarReport {
    let ctx = ui.ctx();
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let (pos, pivot) = toolbar_pose(props.token, ctx.viewport_rect(), props.previous, pointer);
    let mut event = None;
    let shown = egui::Area::new(ui.make_persistent_id("hover-toolbar"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .pivot(pivot)
        .movable(false)
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // Grow away from the token so a late result cannot displace a button.
                let above = props
                    .previous
                    .map_or(pivot == egui::Align2::LEFT_BOTTOM, |bar| {
                        bar.bottom() <= props.token.top()
                    });
                let type_row = |ui: &mut egui::Ui| {
                    if let Some(text) = signature {
                        let width = (ctx.viewport_rect().width() - 32.0).clamp(80.0, 480.0);
                        ui.scope(|ui| {
                            ui.set_max_width(width);
                            let code = egui::RichText::new(text)
                                .monospace()
                                .color(ui.visuals().strong_text_color());
                            ui.add(egui::Label::new(code).truncate());
                        });
                    }
                };
                if above {
                    type_row(ui);
                }
                if !props.offer.is_empty() {
                    ui.horizontal(|ui| {
                        if props.offer.calls && ui.button("Call path to here").clicked() {
                            event = Some(HoverToolbarEvent::CallPath);
                        }
                        if props.offer.references && ui.button("References").clicked() {
                            event = Some(HoverToolbarEvent::References);
                        }
                        if props.offer.definition && ui.button("Definition").clicked() {
                            event = Some(HoverToolbarEvent::Definition);
                        }
                    });
                }
                if !above {
                    type_row(ui);
                }
            });
        });
    HoverToolbarReport {
        rect: shown.response.rect,
        event,
    }
}

/// Where the toolbar paints.
///
/// A pointer that is already on the bar keeps that rect. A wheel can then
/// scroll the code without sliding the bar off the pointer, which would
/// dismiss it on the next frame. The symbol token still moves with the code.
/// Once the pointer leaves the bar, the bar anchors to the token again.
pub(in crate::ui) fn toolbar_pose(
    token: egui::Rect,
    screen: egui::Rect,
    bar: Option<egui::Rect>,
    pointer: Option<egui::Pos2>,
) -> (egui::Pos2, egui::Align2) {
    if let Some(bar) = bar
        && pointer.is_some_and(|pos| bar.contains(pos))
    {
        return (bar.left_top(), egui::Align2::LEFT_TOP);
    }
    toolbar_anchor(token, screen)
}

/// Top-left of the hover toolbar, just above or below the symbol.
pub(in crate::ui) fn toolbar_anchor(
    token: egui::Rect,
    screen: egui::Rect,
) -> (egui::Pos2, egui::Align2) {
    if token.top() > screen.top() + 52.0 {
        (
            token.left_top() + egui::vec2(0.0, -2.0),
            egui::Align2::LEFT_BOTTOM,
        )
    } else {
        (
            token.left_bottom() + egui::vec2(0.0, 2.0),
            egui::Align2::LEFT_TOP,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::HoverToolbarEvent;
    use super::HoverToolbarProps;

    fn frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
        props: &HoverToolbarProps,
    ) -> super::HoverToolbarReport {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut report = None;
        let output = ctx.run_ui(input, |ui| {
            report = Some(super::show(ui, props, None));
        });
        output.drop_without_applying_deltas();
        report.expect("painted")
    }

    #[test]
    fn type_is_visible_without_navigation_actions() {
        let ctx = egui::Context::default();
        let props = HoverToolbarProps {
            token: egui::Rect::from_min_size(egui::pos2(110.0, 150.0), egui::vec2(40.0, 16.0)),
            previous: None,
            offer: super::ToolbarOffer::default(),
        };
        for _ in 0..3 {
            let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let report = super::show(ui, &props, Some("let item: i32"));
                assert!(report.rect.width() > 60.0);
                assert!(report.event.is_none());
            });
            out.drop_without_applying_deltas();
        }
    }

    #[test]
    fn clicking_call_path_reports_it_and_keeps_the_rect() {
        let ctx = egui::Context::default();
        let token = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(60.0, 18.0));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            offer: super::ToolbarOffer {
                calls: true,
                references: true,
                definition: true,
            },
        };
        let _ = frame(&ctx, 0.0, Vec::new(), &props);
        let first = frame(&ctx, 0.05, Vec::new(), &props);
        assert!(first.rect.bottom() <= token.top());
        assert_eq!(first.event, None);
        props.previous = Some(first.rect);
        let at = egui::pos2(first.rect.left() + 24.0, first.rect.center().y);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(&ctx, 0.1, vec![egui::Event::PointerMoved(at)], &props);
        let _ = frame(&ctx, 0.2, vec![press(true)], &props);
        let clicked = frame(&ctx, 0.3, vec![press(false)], &props);
        assert_eq!(clicked.event, Some(HoverToolbarEvent::CallPath));
        assert_eq!(clicked.rect, first.rect);
    }

    #[test]
    fn references_and_definition_can_each_be_the_only_button() {
        use super::ToolbarOffer;
        assert_single_action(
            ToolbarOffer {
                references: true,
                ..Default::default()
            },
            HoverToolbarEvent::References,
        );
        assert_single_action(
            ToolbarOffer {
                definition: true,
                ..Default::default()
            },
            HoverToolbarEvent::Definition,
        );
    }

    fn assert_single_action(offer: super::ToolbarOffer, expected: HoverToolbarEvent) {
        let ctx = egui::Context::default();
        let token = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(60.0, 18.0));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            offer,
        };
        let _ = frame(&ctx, 0.0, Vec::new(), &props);
        let first = frame(&ctx, 0.05, Vec::new(), &props);
        props.previous = Some(first.rect);
        let at = egui::pos2(first.rect.left() + 24.0, first.rect.center().y);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(&ctx, 0.1, vec![egui::Event::PointerMoved(at)], &props);
        let _ = frame(&ctx, 0.2, vec![press(true)], &props);
        let clicked = frame(&ctx, 0.3, vec![press(false)], &props);
        assert_eq!(clicked.event, Some(expected));
    }
}
