//! Fallback context menu for egui labels and text fields.
use egui::{Context, Id, OutputCommand, Popup, Ui, text_selection::LabelSelectionState};
use std::sync::Arc;

#[derive(Default)]
struct Selection {
    caret: Option<Id>,
    press_origin: Option<egui::Pos2>,
    anchor: Option<Id>,
    end: Option<Id>,
    nested: Option<egui::Pos2>,
    window_hit: Option<egui::Rect>,
    secondary_press: Option<(egui::Event, f64)>,
    restore: Option<Highlight>,
    text: Option<Arc<str>>,
    origin: super::ai::quotes::Origin,
}

enum Highlight {
    Labels(LabelSelectionState),
    Editor(Id, egui::text_selection::TextCursorState),
}

fn menu_id() -> Id {
    Id::unique("selected-text-menu")
}

// Immediate viewports share plugins. A repaint in a sibling window must
// not reset the editor selection or the pending secondary click here.
#[derive(Default)]
struct Selections(egui::ViewportIdMap<Selection>);

impl egui::Plugin for Selections {
    fn debug_name(&self) -> &'static str {
        "Selected text"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.0
            .entry(input.viewport_id)
            .or_default()
            .input_hook(ctx, input);
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        self.0
            .entry(ui.ctx().viewport_id())
            .or_default()
            .on_begin_pass(ui);
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let selection = self.0.entry(ctx.viewport_id()).or_default();
        selection.on_end_pass(ctx);
        // input_hook runs before egui enters the child viewport. Remember the
        // selected widget under the pointer while its responses are available.
        if ctx.viewport_id() != egui::ViewportId::ROOT && selection.text.is_some() {
            selection.window_hit = ctx
                .interaction_snapshot(|i| i.contains_pointer.clone())
                .into_iter()
                .find(|&id| selection.owns(ctx, id))
                .or(selection.anchor)
                .and_then(|id| ctx.read_response(id))
                .map(|response| response.interact_rect);
        }
    }
}

