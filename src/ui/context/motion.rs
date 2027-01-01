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
        && code.ai_annotations.iter().any(|b| b.key == key)
    {
        *entry = None;
        let motion = match kind {
            Entry::Submitted => Motion {
                from: code
                    .annotation_heights
                    .get(&DRAFT_KEY)
                    .copied()
                    .unwrap_or(178.),
                start: None,
                fade: false,
            },
            Entry::Restored => Motion::restore(),
        };
        code.annotation_motion.insert(key, motion);
    }
    code.annotation_motion.retain(|key, motion| {
        let Some(block) = code.ai_annotations.iter_mut().find(|b| b.key == *key) else {
            return false;
        };
        let target = code
            .annotation_heights
            .get(key)
            .copied()
            .unwrap_or(motion.from);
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
    if code.annotation_heights.contains_key(&key) {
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
