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
    TypeDefinition(usize),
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
    signature: Option<&crate::analysis::hover::Info>,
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
                let links =
                    signature.is_some_and(|info| info.targets.first().is_some_and(|t| t.primary));
                let actions = links || !props.offer.is_empty();
                let mut divider = None;
                if let Some(info) = signature {
                    ui.set_max_width((ctx.viewport_rect().width() - 32.).clamp(80., 480.));
                    if let Some(module) = &info.module {
                        ui.label(egui::RichText::new(module).small().weak());
                    }
                    event = header(ui, info);
                    if actions {
                        // Use the final content width so short signatures stay compact.
                        ui.add_space(2.);
                        divider = Some(ui.cursor().top());
                        ui.add_space(5.);
                    }
                }
                if actions {
                    ui.horizontal_wrapped(|ui| {
                        if props.offer.calls && ui.button("Call path to here").clicked() {
                            event = Some(HoverToolbarEvent::CallPath);
                        }
                        if props.offer.references && ui.button("References").clicked() {
                            event = Some(HoverToolbarEvent::References);
                        }
                        if props.offer.definition && ui.button("Definition").clicked() {
                            event = Some(HoverToolbarEvent::Definition);
                        }
                        if links
                            && ui
                                .button("Type definition")
                                .on_hover_text("Ctrl/Cmd + Shift + click a Rust name")
                                .clicked()
                        {
                            event = Some(HoverToolbarEvent::TypeDefinition(0));
                        }
                    });
                }
                if let Some(y) = divider {
                    ui.painter().hline(
                        ui.min_rect().x_range(),
                        y,
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                }
            });
        });
    HoverToolbarReport {
        rect: shown.response.rect,
        event,
    }
}

fn header(ui: &mut egui::Ui, info: &crate::analysis::hover::Info) -> Option<HoverToolbarEvent> {
    use crate::highlight::TokenKind;
    let mut event = None;
    let shade = super::appearance::Shade::current(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let mut start = 0;
        while start < info.text.len() {
            let rest = &info.text[start..];
            let len = rest
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            let end = start
                + if len == 0 {
                    rest.chars().next().map_or(1, char::len_utf8)
                } else {
                    len
                };
            let part = &info.text[start..end];
            let kind = info
                .tokens
                .iter()
                .find(|span| crate::idx(span.start) <= start && end <= crate::idx(span.end))
                .map(|span| span.kind);
            let target = info
                .targets
                .iter()
                .position(|t| t.name == part)
                .filter(|_| !matches!(kind, Some(TokenKind::String | TokenKind::Comment)));
            let mut code = egui::RichText::new(part).monospace();
            if let Some(k) = kind {
                code = code.color(super::text_view::token_color(k, shade));
            }
            if let Some(i) = target {
                let link = ui
                    .add(
                        egui::Label::new(
                            code.color(super::text_view::token_color(TokenKind::Type, shade))
                                .underline(),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    event = Some(HoverToolbarEvent::TypeDefinition(i));
                }
            } else {
                ui.add(egui::Label::new(code).selectable(false));
            }
            start = end;
        }
    });
    event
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
    fn nested_type_link_emits_its_own_destination() {
        use crate::analysis::hover::{Info, Target};
        let ctx = egui::Context::default();
        let info = Info {
            text: "Result<User, Error>".into(),
            targets: ["Result", "User", "Error"]
                .map(|name| Target {
                    name: name.into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        let mut at = egui::Pos2::ZERO;
        let mut event = None;
        for frame in 0..4 {
            let events = match frame {
                0 => vec![],
                1 => vec![egui::Event::PointerMoved(at)],
                _ => vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 2,
                    modifiers: egui::Modifiers::COMMAND,
                }],
            };
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let width = ui
                        .painter()
                        .layout_no_wrap(
                            "Result<Us".into(),
                            egui::TextStyle::Monospace.resolve(ui.style()),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x;
                    at = ui.cursor().min + egui::vec2(width, 8.);
                    event = super::header(ui, &info);
                },
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(event, Some(HoverToolbarEvent::TypeDefinition(1)));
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
                let report = super::show(ui, &props, Some(&"let item: i32".into()));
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
