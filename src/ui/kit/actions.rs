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

/// Collect Copy targets in this UI subtree for overlays drawn later in the pass.
#[derive(Clone, Default)]
pub(in crate::ui) struct CopyTargets(std::sync::Arc<egui::epaint::mutex::Mutex<Vec<egui::Rect>>>);

impl CopyTargets {
    pub(in crate::ui) fn stack_info(&self) -> egui::UiStackInfo {
        egui::UiStackInfo::default().with_tag_value("copy-targets", self.clone())
    }

    pub(in crate::ui) fn take_rects(&self) -> Vec<egui::Rect> {
        std::mem::take(&mut *self.0.lock())
    }
}

/// Sample one reveal per group. Each action keeps its layout slot and tab stop.
#[derive(Clone, Copy)]
pub(in crate::ui) struct HoverActions(f32);

impl HoverActions {
    /// Title bars can live in different native windows. Keep their fades
    /// across intervening viewport passes, which evict the per-frame row cache.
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

    pub(in crate::ui) fn copy(self, ui: &mut Ui, text: &str, tip: &str) {
        let id = ui.auto_id_with("copy-feedback");
        let button = self.show(ui, |ui| {
            let checked = ui.opacity() > 0.
                && ui
                    .data(|d| d.get_temp::<f64>(id))
                    .is_some_and(|until| ui.input(|i| i.time) < until);
            icon_button(ui, if checked { "check" } else { "copy" }, tip)
        });
        // Track the slot even while hidden so revealing Copy never moves the overlay.
        if let Some(targets) = ui
            .stack()
            .iter()
            .find_map(|node| node.tags().get_downcast::<CopyTargets>("copy-targets"))
        {
            targets.0.lock().push(button.interact_rect);
        }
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
