//! Horizontal scrolling leaves Zen's cursor, selection and navigation level alone.
use egui::{Key, Modifiers};

#[derive(Default)]
pub(in crate::ui) struct PanKeys {
    prefix: Option<f64>,
    pub(in crate::ui) delta: PanDelta,
}

#[derive(Default)]
pub(in crate::ui) struct PanDelta {
    columns: f32,
    half_pages: f32,
}

impl PanDelta {
    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.columns == 0. && self.half_pages == 0.
    }
}

impl PanKeys {
    pub(in crate::ui) fn press(&mut self, key: Key, modifiers: Modifiers, now: f64) -> bool {
        let prefixed = self.prefix.take().is_some_and(|t| now - t <= 0.55);
        match key {
            Key::Z if modifiers.is_none() => self.prefix = Some(now),
            Key::ArrowLeft | Key::ArrowRight if modifiers.is_none() => {
                self.delta.columns += if key == Key::ArrowLeft { -8. } else { 8. };
            }
            Key::H | Key::L
                if prefixed && (modifiers.is_none() || modifiers == Modifiers::SHIFT) =>
            {
                let direction = if key == Key::H { -1. } else { 1. };
                if modifiers.shift {
                    self.delta.half_pages += direction;
                } else {
                    self.delta.columns += direction;
                }
            }
            _ => return false,
        }
        true
    }
}

#[derive(Default)]
pub(in crate::ui) struct HorizontalPan {
    pub(in crate::ui) pending: PanDelta,
    pub(super) target: Option<f32>,
    split: Option<(u8, Option<crate::ui::nav::Cursor>, f32)>,
}

impl HorizontalPan {
    pub(super) fn offset(&self, side: u8) -> Option<f32> {
        self.split.filter(|s| s.0 == side).map(|s| s.2)
    }
}

impl super::CodeState {
    /// Use the last painted rows so one key moves all visible lines together,
    /// including short lines. Split panes share only their vertical scrollbar.
    pub(super) fn prepare_pan(
        &mut self,
        ctx: &egui::Context,
        side: Option<u8>,
        cursor: Option<crate::ui::nav::Cursor>,
    ) -> Option<f32> {
        let delta = std::mem::take(&mut self.pan.pending);
        if self
            .pan
            .split
            .is_some_and(|(s, c, _)| Some(s) != side || c != cursor)
        {
            self.pan.split = None;
        }
        if delta.is_empty() {
            return None;
        }
        let font = crate::ui::appearance::code_metrics(ctx).font;
        let glyph = ctx.fonts_mut(|f| f.glyph_width(&font, '0'));
        let step = |width: f32| delta.columns * glyph + delta.half_pages * width * 0.5;
        let viewport = self.viewport?;
        let Some(side) = side else {
            return Some((self.scroll_offset?.x + step(viewport.width())).max(0.));
        };
        let (row, overflow) = self
            .geoms
            .iter()
            .filter(|g| g.side == side && g.line_no.is_some() && g.rect.intersects(viewport))
            .map(|g| (g, g.galley.rect.width() - (g.rect.right() - g.text_left)))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let current = row.text_left - row.origin.x;
        let next = (current + step(row.rect.width())).clamp(0., overflow.max(0.));
        self.pan.split = Some((side, cursor, next));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_only_claims_an_immediate_unmodified_or_shifted_motion() {
        let mut pan = PanKeys::default();
        assert!(!pan.press(Key::ArrowLeft, Modifiers::ALT, 0.));
        assert!(!pan.press(Key::ArrowRight, Modifiers::SHIFT, 0.));
        assert!(!pan.press(Key::L, Modifiers::NONE, 0.));
        assert!(pan.press(Key::Z, Modifiers::NONE, 1.));
        assert!(!pan.press(Key::H, Modifiers::NONE, 2.));
        assert!(pan.press(Key::Z, Modifiers::NONE, 3.));
        assert!(!pan.press(Key::J, Modifiers::NONE, 3.1));
        assert!(!pan.press(Key::L, Modifiers::NONE, 3.2));
        assert!(pan.delta.is_empty());
    }
}
