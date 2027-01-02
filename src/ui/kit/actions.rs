//! Shared action labels, primary buttons and contextual controls.
use super::{filled_button, icon_button, icon_label, interaction, phosphor_icon};
use egui::{Color32, Ui, text::LayoutJob};

pub(in crate::ui) fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(143, 195, 255)
    } else {
        Color32::from_rgb(22, 85, 164)
    }
}

/// A monochrome Phosphor label. Use PLACEHOLDER for the widget's interactive text color.
pub(in crate::ui) fn action_label(ui: &Ui, icon: &str, label: &str, color: Color32) -> LayoutJob {
    let Some((glyph, font)) = phosphor_icon(icon) else {
        return LayoutJob::simple(
            label.into(),
            egui::TextStyle::Button.resolve(ui.style()),
            color,
            f32::INFINITY,
        );
    };
    let mut job = icon_label(ui, glyph, font, color, label);
    if let Some(text) = job.sections.last_mut() {
        text.format.color = color;
    }
    job
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum Readiness {
    Empty,
    Ready,
}

pub(in crate::ui) fn primary(ui: &mut Ui, icon: &str, label: &str, ready: Readiness) -> bool {
    let button = egui::Button::new(action_label(ui, icon, label, ui.visuals().extreme_bg_color))
        .min_size(egui::vec2(84., 26.));
    ui.add_enabled(
        matches!(ready, Readiness::Ready),
        filled_button(button, accent(ui)),
    )
    .accessible_name(label)
    .clicked()
}

/// Sample one reveal per group. Each action keeps its layout slot and tab stop.
#[derive(Clone, Copy)]
pub(in crate::ui) struct HoverActions(f32);

impl HoverActions {
    pub(in crate::ui) const VISIBLE: Self = Self(1.);

    /// Title bars keep their own animation across gaps between repaints.
    pub(in crate::ui) fn for_title_bar(ui: &Ui) -> Self {
        let id = ui.auto_id_with(("title-actions", ui.ctx().viewport_id()));
        Self(ui.ctx().animate_bool_with_time_and_easing(
            id,
            ui.rect_contains_pointer(ui.max_rect()),
            ui.style().animation_time.min(0.14),
            egui::emath::easing::quadratic_in_out,
        ))
    }

    pub(in crate::ui) fn for_rect(ui: &Ui, rect: egui::Rect) -> Self {
        Self::reveal(ui, ui.auto_id_with("rect-actions"), rect)
    }

    pub(in crate::ui) fn for_card(ui: &Ui) -> Self {
        Self::reveal(ui, ui.unique_id().with("card-actions"), ui.response().rect)
    }

    fn reveal(ui: &Ui, id: egui::Id, rect: egui::Rect) -> Self {
        if !ui.is_rect_visible(rect) {
            return Self(0.);
        }
        Self(interaction(ui, id, ui.rect_contains_pointer(rect).into()))
    }

    /// Keyboard focus reveals the action immediately, even with motion disabled.
    pub(in crate::ui) fn opacity(self, ui: &Ui) -> f32 {
        if self.0 < 1. && ui.memory(|m| m.has_focus(ui.next_auto_id())) {
            1.
        } else {
            self.0
        }
    }

    pub(in crate::ui) fn show<R>(self, ui: &mut Ui, button: impl FnOnce(&mut Ui) -> R) -> R {
        let fade = self.opacity(ui);
        if fade >= 1. {
            return button(ui);
        }
        let previous = ui.opacity();
        ui.multiply_opacity(fade);
        let result = button(ui);
        ui.set_opacity(previous);
        result
    }

    /// Transparent links reserve their space and tab stop without accepting taps.
    pub(in crate::ui) fn link(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
        if ui.opacity() == 0. {
            ui.add(
                egui::Label::new(label)
                    .selectable(false)
                    .sense(egui::Sense::focusable_noninteractive()),
            )
        } else {
            ui.link(label)
        }
    }

    pub(in crate::ui) fn discard(self, ui: &mut Ui, tip: &str) -> bool {
        self.show(ui, |ui| icon_button(ui, "x", tip)).clicked()
    }

    pub(in crate::ui) fn avoid_overlay(rect: egui::Rect) -> egui::UiStackInfo {
        egui::UiStackInfo::default().with_tag_value("copy-overlay", rect)
    }

    pub(in crate::ui) fn copy_overlay(ui: &Ui) -> Option<egui::Rect> {
        ui.stack().iter().find_map(|node| {
            node.tags()
                .get_downcast::<egui::Rect>("copy-overlay")
                .copied()
        })
    }

    /// Both Markdown action rows run right to left, starting with Copy.
    /// Move their hit targets and paint together without changing document layout.
    pub(in crate::ui) fn copy_row(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
        let Some(pill) = Self::copy_overlay(ui) else {
            return draw(ui);
        };
        let id = ui.auto_id_with("copy-row");
        let row = ui.available_rect_before_wrap();
        let previous = ui.read_response(id);
        let size = previous
            .as_ref()
            .map_or(ui.spacing().interact_size, |r| r.rect.size());
        let slot = egui::Align2::RIGHT_TOP.anchor_size(row.right_top(), size);
        let overlap = slot.intersects(pill);
        let room = (row.width() - size.x).max(0.);
        let left = (row.right() - pill.left() + 6.).max(0.);
        let down = (pill.bottom() - row.top() + 6.).max(0.);
        let mut offset = egui::vec2(
            left.min(room) * super::selection(ui, id.with("left"), overlap.into()),
            down * super::selection(ui, id.with("down"), (overlap && left > room).into()),
        );
        // Keep the actions under the pointer when the pill retracts.
        if let Some(last) = previous.filter(|r| ui.rect_contains_pointer(r.rect)) {
            offset.x = offset.x.max(row.right() - last.rect.right()).min(room);
            offset.y = offset.y.max(last.rect.top() - row.top()).min(down);
        }
        let duration = ui.style().animation_time.min(0.14);
        let slide = |axis, value: f32| {
            value.max(
                ui.ctx()
                    .animate_value_with_time(id.with(axis), value, duration),
            )
        };
        let movement = egui::vec2(-slide("x", offset.x), slide("y", offset.y));
        let mut actions = ui.new_child(egui::UiBuilder::new().max_rect(row.translate(movement)));
        draw(&mut actions);
        let rect = actions.min_rect();
        ui.interact(rect, id, egui::Sense::hover());
        ui.advance_cursor_after_rect(rect.translate(-movement));
    }

    pub(in crate::ui) fn copy(self, ui: &mut Ui, text: &str, tip: &str) {
        let id = ui.auto_id_with("copy-feedback");
        let button = self.show(ui, |ui| {
            let checked = ui.opacity() > 0.
                && ui
                    .data(|d| d.get_temp::<f64>(id))
                    .is_some_and(|until| ui.input(|i| i.time) < until);
            icon_button(ui, if checked { "check" } else { "copy" }, tip)
        });
        if button.clicked() {
            let duration = std::time::Duration::from_millis(1500);
            let until = ui.input(|i| i.time) + duration.as_secs_f64();
            ui.ctx().copy_text(text.to_owned());
            ui.data_mut(|d| d.insert_temp(id, until));
            ui.ctx().request_repaint_after(duration);
        }
    }
}

#[test]
fn hovering_one_reply_leaves_siblings_hidden_and_stops_repainting() {
    let ctx = egui::Context::default();
    let mut opacity = [0.; 2];
    for tick in 0..30 {
        let input = egui::RawInput {
            time: Some(f64::from(tick) / 60.),
            events: if tick == 0 {
                vec![egui::Event::PointerMoved(egui::pos2(20., 15.))]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            for amount in &mut opacity {
                ui.scope(|ui| {
                    *amount = HoverActions::for_card(ui).opacity(ui);
                    ui.allocate_space(egui::vec2(100., 30.));
                });
            }
        })
        .drop_without_applying_deltas();
    }
    assert!(opacity[0] > 0.99 && opacity[1] < 0.01, "{opacity:?}");
    assert!(!ctx.has_requested_repaint());
}

#[test]
fn annotation_actions_fade_in_and_out_while_another_window_repaints() {
    let ctx = egui::Context::default();
    let tool = egui::ViewportId::from_hash_of("AI");
    let mut time = 0.;
    let mut frame = |pos| {
        time += 1. / 60.;
        let mut input = egui::RawInput {
            time: Some(time),
            events: vec![egui::Event::PointerMoved(pos)],
            ..Default::default()
        };
        input.viewports.insert(tool, egui::ViewportInfo::default());
        let mut opacity = 0.;
        ctx.run_ui(input.clone(), |ui| {
            ui.scope(|ui| {
                let actions = HoverActions::for_card(ui);
                actions.show(ui, |ui| {
                    opacity = ui.opacity();
                    icon_button(ui, "x", "Dismiss annotation");
                });
            });
        })
        .drop_without_applying_deltas();
        input.viewport_id = tool;
        input.events.clear();
        ctx.run_ui(input, |_| {}).drop_without_applying_deltas();
        opacity
    };

    let outside = egui::pos2(200., 200.);
    let inside = egui::pos2(10., 10.);
    assert_eq!(frame(outside), 0.);
    let entering = frame(inside);
    assert!(entering > 0. && entering < 1.);
    for _ in 0..12 {
        frame(inside);
    }
    assert_eq!(frame(inside), 1., "hover must fully reveal Dismiss");
    let leaving = frame(outside);
    assert!(leaving > 0. && leaving < 1.);
    for _ in 0..12 {
        frame(outside);
    }
    assert_eq!(frame(outside), 0.);
}