impl Selection {
    // egui treats *any* held pointer button as a label drag, even on
    // the repaint after restoring a selection. Deliver a context click
    // as a single press/release pair so no pass can drag the endpoint.
    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        use egui::{Event, PointerButton};
        if self.text.is_none() || input.events.is_empty() {
            return;
        }
        let now = input
            .time
            .unwrap_or_else(|| ctx.input(|i| i.time) + f64::from(input.predicted_dt));
        let mut index = 0;
        while index < input.events.len() {
            match input.events[index] {
                Event::PointerButton {
                    button: PointerButton::Secondary,
                    pressed: true,
                    pos,
                    ..
                } if self.contains(ctx, input.viewport_id, pos) => {
                    let deadline = now + ctx.options(|o| o.input_options.max_click_duration);
                    self.secondary_press = Some((input.events.remove(index), deadline));
                    continue;
                }
                Event::PointerButton {
                    button: PointerButton::Secondary,
                    pressed: false,
                    ..
                } => {
                    if let Some((press, deadline)) = self.secondary_press.take() {
                        if now > deadline {
                            input.events.remove(index);
                            continue;
                        }
                        input.events.insert(index, press);
                        index += 1;
                    }
                }
                Event::PointerMoved(pos) => {
                    if let Some((Event::PointerButton { pos: origin, .. }, _)) =
                        self.secondary_press
                        && pos.distance(origin) > ctx.options(|o| o.input_options.max_click_dist)
                    {
                        self.secondary_press = None;
                    }
                }
                Event::PointerGone | Event::WindowFocused(false) | Event::PointerButton { .. } => {
                    self.secondary_press = None;
                }
                _ => {}
            }
            index += 1;
        }
    }

    // egui places a caret on any button press. Save just the selection
    // state so the view still receives normal secondary clicks.
    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if ctx.input(|i| i.pointer.primary_pressed() && !i.modifiers.shift) {
            // When a label already has a caret, egui can move it during
            // the drag without emitting a fresh TextSelectionSettled.
            // Start a new selection, leaving Shift extensions alone.
            ctx.plugin::<LabelSelectionState>().lock().clear_selection();
            if Popup::is_id_open(ctx, menu_id())
                && !ctx.interaction_snapshot(|i| i.contains_pointer.contains(&menu_id()))
            {
                Popup::close_id(ctx, menu_id());
            }
        }
        if self.text.is_some()
            && ctx.input(|i| i.pointer.secondary_pressed())
            && let Some(id) = ctx
                .interaction_snapshot(|i| i.contains_pointer.clone())
                .into_iter()
                .find(|&id| self.owns(ctx, id))
        {
            self.restore = Some(match egui::TextEdit::load_state(ctx, id) {
                Some(state) => Highlight::Editor(id, state.cursor),
                None => Highlight::Labels(ctx.plugin::<LabelSelectionState>().lock().clone()),
            });
        }
    }

    fn on_end_pass(&mut self, ctx: &Context) {
        if let Some(highlight) = self.restore.take() {
            match highlight {
                Highlight::Labels(labels) => *ctx.plugin::<LabelSelectionState>().lock() = labels,
                Highlight::Editor(id, cursor) => {
                    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
                        state.cursor = cursor;
                        state.store(ctx, id);
                    }
                }
            }
            ctx.request_discard("Keep selected text highlighted on secondary press");
        }
        // A secondary press can collapse the selection before the click is
        // delivered. Freeze the last settled text through the menu click.
        if self.nested.is_some()
            || Popup::is_id_open(ctx, menu_id())
            || ctx.input(|i| i.pointer.secondary_down() || i.pointer.secondary_released())
        {
            return;
        }
        if ctx.input(|i| i.pointer.primary_pressed() || i.key_pressed(egui::Key::Escape)) {
            *self = Self::default();
        }

        let editor = ctx.memory(egui::Memory::focused).filter(|&id| {
            egui::TextEdit::load_state(ctx, id)
                .and_then(|s| s.cursor.char_range())
                .is_some_and(|r| !r.is_empty())
        });
        if let Some(id) = editor {
            if self.anchor != Some(id) {
                self.anchor = Some(id);
                self.end = None;
                self.text = None;
            }
        } else if ctx.plugin::<LabelSelectionState>().lock().has_selection() {
            self.track_labels(ctx);
        } else {
            *self = Self::default();
        }

        // egui assembles multi-label selections and excludes password fields.
        if self.anchor.is_some()
            && let Some(text) = ctx.output(|o| {
                o.commands.iter().find_map(|cmd| match cmd {
                    OutputCommand::TextSelectionSettled(text) => Some(Arc::from(text.as_str())),
                    _ => None,
                })
            })
        {
            self.text = Some(text);
        }
    }
}

impl Selection {
    fn contains(&self, ctx: &Context, viewport: egui::ViewportId, pos: egui::Pos2) -> bool {
        if viewport != ctx.viewport_id() {
            return self.window_hit.is_some_and(|rect| rect.contains(pos));
        }
        let Some(anchor) = self.anchor.and_then(|id| ctx.read_response(id)) else {
            return false;
        };
        if ctx.layer_id_at(pos) != Some(anchor.layer_id) {
            return false;
        }
        if anchor.interact_rect.contains(pos) {
            return true;
        }
        // A middle label can be wider than both endpoints.
        self.end.is_some()
            && ctx
                .interaction_snapshot(|i| i.contains_pointer.clone())
                .into_iter()
                .any(|id| {
                    self.owns(ctx, id)
                        && ctx
                            .read_response(id)
                            .is_some_and(|r| r.interact_rect.contains(pos))
                })
    }

