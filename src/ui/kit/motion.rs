//! Paint-only transitions. A scrolled-away row must not leave a permanent
//! animation behind, even when its ID contains a file path or commit hash.
use egui::{Id, Ui, cache::FramePublisher};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Toggle {
    On,
    Off,
}

impl From<bool> for Toggle {
    fn from(value: bool) -> Self {
        if value { Self::On } else { Self::Off }
    }
}

impl Toggle {
    pub(in crate::ui) fn is_on(self) -> bool {
        self == Self::On
    }
}

#[derive(Clone, Copy)]
struct Fade {
    time: f64,
    position: f32,
}

// egui's shared memory caches advance on every window's pass. Age each
// window's fades only when that window paints, even with a tool popped out.
#[derive(Default)]
struct Fades(egui::ViewportIdMap<FramePublisher<Id, Fade>>);

impl egui::Plugin for Fades {
    fn debug_name(&self) -> &'static str {
        "Interaction fades"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        ui.input(|input| self.0.retain(|id, _| input.raw.viewports.contains_key(id)));
        if let Some(cache) = self.0.get_mut(&ui.ctx().viewport_id()) {
            cache.evict_cache();
        }
    }
}

/// Hover/reveal starts transparent, including when the pointer is already inside.
pub(in crate::ui) fn interaction(ui: &Ui, id: Id, target: Toggle) -> f32 {
    fade(ui, id, target, None)
}

/// An existing choice must already be selected when its page opens.
pub(in crate::ui) fn selection(ui: &Ui, id: Id, target: Toggle) -> f32 {
    fade(ui, id.with("selection"), target, Some(target))
}

fn fade(ui: &Ui, id: Id, target: Toggle, initial: Option<Toggle>) -> f32 {
    let end = f32::from(target.is_on());
    let duration = ui.style().animation_time.min(0.14);
    if duration <= 0.0 {
        return end;
    }
    let (time, dt) = ui.input(|i| (i.time, i.stable_dt));
    let t = {
        let fades = ui.ctx().plugin_or_default::<Fades>();
        let mut fades = fades.lock();
        let cache = fades.0.entry(ui.ctx().viewport_id()).or_default();
        let previous = cache.get(&id).copied();
        let mut t = previous.map_or_else(
            || f32::from(initial.is_some_and(Toggle::is_on)),
            |f| f.position,
        );
        // A second layout pass at the same timestamp must not advance motion.
        if previous.is_none_or(|f| f.time < time) {
            let step = dt.min(0.05) / duration;
            t += (end - t).clamp(-step, step);
        }
        if t > 0.0 || initial.is_some() {
            cache.set(id, Fade { time, position: t });
        }
        t
    };
    if (t - end).abs() > f32::EPSILON {
        ui.ctx().request_repaint();
    }
    egui::emath::easing::quadratic_in_out(t)
}

#[cfg(test)]
mod tests {
    use super::{Fades, Toggle, interaction, selection};
    use egui::{Context, RawInput, cache::CacheTrait};

    #[test]
    fn scrolling_drops_old_ids_and_stationary_hover_stops_repainting() {
        let ctx = Context::default();
        let frame = |tick: i32, row: i32| {
            let input = RawInput {
                time: Some(f64::from(tick) / 60.),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let id = ui.make_persistent_id(row);
                interaction(ui, id, Toggle::On);
                selection(ui, id, Toggle::Off);
            })
            .drop_without_applying_deltas();
        };
        for row in 0..100 {
            frame(row, row);
        }
        let count = ctx.plugin::<Fades>().lock().0[&egui::ViewportId::ROOT].len();
        assert!(count <= 4, "retained {count} fades for one visible row");
        for tick in 100..130 {
            frame(tick, 99);
        }
        assert!(!ctx.has_requested_repaint(), "a settled hover must go idle");
    }

    #[test]
    fn disabled_motion_has_no_invisible_first_frame_or_lingering_exit() {
        let ctx = Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.);
        for target in [Toggle::On, Toggle::Off] {
            ctx.run_ui(RawInput::default(), |ui| {
                let opacity = interaction(ui, ui.make_persistent_id("toolbar"), target);
                assert_eq!(opacity, f32::from(target.is_on()));
            })
            .drop_without_applying_deltas();
        }
    }
}
