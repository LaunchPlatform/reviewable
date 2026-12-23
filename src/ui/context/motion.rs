//! Animate the reserved row and clip the full-size content to it. Text never scales.
use crate::ui::{CodeState, kit::narrow_f32, viewer::DRAFT_KEY};
use egui::Context;

#[derive(Clone, Copy)]
pub(in crate::ui) enum Entry {
    Submitted,
    Restored,
}

pub(in crate::ui) struct Motion {
    from: f32,
    start: Option<f64>,
    fade: bool,
}

impl Motion {
    pub(in crate::ui) fn restore() -> Self {
        Self {
            from: 16.,
            start: None,
            fade: true,
        }
    }

    pub(in crate::ui) fn begin(&mut self, now: f64) {
        self.start.get_or_insert(now);
    }

    pub(in crate::ui) fn frame(&self, now: f64, target: f32) -> (f32, f32) {
        let duration = if self.fade { 0.28 } else { 0.20 };
        let remaining =
            1. - narrow_f32(((now - self.start.unwrap_or(now)) / duration).clamp(0., 1.));
        // Cubic ease-out for the row. Fade independently of the text layout.
        let height = target + (self.from - target) * remaining.powi(3);
        let opacity = if self.fade {
            1. - remaining.powi(2)
        } else {
            1.
        };
        (height, opacity)
    }
}

pub(super) fn prepare(ctx: &Context, code: &mut CodeState, entry: &mut Option<(u64, Entry)>) {
    let now = ctx.input(|i| i.time);
    if let Some((key, kind)) = *entry
        && code.agent_blocks.iter().any(|b| b.key == key)
    {
        *entry = None;
        let motion = match kind {
            Entry::Submitted => Motion {
                from: code.review_heights.get(&DRAFT_KEY).copied().unwrap_or(178.),
                start: None,
                fade: false,
            },
            Entry::Restored => Motion::restore(),
        };
        code.annotation_motion.insert(key, motion);
    }
    code.annotation_motion.retain(|key, motion| {
        let Some(block) = code.agent_blocks.iter_mut().find(|b| b.key == *key) else {
            return false;
        };
        let target = code.review_heights.get(key).copied().unwrap_or(motion.from);
        let (height, _) = motion.frame(now, target);
        if motion.start.is_some() {
            if (target - height).abs() < 0.25 {
                return false;
            }
            ctx.request_repaint();
        }
        block.measured_height_bits = Some(height.to_bits());
        true
    });
}

pub(in crate::ui) fn opacity(ctx: &Context, code: &mut CodeState, key: u64) -> f32 {
    let Some(motion) = code.annotation_motion.get_mut(&key) else {
        return 1.;
    };
    let now = ctx.input(|i| i.time);
    motion.begin(now);
    ctx.request_repaint();
    motion.frame(now, 0.).1
}

pub(in crate::ui) fn resize(ctx: &Context, code: &mut CodeState, key: u64, shown: f32) {
    if code.review_heights.contains_key(&key) {
        code.annotation_motion.entry(key).or_insert_with(|| Motion {
            from: shown,
            start: Some(ctx.input(|i| i.time)),
            fade: false,
        });
        ctx.request_repaint();
    }
}

#[test]
fn restore_fades_and_eases_to_the_measured_height_without_overshoot() {
    let mut motion = Motion::restore();
    motion.begin(1.);
    assert_eq!(motion.frame(1., 200.), (16., 0.));
    let (height, alpha) = motion.frame(1.14, 200.);
    assert!(height > 108. && height < 200.);
    assert!(alpha > 0. && alpha < 1.);
    assert_eq!(motion.frame(1.3, 200.), (200., 1.));
}

/// Keep the same line height through the initial delay and every breath.
fn thinking(ui: &mut egui::Ui) {
    use crate::ui::{app::PROGRESS_SHOW_DELAY, review::thread};
    let now = ui.input(|i| i.time);
    let id = ui.scope_id().with("thinking-start");
    let start = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let elapsed = now - start - PROGRESS_SHOW_DELAY.as_secs_f64();
    let animated = ui.style().animation_time > 0.;
    let alpha = if elapsed < 0. {
        0.
    } else if animated {
        let pulse = 0.81 - 0.19 * (elapsed * std::f64::consts::TAU / 2.2).cos();
        narrow_f32(pulse * (elapsed / 0.18).min(1.))
    } else {
        1.
    };
    let color = thread::accent(ui).gamma_multiply(alpha);
    let line = ui.label(thread::icon_label(ui, "sparkle", "Thinking…", color));
    if ui.is_rect_visible(line.rect) {
        if elapsed < 0. {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(-elapsed));
        } else if animated {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(32));
        }
    }
}