    fn track_labels(&mut self, ctx: &Context) {
        // A fast drag may deliver its movement and release in one pass.
        // In that case egui selects text but never sets drag_stopped_id.
        if ctx.input(|i| i.pointer.primary_pressed()) {
            self.press_origin = ctx.input(|i| i.pointer.press_origin());
            let hits = ctx.interaction_snapshot(|i| i.hovered.clone());
            self.caret = hits.into_iter().find(|&id| is_label(ctx, id));
        }
        let released = ctx.input(|i| i.pointer.primary_released() && !i.pointer.primary_clicked());
        if let Some(id) = ctx.drag_stopped_id().or(self.caret.filter(|_| released)) {
            // egui also ends a drag after a long press within click tolerance. A
            // caret alone would yield the entire label as settled text.
            if let Some((start, end)) = self.press_origin.zip(ctx.pointer_interact_pos())
                && start.distance(end) <= ctx.options(|o| o.input_options.max_click_dist)
            {
                return;
            }
            self.caret = None;
            self.anchor = Some(id);
            let hits = ctx.interaction_snapshot(|i| i.contains_pointer.clone());
            self.end = hits.into_iter().find(|&hit| is_label(ctx, hit));
        } else if let Some(id) = ctx.interaction_snapshot(|i| i.clicked) {
            // egui reports the entire label for an empty caret. Remember
            // its widget for a later keyboard selection, but don't copy yet.
            let multi_click = ctx
                .read_response(id)
                .is_some_and(|r| r.double_clicked() || r.triple_clicked());
            if multi_click || ctx.input(|i| i.modifiers.shift) {
                self.anchor = Some(id);
                self.caret = None;
            } else {
                self.caret = Some(id);
            }
        } else if let Some(selecting) = ctx.input(selection_key) {
            if selecting {
                self.anchor = self.anchor.or(self.caret.take());
            } else {
                self.caret = self.end.take().or(self.anchor.take());
                self.text = None;
            }
        }
    }

    fn owns(&self, ctx: &Context, id: Id) -> bool {
        if Some(id) == self.anchor || Some(id) == self.end {
            return true;
        }
        // A fast drag can skip over a selected label. Only consider labels
        // between the final endpoints, never the path the pointer took.
        let Some((first, last)) = self.anchor.zip(self.end) else {
            return false;
        };
        let (Some(a), Some(b), Some(hit)) = (
            ctx.read_response(first),
            ctx.read_response(last),
            ctx.read_response(id),
        ) else {
            return false;
        };
        a.layer_id == hit.layer_id
            && b.layer_id == hit.layer_id
            && is_label(ctx, id)
            && a.rect.union(b.rect).intersects(hit.rect)
    }
}

// Match egui's label cursor navigation. An ordinary movement collapses
// the range even though LabelSelectionState still holds a caret.
fn selection_key(input: &egui::InputState) -> Option<bool> {
    use egui::Key;
    input.events.iter().rev().find_map(|event| {
        let egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        match key {
            Key::A if modifiers.command => Some(true),
            Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::Home
            | Key::End => Some(modifiers.shift),
            _ => None,
        }
    })
}

fn is_label(ctx: &Context, id: Id) -> bool {
    ctx.read_response(id)
        .is_some_and(|r| r.sense.senses_click() && r.sense.senses_drag() && !r.sense.is_focusable())
}

/// Keep the selected text and its menu attached even when the pointer leaves
/// the tooltip to reach a menu item. Other tooltips retain normal hover rules.
pub(super) fn selectable_tooltip(response: &egui::Response) -> egui::Tooltip<'static> {
    let ctx = &response.ctx;
    if Popup::is_id_open(ctx, menu_id()) {
        let anchor = ctx
            .plugin_or_default::<Selections>()
            .lock()
            .0
            .get(&ctx.viewport_id())
            .and_then(|state| state.anchor);
        if let Some(owner) = anchor.and_then(|id| ctx.read_response(id))
            && owner.layer_id.order == egui::Order::Tooltip
            && owner.layer_id.id == egui::Tooltip::tooltip_id(response.id, 0)
        {
            return egui::Tooltip::for_widget(response);
        }
    }
    egui::Tooltip::for_enabled(response)
}

