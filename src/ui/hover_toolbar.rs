//! The floating toolbar over a hovered name.

pub(in crate::ui) use crate::analysis::interaction::{Actions as ToolbarOffer, ExplainTarget};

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
    Retry,
    Dependencies(DependencyAction),
    TypeDefinition(usize),
    Explain(ExplainTarget),
    CallPath,
    References,
    Definition,
}

pub(in crate::ui) struct HoverToolbarReport {
    /// Painted rect. The host keeps it as `previous` for the next frame.
    pub rect: egui::Rect,
    pub event: Option<HoverToolbarEvent>,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum Header<'a> {
    Project(super::type_hover::Phase),
    Unavailable,
    Dependencies {
        confirm: bool,
        offer: crate::analysis::recovery::Offer,
    },
    Loading,
    Ready(&'a crate::analysis::hover::Info),
    RetryNavigation(Option<&'a crate::analysis::hover::Info>),
}

impl<'a> Header<'a> {
    fn action(self) -> Option<HoverToolbarEvent> {
        match self {
            Self::Unavailable => Some(HoverToolbarEvent::Retry),
            Self::Ready(info) | Self::RetryNavigation(Some(info))
                if info.targets.first().is_some_and(|t| t.primary) =>
            {
                Some(HoverToolbarEvent::TypeDefinition(0))
            }
            _ => None,
        }
    }

    pub(super) fn info(self) -> Option<&'a crate::analysis::hover::Info> {
        if let Self::Ready(info) | Self::RetryNavigation(Some(info)) = self {
            Some(info)
        } else {
            None
        }
    }
}

const UNAVAILABLE_HINT: &str =
    "Check the language server and project dependencies. For Rust, also check rust-src.";

pub(in crate::ui) fn show(
    ui: &egui::Ui,
    props: &HoverToolbarProps,
    signature: Option<Header<'_>>,
) -> HoverToolbarReport {
    let ctx = ui.ctx();
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let id = ui.make_persistent_id("hover-toolbar");
    let screen = ctx.content_rect();
    let pivot_id = id.with("pivot");
    let previous_pivot = ctx
        .data(|d| d.get_temp::<egui::Align2>(pivot_id))
        .unwrap_or(egui::Align2::LEFT_TOP);
    let reveal = id.with("reveal");
    // A linked target can arrive after the preview has finished expanding.
    // Sample once so local measurement and painting agree on its width.
    let linked = matches!(
        signature.and_then(Header::action),
        Some(HoverToolbarEvent::TypeDefinition(_))
    );
    let duration = if linked && props.previous.is_some() && props.offer.has_actions() {
        ui.style().animation_time
    } else {
        0.
    };
    let progress = ctx.animate_value_with_time(id.with("type-action"), f32::from(linked), duration);
    let progress = egui::emath::easing::quadratic_out(progress);
    // Measure just this popup before placing it. Asking egui to discard the
    // viewport on every change of animated size would rerun the entire app.
    let mut measure = egui::Ui::new(
        ctx.clone(),
        id.with("measure"),
        egui::UiBuilder::new().max_rect(screen).invisible(),
    );
    let _ = contents(
        &mut measure,
        reveal,
        props,
        signature,
        previous_pivot,
        progress,
    );
    let size = measure.min_size();
    let (pos, pivot) = toolbar_pose(
        props.token,
        screen,
        props.previous,
        pointer,
        size.y,
        previous_pivot,
    );
    ctx.data_mut(|d| d.insert_temp(pivot_id, pivot));
    // Use a top-left Area so neither the pivot nor the screen clamp depends
    // on the cached size from the previous animation frame.
    // Round the outer limit inward before egui snaps the origin to pixels.
    let scale = ctx.pixels_per_point();
    let limit = ((screen.max - size) * scale).floor() / scale;
    let origin = pivot.anchor_size(pos, size).min.min(limit).max(screen.min);
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .default_size(size)
        .fixed_pos(origin)
        .constrain(false)
        .movable(false)
        .interactable(true)
        .show(ctx, |ui| {
            if ui.is_sizing_pass() {
                // egui hides a new Area during its initial sizing pass.
                ui.set_min_size(size);
                ctx.request_discard("initialize hover toolbar");
                return None;
            }
            ui.set_max_width(size.x);
            contents(ui, reveal, props, signature, pivot, progress)
        });
    HoverToolbarReport {
        rect: shown.response.rect,
        event: shown.inner,
    }
}

fn contents(
    ui: &mut egui::Ui,
    id: egui::Id,
    props: &HoverToolbarProps,
    signature: Option<Header<'_>>,
    pivot: egui::Align2,
    progress: f32,
) -> Option<HoverToolbarEvent> {
    let ctx = ui.ctx().clone();
    let pointer = ctx.input(|input| input.pointer.hover_pos());
    let below = pivot == egui::Align2::LEFT_TOP;
    let type_action = signature.and_then(Header::action);
    let mut event = None;
    let frame = egui::Frame::popup(ui.style());
    frame.show(ui, |ui| {
        let actions = type_action.is_some() || props.offer.has_actions();
        let mut divider = None;
        if progress > 0. && progress < 1. {
            let mut clip = ui.clip_rect();
            clip.max.x = clip.right().min(ui.max_rect().right());
            ui.shrink_clip_rect(clip);
        }
        // The previous frame's area width may have held only one action.
        // Size against the viewport, independently of that cached width.
        let width = (ctx.viewport_rect().width() - 32.).max(80.);
        ui.set_max_width(width.min(520.));
        // Keep the pointer inside when a shorter reply replaces the
        // status row or the Retry action disappears.
        if let Some(bar) = props
            .previous
            .filter(|r| pointer.is_some_and(|p| r.contains(p)))
        {
            ui.set_min_size(
                bar.size().min(ctx.viewport_rect().size()) - frame.total_margin().sum(),
            );
        }
        // Keep the buttons on the edge nearest the name.
        if below && actions {
            event = action_row(ui, props.offer, type_action, width, progress);
        }
        if let Some(top) = signature {
            let previous = props
                .previous
                .filter(|_| actions)
                .map(|bar| bar.width() - frame.total_margin().sum().x);
            let (link, separator_y) =
                reveal_header(ui, id, top, previous, actions.then_some(pivot));
            divider = separator_y;
            event = link.or(event);
        } else {
            ui.data_mut(|d| d.remove::<Reveal>(id));
        }
        if !below && actions {
            let row = action_row(ui, props.offer, type_action, width, progress);
            event = event.or(row);
        }
        if let Some(y) = divider {
            ui.painter().hline(
                ui.min_rect().x_range(),
                y,
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
        }
    });
    event
}

#[derive(Clone, Copy)]
struct Reveal {
    from: egui::Vec2,
    target: egui::Vec2,
    frame: u64,
    progress: f32,
}

/// Lay out at the final wrap width. Only the visible portion contributes to
/// the popup size, so the buttons stay next to the token throughout.
fn reveal_header(
    ui: &mut egui::Ui,
    id: egui::Id,
    top: Header<'_>,
    previous_width: Option<f32>,
    pivot: Option<egui::Align2>,
) -> (Option<HoverToolbarEvent>, Option<f32>) {
    let frame = ui.ctx().cumulative_frame_nr();
    let duration = ui.style().animation_time;
    let mut motion = ui.data(|d| d.get_temp::<Reveal>(id));
    // Status rows, including Retry, must be usable immediately. Animate
    // only the extra space needed for a signature or its linked details.
    let visible = previous_width
        .filter(|_| duration > 0. && matches!(top, Header::Ready(_)))
        .map(|width| {
            let Some(m) = &mut motion else {
                return egui::vec2(width, 0.);
            };
            // Measurement and painting must use the same animation progress.
            if frame != m.frame {
                m.progress = (m.progress + ui.input(|i| i.stable_dt) / duration).min(1.);
                m.frame = frame;
            }
            let t = egui::emath::easing::quadratic_out(m.progress);
            if m.progress >= 1. {
                return egui::vec2(m.target.x.max(width), m.target.y);
            }
            let mut size = egui::lerp(m.from..=m.target, t);
            size.x = size.x.max(width);
            size.y = size.y.round().min(m.target.y);
            size
        });
    // Include the separator in the reveal so it doesn't pop in ahead of the text.
    let spacing = ui.spacing().item_spacing.y;
    let gap = if pivot.is_some() { spacing + 7. } else { 0. };
    let below = pivot == Some(egui::Align2::LEFT_TOP);
    let mut bounds = ui.available_rect_before_wrap();
    if below {
        bounds.min.y += gap - spacing;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("signature").max_rect(bounds));
    if let Some(mut clip) = visible {
        clip.y = (clip.y - gap).max(0.);
        child.shrink_clip_rect(egui::Rect::from_min_size(bounds.min, clip));
    }
    let event = signature_contents(&mut child, top);
    let target = child.min_size() + egui::vec2(0., gap);
    let size = visible.unwrap_or(target).min(target);
    let next = motion
        .filter(|m| m.target == target && visible.is_some())
        .unwrap_or(Reveal {
            from: size,
            target,
            frame,
            progress: 0.,
        });
    ui.data_mut(|d| d.insert_temp(id, next));
    if size != target {
        ui.ctx().request_repaint();
    }
    if size.y <= gap {
        if size.y > 0. {
            ui.add_space(size.y);
        }
        return (event, None);
    }
    let divider = pivot.map(|_| {
        if below {
            bounds.top() - 5.
        } else {
            bounds.top() + size.y - 5.
        }
    });
    ui.allocate_space(egui::vec2(size.x, size.y - gap.min(spacing)));
    (event, divider)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DependencyAction {
    Ask,
    Allow,
    Cancel,
    Copy,
    Reload,
}

fn dependencies(ui: &mut egui::Ui, prompt: Header<'_>) -> Option<DependencyAction> {
    use super::kit;
    use DependencyAction::{Allow, Ask, Cancel, Copy, Reload};
    let confirm = matches!(prompt, Header::Dependencies { confirm: true, .. });
    if confirm {
        ui.strong("Download missing dependencies once?");
        ui.label(
            "cargo fetch --locked may contact registries and Git repositories for this revision.",
        );
    } else {
        ui.weak("Type unavailable · Rust dependencies missing");
    }
    ui.horizontal_wrapped(|ui| {
        if confirm {
            // A double click on Download must not approve the second step.
            let allow = ui.add(kit::button("Allow once"));
            if allow.clicked() && !allow.double_clicked() && !allow.triple_clicked() {
                return Some(Allow);
            }
            if ui.add(kit::button("Cancel")).clicked() {
                return Some(Cancel);
            }
        } else {
            if ui
                .add(kit::button((
                    kit::icon_control("download-simple", "↓", 15.),
                    "Download dependencies",
                )))
                .clicked()
            {
                return Some(Ask);
            }
            if ui
                .add(kit::button((
                    kit::icon_control("copy", "", 15.),
                    "Copy command",
                )))
                .on_hover_text(
                    "Run cargo fetch --locked in a trusted checkout of this revision, then retry.",
                )
                .clicked()
            {
                return Some(Copy);
            }
            if ui
                .add(kit::button((
                    kit::icon_control("arrow-clockwise", "", 15.),
                    "Retry",
                )))
                .on_hover_text("Reload the Cargo workspace offline and retry type inference")
                .clicked()
            {
                return Some(Reload);
            }
        }
        None
    })
    .inner
}

fn signature_contents(ui: &mut egui::Ui, top: Header<'_>) -> Option<HoverToolbarEvent> {
    match top {
        Header::RetryNavigation(info) => {
            if let Some(info) = info
                && let Some(event) = signature_contents(ui, Header::Ready(info))
            {
                return Some(event);
            }
            if ui
                .add(super::kit::button((
                    super::kit::icon_control("arrow-clockwise", "", 15.),
                    "Retry navigation",
                )))
                .on_hover_text("Refresh symbol definitions offline")
                .clicked()
            {
                return Some(HoverToolbarEvent::Dependencies(DependencyAction::Reload));
            }
        }
        Header::Ready(info) => {
            let event = header(ui, info);
            if let Some(module) = &info.module {
                ui.add(egui::Label::new(egui::RichText::new(module).small().weak()).truncate());
            }
            return event;
        }
        Header::Dependencies {
            offer: crate::analysis::recovery::Offer::ReloadOnly,
            ..
        } => {
            ui.weak("Rust dependencies missing");
            ui.label("Automatic downloads require Cargo.toml and Cargo.lock at the project root.");
            if ui
                .add(super::kit::button("Retry"))
                .on_hover_text("Reload after preparing the Cargo cache manually")
                .clicked()
            {
                return Some(HoverToolbarEvent::Dependencies(DependencyAction::Reload));
            }
        }
        Header::Dependencies { .. } => {
            return dependencies(ui, top).map(HoverToolbarEvent::Dependencies);
        }
        Header::Unavailable => {
            ui.weak("Type unavailable").on_hover_text(UNAVAILABLE_HINT);
        }
        Header::Loading => status(ui, "Inferring type…"),
        Header::Project(phase) => {
            use super::type_hover::Phase;
            match phase {
                Phase::Preparing | Phase::Indexing | Phase::Analyzing(_) => {
                    status(ui, &format!("{}…", phase.title()));
                }
                Phase::SyntaxOnly => {
                    ui.weak("Syntax only")
                        .on_hover_text("Rust type inference is unavailable for this revision.");
                }
            }
        }
    }
    None
}

fn status(ui: &mut egui::Ui, message: &str) {
    ui.horizontal(|ui| {
        super::progress::paint_spinner(ui, 14.);
        ui.add(egui::Label::new(egui::RichText::new(message).weak()).wrap());
    });
}

fn action_row(
    ui: &mut egui::Ui,
    offer: ToolbarOffer,
    ty: Option<HoverToolbarEvent>,
    width: f32,
    progress: f32,
) -> Option<HoverToolbarEvent> {
    use HoverToolbarEvent::{CallPath, Definition, References, TypeDefinition};
    let actions = [
        (offer.calls.then_some(CallPath), "path", "Call path to here"),
        (
            offer.references.then_some(References),
            "list-magnifying-glass",
            "References",
        ),
        (
            offer.definition.then_some(Definition),
            "arrow-square-out",
            "Definition",
        ),
        (
            offer.explain.map(HoverToolbarEvent::Explain),
            "sparkle",
            "Explain with AI",
        ),
        if ty == Some(HoverToolbarEvent::Retry) {
            (ty, "arrow-clockwise", "Retry")
        } else {
            (ty, "brackets-angle", "Type definition")
        },
    ];
    let font = egui::TextStyle::Button.resolve(ui.style());
    let spacing = ui.spacing();
    let button_width = |label: &str| {
        let text = ui
            .painter()
            .layout_no_wrap(label.into(), font.clone(), egui::Color32::WHITE);
        text.size().x
            + 16.
            + spacing.icon_spacing
            + 2. * spacing.button_padding.x
            + spacing.item_spacing.x
    };
    let base_width = actions[..actions.len() - 1]
        .iter()
        .filter(|(event, _, _)| event.is_some())
        .map(|(_, _, label)| button_width(label))
        .sum::<f32>();
    // Keep existing labels when only the late action needs an icon.
    let compact = base_width > width;
    let compact_type = base_width + button_width(actions[actions.len() - 1].2) > width;
    ui.horizontal(|ui| {
        let mut clicked = None;
        for (event, icon, label) in actions {
            let Some(action) = event else {
                continue;
            };
            let is_type = matches!(action, TypeDefinition(_));
            if is_type && progress <= 0. {
                continue;
            }
            let compact =
                compact || (compact_type && (is_type || action == HoverToolbarEvent::Retry));
            let glyph = super::kit::phosphor_icon(icon).filter(|(_, font)| {
                ui.fonts_mut(|f| f.definitions().families.contains_key(&font.family))
            });
            let button = if let Some((mark, font)) = glyph {
                let symbol = egui::RichText::new(mark.to_string()).font(font);
                if compact {
                    egui::Button::new(symbol)
                } else {
                    egui::Button::new((symbol, label))
                }
            } else {
                egui::Button::new(label)
            };
            let button = super::kit::animated(button.wrap_mode(egui::TextWrapMode::Extend));
            let response = if is_type {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt("type-action"));
                child.multiply_opacity(progress);
                let response = child.add(button);
                let mut rect = response.rect;
                rect.set_width(rect.width() * progress);
                ui.advance_cursor_after_rect(rect);
                response
            } else {
                ui.add(button)
            }
            .accessible_name(label)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                clicked = Some(action);
            }
            if matches!(action, TypeDefinition(_)) {
                response.on_hover_text("Type definition · Ctrl/Cmd + Shift + click");
            } else if let HoverToolbarEvent::Explain(target) = action {
                response.on_hover_text(format!("Explain this {} with AI. Send the name, nearby lines and available same-file definition to the selected model.", target.kind));
            } else if compact {
                response.on_hover_text(label);
            }
        }
        clicked
    })
    .inner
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
    height: f32,
    previous_pivot: egui::Align2,
) -> (egui::Pos2, egui::Align2) {
    if let Some(bar) = bar
        && pointer.is_some_and(|pos| bar.contains(pos))
    {
        return (previous_pivot.pos_in_rect(&bar), previous_pivot);
    }
    toolbar_anchor(token, screen, height)
}

/// Pivot of the hover toolbar, just above or below the symbol.
pub(in crate::ui) fn toolbar_anchor(
    token: egui::Rect,
    screen: egui::Rect,
    height: f32,
) -> (egui::Pos2, egui::Align2) {
    let above = token.top() - screen.top() - 2.;
    let below = screen.bottom() - token.bottom() - 2.;
    if above >= height || above >= below {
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
    fn late_type_definition_grows_without_moving_the_existing_action() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut props = HoverToolbarProps {
            token: egui::Rect::from_min_size(egui::pos2(80., 260.), egui::vec2(60., 18.)),
            previous: None,
            offer: super::ToolbarOffer {
                references: true,
                definition: true,
                ..Default::default()
            },
        };
        let mut info: crate::analysis::hover::Info = "let x: User".into();
        let mut positions = Vec::new();
        let mut widths = Vec::new();
        for i in 0..22 {
            if i == 3 {
                info.targets.push(crate::analysis::hover::Target {
                    name: "User".into(),
                    primary: true,
                    ..Default::default()
                });
            }
            let input = egui::RawInput {
                time: Some(f64::from(i) / 60.),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                props.previous =
                    Some(super::show(ui, &props, Some(super::Header::Ready(&info))).rect);
            });
            widths.push(props.previous.expect("toolbar").width());
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape
                    && t.galley.text().contains("References")
                {
                    positions.push(t.pos);
                }
            }
            out.drop_without_applying_deltas();
        }
        assert_eq!(positions.len(), widths.len());
        assert!(positions.iter().all(|pos| *pos == positions[0]));
        assert!(
            widths[2] < widths[6] && widths[6] < widths[20],
            "{widths:?}"
        );
        assert!(widths.windows(2).all(|w| w[0] <= w[1]), "{widths:?}");
    }

    #[test]
    fn expanding_signature_uses_one_ui_pass_per_frame() {
        let ctx = egui::Context::default();
        let mut props = HoverToolbarProps {
            token: egui::Rect::from_min_size(egui::pos2(700., 300.), egui::vec2(80., 18.)),
            previous: None,
            offer: super::ToolbarOffer {
                references: true,
                ..Default::default()
            },
        };
        let info = "fn render(frame: &mut Frame, viewport: Rect, headers: &[StickyHeader])".into();
        let mut passes = Vec::new();
        let mut button_y = None;
        for i in 0..20 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                time: Some(f64::from(i) / 60.),
                events: vec![egui::Event::PointerMoved(props.token.center())],
                ..Default::default()
            };
            let mut count = 0;
            let output = ctx.run_ui(input, |ui| {
                count += 1;
                let header = match i {
                    0 => None,
                    1 => Some(super::Header::Loading),
                    _ => Some(super::Header::Ready(&info)),
                };
                props.previous = Some(super::show(ui, &props, header).rect);
            });
            if i > 0 {
                passes.push(count);
            }
            let bar = props.previous.expect("toolbar");
            assert!(bar.right() <= 800.5, "{bar:?}");
            let y = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().contains("References") => Some(t.pos.y),
                    _ => None,
                })
                .expect("visible action");
            assert!(
                (y - *button_y.get_or_insert(y)).abs() < 0.5,
                "frame {i}: {y} vs {button_y:?}"
            );
            output.drop_without_applying_deltas();
        }
        assert!(
            passes.iter().all(|&n| n == 1),
            "passes per frame: {passes:?}"
        );
    }

    #[test]
    fn signature_expands_gradually_from_the_action_row() {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.15);
        let token = egui::Rect::from_min_size(egui::pos2(100., 300.), egui::vec2(80., 18.));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            offer: super::ToolbarOffer {
                references: true,
                ..Default::default()
            },
        };
        let info = "fn render(frame: &mut Frame, viewport: Rect, headers: &[StickyHeader])".into();
        let mut draw = |time, header| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![egui::Event::PointerMoved(token.center())],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                props.previous = Some(super::show(ui, &props, header).rect);
            })
            .drop_without_applying_deltas();
            props.previous.expect("toolbar")
        };
        let bar = draw(0., None);
        let ready = Some(super::Header::Ready(&info));
        let start = draw(0.2, ready);
        assert_eq!(bar, start);
        let mid = draw(0.26, ready);
        let end = draw(0.4, ready);
        assert!(
            bar.height() <= start.height()
                && start.height() < mid.height()
                && mid.height() < end.height(),
            "{bar:?} -> {start:?} -> {mid:?} -> {end:?}"
        );
        assert!(bar.width() < mid.width() && mid.width() < end.width());
        assert_eq!(bar.left_bottom(), mid.left_bottom());
        assert_eq!(bar.left_bottom(), end.left_bottom());
        assert_eq!(end, draw(0.6, ready));
    }

    #[test]
    fn actions_stay_put_on_the_first_frame_of_each_signature_update() {
        check_signature_updates(300.);
        // The default egui area height would put the first popup over this token.
        check_signature_updates(380.);
        check_signature_updates(12.);
    }

    fn check_signature_updates(y: f32) {
        use super::Header;
        let ctx = egui::Context::default();
        let token = egui::Rect::from_min_size(egui::pos2(110., y), egui::vec2(100., 18.));
        let mut props = HoverToolbarProps {
            token,
            previous: None,
            offer: super::ToolbarOffer {
                calls: true,
                references: true,
                kind: crate::analysis::interaction::Kind::Identifier,
                definition: true,
                explain: Some(super::ExplainTarget::SYMBOL),
            },
        };
        let info = crate::analysis::hover::Info {
            text: "fn paint_headers(ui: &mut egui::Ui, viewport: egui::Rect, text_inset: f32, avoid: Option<egui::Rect>, headers: &[StickyHeader])".into(),
            module: Some("reviewable::ui::text_view::sticky".into()),
            ..Default::default()
        };
        // Inspect the painted label. The reported area rect can already
        // reflect the next frame's position.
        let mut position = None;
        for header in [
            None,
            Some(Header::Loading),
            Some(Header::Ready(&info)),
            None,
        ] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                events: vec![egui::Event::PointerMoved(token.center())],
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                props.previous = Some(super::show(ui, &props, header).rect);
            });
            let at = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains("References") => Some(t.pos),
                    _ => None,
                })
                .expect("References must stay visible");
            output.drop_without_applying_deltas();
            let bar = props.previous.expect("toolbar");
            assert!(bar.contains(at), "{at:?} outside {bar:?}");
            if token.top() < token.height() {
                assert!(bar.top() > token.bottom(), "{bar:?}");
            } else {
                assert!(bar.bottom() < token.top(), "{bar:?}");
            }
            assert_eq!(at, *position.get_or_insert(at));
        }
    }

    #[test]
    fn status_and_type_paint_above_horizontal_icon_actions() {
        use super::Header;
        use crate::analysis::hover::{Info, Target};
        use crate::ui::type_hover::Phase;
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let info = Info {
            text: "let ctx: &Context".into(),
            targets: vec![Target {
                name: "Context".into(),
                primary: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut props = HoverToolbarProps {
            token: egui::Rect::from_min_size(egui::pos2(740., 300.), egui::vec2(40., 18.)),
            previous: None,
            offer: super::ToolbarOffer {
                references: true,
                kind: crate::analysis::interaction::Kind::Identifier,
                definition: true,
                calls: true,
                explain: Some(super::ExplainTarget::SYMBOL),
            },
        };
        for (top, expected) in [
            (Header::Project(Phase::Preparing), "Preparing project"),
            (Header::Project(Phase::Indexing), "Indexing symbols"),
            (
                Header::Project(Phase::Analyzing(crate::analysis::AnalyzerKind::Rust)),
                "Analyzing Rust types",
            ),
            (Header::Project(Phase::SyntaxOnly), "Syntax only"),
            (Header::Loading, "Inferring type"),
            (Header::Ready(&info), "Context"),
        ] {
            let mut text = Vec::new();
            let mut spinning = false;
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| {
                    props.previous = Some(super::show(ui, &props, Some(top)).rect);
                });
                text.clear();
                spinning = output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Path(p) if p.points.len() == 10));
                for clipped in &output.shapes {
                    if let egui::Shape::Text(t) = &clipped.shape {
                        text.push((
                            t.galley.text().to_owned(),
                            t.galley.rect.translate(t.pos.to_vec2()),
                        ));
                    }
                }
                output.drop_without_applying_deltas();
            }
            let find = |needle: &str| {
                text.iter()
                    .find(|(s, _)| s.starts_with(needle))
                    .unwrap_or_else(|| panic!("{needle} missing in {text:?}"))
                    .1
            };
            assert_eq!(
                spinning,
                !matches!(top, Header::Ready(_) | Header::Project(Phase::SyntaxOnly)),
                "{expected}"
            );
            let row = find("References");
            assert!(find(expected).bottom() < row.top(), "{text:?}");
            for (label, icon) in [
                ("References", "list-magnifying-glass"),
                ("Definition", "arrow-square-out"),
                ("Explain with AI", "sparkle"),
                ("Call path to here", "path"),
                ("Type definition", "brackets-angle"),
            ] {
                if label == "Type definition" && top.info().is_none() {
                    continue;
                }
                let glyph = crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string();
                assert!(find(label).y_range().contains(row.center().y), "{text:?}");
                assert!(find(&glyph).right() <= find(label).left());
            }
            assert!(props.previous.unwrap().right() <= 800.);
        }
    }

    #[test]
    fn narrow_hover_keeps_actions_on_one_row() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::ui::kit::install_fonts(&ctx);
        let mut props = HoverToolbarProps {
            token: egui::Rect::from_min_size(egui::pos2(130., 150.), egui::vec2(30., 18.)),
            previous: None,
            offer: super::ToolbarOffer {
                references: true,
                kind: crate::analysis::interaction::Kind::Identifier,
                definition: true,
                calls: true,
                explain: Some(super::ExplainTarget::SYMBOL),
            },
        };
        for frame in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(180., 300.),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                props.previous = Some(super::show(ui, &props, None).rect);
            });
            if frame == 3 {
                let nodes = &output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes;
                assert!(
                    nodes
                        .iter()
                        .any(|(_, node)| node.label() == Some("Explain with AI"))
                );
            }
            output.drop_without_applying_deltas();
        }
        let bar = props.previous.unwrap();
        assert!(
            bar.height() < 44.,
            "actions wrapped into multiple rows: {bar:?}"
        );
        assert!(
            bar.width() <= 180. && bar.right() <= 180. && bar.left() >= 0.,
            "{bar:?}"
        );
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
                let report = super::show(
                    ui,
                    &props,
                    Some(super::Header::Ready(&"let item: i32".into())),
                );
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
                kind: crate::analysis::interaction::Kind::Identifier,
                definition: true,
                explain: Some(super::ExplainTarget::SYMBOL),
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
    fn explain_follows_references_and_navigation_actions_work_alone() {
        use super::ToolbarOffer;
        assert_last_action(
            ToolbarOffer {
                references: true,
                explain: Some(super::ExplainTarget::SYMBOL),
                ..Default::default()
            },
            HoverToolbarEvent::Explain(super::ExplainTarget::SYMBOL),
        );
        assert_last_action(
            ToolbarOffer {
                references: true,
                ..Default::default()
            },
            HoverToolbarEvent::References,
        );
        assert_last_action(
            ToolbarOffer {
                definition: true,
                ..Default::default()
            },
            HoverToolbarEvent::Definition,
        );
    }

    fn assert_last_action(offer: super::ToolbarOffer, expected: HoverToolbarEvent) {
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
        let at = egui::pos2(first.rect.right() - 24.0, first.rect.center().y);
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