pub(in crate::ui) fn chat_progress(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        thinking(ui);
    } else {
        ui.add(egui::Label::new(text).wrap());
    }
}

#[derive(Clone, Copy)]
struct Reveal {
    frame: u64,
    from: f32,
    target: f32,
    start: Option<f64>,
}

/// Only a visible pending turn arms the reveal. History opens fully laid out.
pub(in crate::ui) fn pending_answer(ui: &mut egui::Ui) {
    let id = ui.scope_id().with("answer-reveal");
    let line = ui.push_id("waiting", thinking).response;
    if ui.is_rect_visible(line.rect) {
        let state = Reveal {
            frame: ui.ctx().cumulative_frame_nr(),
            from: line.rect.height(),
            target: line.rect.height(),
            start: None,
        };
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}

pub(in crate::ui) fn reveal_answer(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let id = ui.scope_id().with("answer-reveal");
    let frame = ui.ctx().cumulative_frame_nr();
    let previous = ui.data(|d| d.get_temp::<Reveal>(id));
    let mut answer = egui::UiBuilder::new().id_salt("answer");
    let Some(mut motion) =
        previous.filter(|m| frame <= m.frame + 1 && ui.style().animation_time > 0.)
    else {
        ui.scope_builder(answer, body);
        return false;
    };
    let now = ui.input(|i| i.time);
    let start = *motion.start.get_or_insert(now);
    let progress = narrow_f32(((now - start) / 0.34).clamp(0., 1.));
    if progress >= 1. {
        ui.data_mut(|d| d.remove::<Reveal>(id));
        ui.scope_builder(answer, body);
        return false;
    }
    let bounds = ui.available_rect_before_wrap();
    if progress < 0.25 {
        let mut waiting = ui.new_child(egui::UiBuilder::new().id_salt("waiting"));
        waiting.multiply_opacity(1. - progress * 4.);
        thinking(&mut waiting);
    }
    // Measure at full width even while clipped. Only the visible height moves the code below.
    let ease = egui::emath::easing::cubic_out(progress);
    let height = egui::lerp(motion.from..=motion.target, ease);
    let lift = egui::vec2(0., 6. * (1. - ease));
    answer = answer.max_rect(bounds.translate(lift));
    let mut child = ui.new_child(answer);
    let mut clip = bounds;
    clip.set_height(height);
    child.shrink_clip_rect(clip);
    child.multiply_opacity(egui::emath::easing::quadratic_in_out(progress));
    body(&mut child);
    let mut rect = child.min_rect().translate(-lift);
    motion.target = rect.height();
    motion.frame = frame;
    ui.data_mut(|d| d.insert_temp(id, motion));
    rect.set_height(height);
    ui.advance_cursor_after_rect(rect);
    ui.ctx().request_repaint();
    true
}

#[test]
fn completed_answer_opens_once_without_replaying_history() {
    use super::Status::{Complete, Pending};
    let ctx = Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let frame = |time: f64, status: super::Status| {
        let mut height = 0.;
        ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..egui::RawInput::default()
            },
            |ui| {
                let row = ui.scope(|ui| {
                    if status == super::Status::Pending {
                        pending_answer(ui);
                    } else {
                        reveal_answer(ui, |ui| {
                            ui.allocate_space(egui::vec2(220., 160.));
                        });
                    }
                });
                height = row.response.rect.height();
            },
        )
        .drop_without_applying_deltas();
        height
    };
    assert_eq!(frame(0., Complete), 160.);
    let initial = frame(1., Pending);
    assert_eq!(frame(1.1, Complete), initial);
    let middle = frame(1.24, Complete);
    assert!(initial < middle && middle < 160.);
    assert_eq!(frame(1.5, Complete), 160.);
    assert_eq!(frame(2., Complete), 160.);
}