/// Call after the view so specialized menus get first choice.
pub(super) fn show(ctx: &Context) {
    let selection = ctx.plugin_or_default::<Selections>();
    let mut selections = selection.lock();
    let state = selections.0.entry(ctx.viewport_id()).or_default();
    let open = Popup::is_id_open(ctx, menu_id()) || state.nested.is_some();
    if !open && !ctx.input(|i| i.pointer.secondary_clicked()) {
        return;
    }
    let target = if open {
        state.anchor
    } else {
        ctx.interaction_snapshot(|i| i.clicked)
            .filter(|&id| state.owns(ctx, id))
    };
    let (Some(response), Some(text)) = (
        // Never anchor the menu to itself. That creates an accessibility cycle.
        target.and_then(|id| ctx.read_response(id)),
        state.text.clone(),
    ) else {
        if open {
            state.nested = None;
            Popup::close_id(ctx, menu_id());
        }
        return;
    };
    let parent = response.layer_id.id;
    // Opening a second memory-backed popup would replace a picker.
    // Keep a child menu at the click position instead.
    if !open && Popup::is_any_open(ctx) {
        if !Popup::is_id_open(ctx, parent) {
            return;
        }
        state.nested = ctx.pointer_interact_pos();
    }
    if !open {
        state.origin = super::ai::quotes::Origin::at(ctx, &response);
    }
    let origin = state.origin;
    let nested = state.nested;
    drop(selections);
    let mut popup = Popup::context_menu(&response).id(menu_id());
    if response.layer_id.order == egui::Order::Tooltip {
        // egui normally puts menus below tooltips. Match the source order and
        // keep the menu on top for both painting and pointer hit testing.
        popup = popup
            .kind(egui::PopupKind::Tooltip)
            .info(egui::UiStackInfo::new(egui::UiKind::Menu));
        ctx.move_to_top(egui::LayerId::new(egui::Order::Tooltip, menu_id()));
    }
    let mut visible = true;
    if let Some(pos) = nested {
        popup = popup.at_position(pos).open_bool(&mut visible);
    }
    let copied = popup.show(|ui| {
        let clicked = crate::ui::kit::menu_button(ui, "copy", "Copy").clicked();
        if clicked {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
        super::ai::quotes::menu(ui, &text, origin);
        clicked
    });
    if nested.is_some() {
        if copied.is_some_and(|r| r.inner) {
            // Clicking a child layer counts as an outside click for egui.
            // Keep the picker open without reinitializing its query.
            Popup::open_id(ctx, parent);
            response.request_focus();
        }
        if !visible || !Popup::is_id_open(ctx, parent) {
            selection
                .lock()
                .0
                .entry(ctx.viewport_id())
                .or_default()
                .nested = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, FullOutput, OutputCommand, PointerButton, Pos2, Rect, Shape};

    fn text_rect(out: &FullOutput, text: &str) -> Option<Rect> {
        out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t)
                if t.galley.text() == text
                    || (text == "Copy"
                        && t.galley.text() == crate::ui::kit::menu_text("copy", text)) =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
    }

    use Action::{Press, Release};
    #[derive(Clone, Copy)]
    enum Action {
        Press,
        Release,
    }

    fn button(pos: Pos2, button: PointerButton, action: Action) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed: matches!(action, Press),
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn fixture(ctx: &Context) -> impl FnMut(Vec<Event>) -> FullOutput {
        window_fixture(ctx, egui::ViewportId::ROOT)
    }

    fn window_fixture(
        ctx: &Context,
        viewport_id: egui::ViewportId,
    ) -> impl FnMut(Vec<Event>) -> FullOutput {
        let mut draft = "Edit résumé here".to_owned();
        let mut password = "private".to_owned();
        let mut time = 0.;
        move |events| {
            time += if events.is_empty() { 0.5 } else { 0.02 };
            let mut viewports = egui::RawInput::default().viewports;
            viewports.insert(viewport_id, egui::ViewportInfo::default());
            let mut out = ctx.run_ui(
                egui::RawInput {
                    viewport_id,
                    viewports,
                    events,
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 400.))),
                    ..Default::default()
                },
                |ui| {
                    ui.label("First résumé here");
                    ui.label("codex/text-copy-menu");
                    ui.text_edit_singleline(&mut draft);
                    ui.label("First");
                    ui.label("A wider middle label");
                    ui.label("Third");
                    ui.label("Custom").context_menu(|ui| {
                        ui.label("Existing menu");
                    });
                    ui.add(egui::TextEdit::singleline(&mut password).password(true));
                    super::show(ui.ctx());
                },
            );
            out.textures_delta.clear();
            out
        }
    }

    fn click(
        frame: &mut impl FnMut(Vec<Event>) -> FullOutput,
        pos: Pos2,
        key: PointerButton,
    ) -> FullOutput {
        frame(vec![Event::PointerMoved(pos), button(pos, key, Press)]);
        frame(vec![button(pos, key, Release)])
    }

    fn copy(frame: &mut impl FnMut(Vec<Event>) -> FullOutput, opened: &FullOutput, expected: &str) {
        for (icon, label) in [
            ("copy", "Copy"),
            ("sparkle", "Explain"),
            ("chat-text", "Add to chat"),
        ] {
            let expected = crate::ui::kit::menu_text(icon, label);
            assert!(
                text_rect(opened, &expected).is_some(),
                "missing icon for {label}"
            );
        }
        let item = text_rect(opened, "Copy")
            .expect("missing Copy menu")
            .center();
        let out = click(frame, item, PointerButton::Primary);
        assert!(
            out.platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(text) if text == expected)),
            "expected {expected}, got {:?}",
            out.platform_output.commands
        );
    }

    #[test]
    fn detached_labels_keep_their_selection_while_right_clicking() {
        let ctx = Context::default();
        let window = egui::ViewportId::from_hash_of("AI");
        let mut frame = window_fixture(&ctx, window);
        let pos = text_rect(&frame(vec![]), "First résumé here")
            .unwrap()
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        frame(vec![button(pos, PointerButton::Secondary, Press)]);
        assert!(
            ctx.plugin::<super::Selections>().lock().0[&window]
                .secondary_press
                .is_some()
        );
        frame(vec![Event::PointerMoved(pos)]);
        frame(vec![button(pos, PointerButton::Secondary, Release)]);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "résumé");
    }

    #[test]
    fn repainting_another_window_preserves_the_editor_copy_menu() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "Edit résumé here")
            .expect("draft")
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        let mut input = egui::RawInput {
            viewport_id: egui::ViewportId::from_hash_of("other tool"),
            ..Default::default()
        };
        input
            .viewports
            .insert(input.viewport_id, egui::ViewportInfo::default());
        ctx.run_ui(input, |ui| super::show(ui.ctx()))
            .drop_without_applying_deltas();
        click(&mut frame, pos, PointerButton::Secondary);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "résumé");
    }

    #[test]
    fn copy_selected_word_from_label_and_editor() {
        for target in ["First résumé here", "Edit résumé here"] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let pos = text_rect(&frame(vec![]), target).expect("text").center();
            for _ in 0..2 {
                click(&mut frame, pos, PointerButton::Primary);
            }
            // Wait past the triple-click interval before opening the menu.
            frame(vec![]);
            click(&mut frame, pos, PointerButton::Secondary);
            let opened = frame(vec![]);
            let color = ctx.global_style().visuals.selection.bg_fill;
            assert!(
                opened.shapes.iter().any(|s| matches!(&s.shape,
                    Shape::Text(t) if t.galley.text() == target &&
                    t.galley.rows[0].visuals.mesh.vertices.iter().any(|v| v.color == color)
                )),
                "lost highlight for {target}"
            );
            copy(&mut frame, &opened, "résumé");
        }
    }

    #[test]
    fn drag_across_labels_copies_both_from_the_last_label() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let initial = frame(vec![]);
        let start = text_rect(&initial, "First")
            .expect("fixture label")
            .left_center()
            + egui::vec2(1., 0.);
        let line = text_rect(&initial, "A wider middle label").expect("fixture label");
        let end = line.right_center() - egui::vec2(1., 0.);
        frame(vec![
            Event::PointerMoved(start),
            button(start, PointerButton::Primary, Press),
        ]);
        frame(vec![Event::PointerMoved(end)]);
        frame(vec![button(end, PointerButton::Primary, Release)]);
        frame(vec![]);
        click(&mut frame, line.center(), PointerButton::Secondary);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "First\nA wider middle label");
    }

    #[test]
    fn specialized_menu_takes_priority() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "Custom")
            .expect("fixture label")
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        let opened = frame(vec![]);
        assert!(text_rect(&opened, "Existing menu").is_some());
        assert!(text_rect(&opened, "Copy").is_none());
    }

    #[test]
    fn masked_field_and_unrelated_label_do_not_offer_copy() {
        let mask = egui::epaint::text::PASSWORD_REPLACEMENT_CHAR
            .to_string()
            .repeat(7);
        for target in ["A wider middle label", mask.as_str()] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let out = frame(vec![]);
            let pos = text_rect(&out, target).expect("fixture text").center();
            let select = if target == "A wider middle label" {
                text_rect(&out, "First").expect("first label").center()
            } else {
                pos
            };
            for _ in 0..2 {
                click(&mut frame, select, PointerButton::Primary);
            }
            frame(vec![]);
            click(&mut frame, pos, PointerButton::Secondary);
            assert!(text_rect(&frame(vec![]), "Copy").is_none());
        }
    }

    #[test]
    fn keyboard_selection_after_a_click_can_be_copied() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "First").expect("label").center();
        click(&mut frame, pos, PointerButton::Primary);
        frame(vec![Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "First");
    }

    #[test]
    fn only_labels_in_the_final_drag_range_get_copy() {
        for reverse in [false, true] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let out = frame(vec![]);
            let first = text_rect(&out, "First").expect("first");
            let second = text_rect(&out, "A wider middle label")
                .expect("second")
                .center();
            let third = text_rect(&out, "Third").expect("third");
            let start = first.left_center() + egui::vec2(1., 0.);
            let end = third.right_center() - egui::vec2(1., 0.);
            frame(vec![
                Event::PointerMoved(start),
                button(start, PointerButton::Primary, Press),
            ]);
            if reverse {
                frame(vec![Event::PointerMoved(second)]);
            }
            frame(vec![Event::PointerMoved(end)]);
            let stop = if reverse { first.center() } else { end };
            frame(vec![Event::PointerMoved(stop)]);
            frame(vec![button(stop, PointerButton::Primary, Release)]);
            frame(vec![]);
            click(&mut frame, second, PointerButton::Secondary);
            let opened = frame(vec![]);
            if reverse {
                assert!(text_rect(&opened, "Copy").is_none());
            } else {
                copy(&mut frame, &opened, "First\nA wider middle label\nThird");
            }
        }
    }

    #[test]
    fn selected_tooltip_text_has_a_reachable_context_menu() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut time = 0.;
        let mut frame = |events: Vec<Event>| {
            time += if events.is_empty() { 0.5 } else { 0.02 };
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600., 400.))),
                    ..Default::default()
                },
                |ui| {
                    super::selectable_tooltip(&ui.label("Release notes")).show(|ui| {
                        ui.add(egui::Label::new("stable").selectable(true));
                        ui.label("After");
                        ui.label("https://doc.rust-lang.org/beta/releases.html");
                    });
                    super::show(ui.ctx());
                },
            );
            for (id, node) in &out.platform_output.accesskit_update.as_ref().unwrap().nodes {
                assert!(
                    !node.children().contains(id),
                    "menu must not own itself in the accessibility tree"
                );
            }
            out.textures_delta.clear();
            out
        };
        let link = text_rect(&frame(vec![]), "Release notes").unwrap().center();
        frame(vec![Event::PointerMoved(link)]);
        for _ in 0..5 {
            frame(vec![]);
        }
        let pos = text_rect(&frame(vec![]), "stable").unwrap().center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        frame(vec![]);
        let opened = frame(vec![]);
        let item = text_rect(&opened, "Copy").unwrap().center();
        assert_eq!(
            ctx.layer_id_at(item).unwrap().id,
            super::menu_id(),
            "Copy must be above the tooltip"
        );
        let last = text_rect(
            &opened,
            &crate::ui::kit::menu_text("chat-text", "Add to chat"),
        )
        .unwrap()
        .center();
        frame(vec![Event::PointerMoved(last)]);
        for _ in 0..4 {
            frame(vec![]);
        }
        let frame_after_move = frame(vec![]);
        assert!(
            text_rect(&frame_after_move, "stable").is_some(),
            "the selected tooltip must stay open behind its menu"
        );
        copy(&mut frame, &frame_after_move, "stable");
        assert!(text_rect(&frame(vec![]), "Copy").is_none());
        frame(vec![Event::PointerMoved(egui::pos2(500., 300.))]);
        for _ in 0..5 {
            frame(vec![]);
        }
        assert!(text_rect(&frame(vec![]), "stable").is_none());
    }

    #[test]
    fn copy_from_a_picker_keeps_its_query_open() {
        let ctx = Context::default();
        let mut query = "Filter branches".to_owned();
        let mut time = 0.;
        let mut frame = |events: Vec<Event>| {
            time += if events.is_empty() { 0.5 } else { 0.02 };
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 400.))),
                    ..Default::default()
                },
                |ui| {
                    let trigger = ui.button("Picker");
                    egui::Popup::menu(&trigger)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.text_edit_singleline(&mut query);
                        });
                    super::show(ui.ctx());
                },
            );
            out.textures_delta.clear();
            out
        };
        let trigger = text_rect(&frame(vec![]), "Picker")
            .expect("trigger")
            .center();
        click(&mut frame, trigger, PointerButton::Primary);
        let pos = text_rect(&frame(vec![]), "Filter branches")
            .expect("query")
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        let opened = frame(vec![]);
        copy(&mut frame, &opened, "branches");
        assert!(text_rect(&frame(vec![]), "Filter branches").is_some());
    }

    #[test]
    fn a_plain_click_is_not_a_selection() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "First").expect("label").center();
        click(&mut frame, pos, PointerButton::Primary);
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        assert!(text_rect(&frame(vec![]), "Copy").is_none());
    }

    #[test]
    fn a_stationary_primary_hold_is_not_a_selection() {
        for drift in [0., 1.] {
            let ctx = Context::default();
            let mut frame = fixture(&ctx);
            let pos = text_rect(&frame(vec![]), "First").expect("label").center();
            frame(vec![
                Event::PointerMoved(pos),
                button(pos, PointerButton::Primary, Press),
            ]);
            frame(vec![]);
            frame(vec![]);
            let end = pos + egui::vec2(0., drift);
            frame(vec![Event::PointerMoved(end)]);
            frame(vec![button(end, PointerButton::Primary, Release)]);
            frame(vec![]);
            click(&mut frame, pos, PointerButton::Secondary);
            assert!(text_rect(&frame(vec![]), "Copy").is_none());
        }
    }

    #[test]
    fn collapsing_a_word_with_an_arrow_clears_copy() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let pos = text_rect(&frame(vec![]), "First résumé here")
            .expect("label")
            .center();
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        frame(vec![Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![]);
        click(&mut frame, pos, PointerButton::Secondary);
        assert!(text_rect(&frame(vec![]), "Copy").is_none());
    }

    #[test]
    fn secondary_press_preserves_the_entire_double_clicked_word() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let branch = "codex/text-copy-menu";
        let line = text_rect(&frame(vec![]), branch).expect("branch");
        let pos = line.left_center() + egui::vec2(14., 0.);
        let highlight = |out: &FullOutput| {
            let color = ctx.global_style().visuals.selection.bg_fill;
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == branch => Some(
                        t.galley.rows[0]
                            .visuals
                            .mesh
                            .vertices
                            .iter()
                            .filter(|v| v.color == color)
                            .map(|v| v.pos)
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                })
                .expect("branch text")
        };
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        let before = highlight(&frame(vec![]));
        assert!(
            before.iter().any(|v| v.x > pos.x - line.left()),
            "the selected word must extend past the pointer"
        );
        let press = frame(vec![button(pos, PointerButton::Secondary, Press)]);
        let held = frame(vec![Event::PointerMoved(pos)]);
        let release = frame(vec![button(pos, PointerButton::Secondary, Release)]);
        let opened = frame(vec![]);
        for out in [&press, &held, &release, &opened] {
            assert_eq!(highlight(out), before);
        }
        copy(&mut frame, &opened, "codex");
    }

    #[test]
    fn a_long_secondary_hold_does_not_turn_into_a_click() {
        let ctx = Context::default();
        let mut frame = fixture(&ctx);
        let line = text_rect(&frame(vec![]), "codex/text-copy-menu").expect("branch");
        let pos = line.left_center() + egui::vec2(14., 0.);
        for _ in 0..2 {
            click(&mut frame, pos, PointerButton::Primary);
        }
        frame(vec![]);
        frame(vec![button(pos, PointerButton::Secondary, Press)]);
        // Each idle frame advances the fixture by half a second.
        frame(vec![]);
        frame(vec![]);
        frame(vec![button(pos, PointerButton::Secondary, Release)]);
        assert!(text_rect(&frame(vec![]), "Copy").is_none());
    }

    #[test]
    fn overview_reselecting_in_the_same_paragraph_copies_the_new_range() {
        use crate::ui::pulls;
        use PointerButton::{Primary, Secondary};
        let ctx = Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let state = pulls::State::sample();
        let mut time = 0.;
        let mut frame = |events: Vec<Event>| {
            time += if events.is_empty() { 0.45 } else { 0.04 };
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(920., 880.))),
                    ..Default::default()
                },
                |ui| {
                    pulls::page(ui, &state);
                    super::show(ui.ctx());
                },
            );
            out.textures_delta.clear();
            out
        };
        frame(vec![]);
        let initial = frame(vec![]);
        let paragraph = initial
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().starts_with("Move between changes") => Some(t),
                _ => None,
            })
            .expect("Overview description");
        let at = |index: usize| {
            let row = &paragraph.galley.rows[0];
            paragraph.pos
                + row.pos.to_vec2()
                + egui::vec2(row.glyphs[index].pos.x + 0.25, row.height() / 2.)
        };
        // Leave a caret in the paragraph before starting a new drag.
        click(&mut frame, at(7), Primary);
        frame(vec![]);
        for (start, end, moves, expected) in [
            (0, 20, &[10, 18][..], "Move between changes"),
            (36, 13, &[24, 16], "changes without leaving"),
            (5, 20, &[], "between changes"),
        ] {
            frame(vec![
                Event::PointerMoved(at(start)),
                button(at(start), Primary, Press),
            ]);
            for &index in moves {
                frame(vec![Event::PointerMoved(at(index))]);
            }
            frame(vec![
                Event::PointerMoved(at(end)),
                button(at(end), Primary, Release),
            ]);
            frame(vec![]);
            click(&mut frame, at(15), Secondary);
            let opened = frame(vec![]);
            copy(&mut frame, &opened, expected);
            frame(vec![]);
        }
    }
}
