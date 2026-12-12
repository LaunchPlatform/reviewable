//! The floating toolbar over a hovered symbol: call path and/or references.

/// Which actions the hover toolbar offers for the hovered symbol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum HoverToolbarActions {
    /// No toolbar (unresolved, ambiguous, or inside a comment/string).
    #[default]
    None,
    /// Non-function symbol (variable, parameter, type, constant, field): references only.
    References,
    /// Function symbol: call path and references.
    CallPathAndReferences,
}

impl HoverToolbarActions {
    pub(in crate::ui) const fn has_any(self) -> bool {
        !matches!(self, Self::None)
    }

    pub(in crate::ui) const fn has_call_path(self) -> bool {
        matches!(self, Self::CallPathAndReferences)
    }

    pub(in crate::ui) const fn has_references(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Where the name sits and where the bar painted last frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct HoverToolbarProps {
    /// Screen rect of the hovered name.
    pub token: egui::Rect,
    /// Toolbar rect from the previous frame, if it was open.
    pub previous: Option<egui::Rect>,
    /// Actions offered for this symbol.
    pub actions: HoverToolbarActions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum HoverToolbarEvent {
    CallPath,
    References,
}

pub(in crate::ui) struct HoverToolbarReport {
    /// Painted rect. The host keeps it as `previous` for the next frame.
    pub rect: egui::Rect,
    pub event: Option<HoverToolbarEvent>,
}

pub(in crate::ui) fn show(ui: &egui::Ui, props: &HoverToolbarProps) -> HoverToolbarReport {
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
                ui.horizontal(|ui| {
                    if props.actions.has_call_path()
                        && ui
                            .button("Call path to here")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        event = Some(HoverToolbarEvent::CallPath);
                    }
                    if props.actions.has_references()
                        && ui
                            .button("References")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        event = Some(HoverToolbarEvent::References);
                    }
                });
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
    use super::HoverToolbarActions;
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
            report = Some(super::show(ui, props));
        });
        output.drop_without_applying_deltas();
        report.expect("painted")
    }

    #[test]
    fn clicking_call_path_and_references_reports_each_and_keeps_the_rect() {
        let ctx = egui::Context::default();
        let token = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(60.0, 18.0));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            actions: HoverToolbarActions::CallPathAndReferences,
        };
        let _ = frame(&ctx, 0.0, Vec::new(), &props);
        let first = frame(&ctx, 0.05, Vec::new(), &props);
        assert!(first.rect.bottom() <= token.top());
        assert_eq!(first.event, None);
        props.previous = Some(first.rect);

        let left_btn = egui::pos2(first.rect.left() + 24.0, first.rect.center().y);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(&ctx, 0.1, vec![egui::Event::PointerMoved(left_btn)], &props);
        let _ = frame(&ctx, 0.2, vec![press(left_btn, true)], &props);
        let clicked = frame(&ctx, 0.3, vec![press(left_btn, false)], &props);
        assert_eq!(clicked.event, Some(HoverToolbarEvent::CallPath));
        assert_eq!(clicked.rect, first.rect);

        let right_btn = egui::pos2(first.rect.right() - 24.0, first.rect.center().y);
        let _ = frame(
            &ctx,
            0.4,
            vec![egui::Event::PointerMoved(right_btn)],
            &props,
        );
        let _ = frame(&ctx, 0.5, vec![press(right_btn, true)], &props);
        let clicked_refs = frame(&ctx, 0.6, vec![press(right_btn, false)], &props);
        assert_eq!(clicked_refs.event, Some(HoverToolbarEvent::References));
        assert_eq!(clicked_refs.rect, first.rect);
    }

    #[test]
    fn references_only_toolbar_reports_references_and_is_narrower() {
        let ctx = egui::Context::default();
        let token = egui::Rect::from_min_size(egui::pos2(200.0, 300.0), egui::vec2(60.0, 18.0));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            actions: HoverToolbarActions::References,
        };
        let _ = frame(&ctx, 0.0, Vec::new(), &props);
        let first = frame(&ctx, 0.05, Vec::new(), &props);
        props.previous = Some(first.rect);

        let at = first.rect.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(&ctx, 0.1, vec![egui::Event::PointerMoved(at)], &props);
        let _ = frame(&ctx, 0.2, vec![press(true)], &props);
        let clicked = frame(&ctx, 0.3, vec![press(false)], &props);
        assert_eq!(clicked.event, Some(HoverToolbarEvent::References));
    }
}
