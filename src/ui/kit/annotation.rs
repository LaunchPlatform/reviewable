//! Identity follows the annotation across surfaces. Diff side, resolution and
//! pending status are independent of who wrote it.
use crate::ui::appearance::Shade;
use egui::{Color32, Frame, Stroke, Ui};

const ANNOTATION_PADDING: i8 = 10;

/// Put the accent in the gutter so the first content pixel aligns with source text.
pub(in crate::ui) fn annotation_inset(gutter: f32) -> f32 {
    (gutter - f32::from(ANNOTATION_PADDING)).max(0.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum AnnotationKind {
    Ai,
    Review,
}

impl AnnotationKind {
    pub(in crate::ui) const fn label(self) -> &'static str {
        match self {
            Self::Ai => "AI annotation",
            Self::Review => "Review comment",
        }
    }

    pub(in crate::ui) const fn icon(self) -> &'static str {
        match self {
            Self::Ai => "sparkle",
            Self::Review => "chat-circle",
        }
    }

    pub(in crate::ui) fn color(self, ui: &Ui) -> Color32 {
        self.ink(Shade::current(ui))
    }

    pub(in crate::ui) const fn ink(self, shade: Shade) -> Color32 {
        match (self, shade) {
            (Self::Ai, Shade::Dark) => Color32::from_rgb(218, 193, 255),
            (Self::Ai, Shade::Light) => Color32::from_rgb(103, 53, 173),
            (Self::Review, Shade::Dark) => Color32::from_rgb(255, 193, 66),
            (Self::Review, Shade::Light) => Color32::from_rgb(124, 70, 0),
        }
    }

    /// Inline cards share their geometry regardless of provider or diff side.
    pub(in crate::ui) fn frame(self, ui: &Ui) -> Frame {
        Frame::new()
            .fill(ui.visuals().window_fill())
            .stroke(Stroke::new(1., self.color(ui).gamma_multiply(0.72)))
            .corner_radius(5)
            .inner_margin(10)
    }

    pub(in crate::ui) fn marker(self, ui: &Ui, name: &str) -> egui::text::LayoutJob {
        super::action_label(ui, self.icon(), name, self.color(ui))
    }

    pub(in crate::ui) fn heading(self, ui: &mut Ui, name: &str) {
        ui.label(self.marker(ui, name))
            .accessible_name(name)
            .on_hover_text(self.label());
    }

    pub(in crate::ui) fn show<R>(
        self,
        ui: &mut Ui,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<R> {
        let color = self.color(ui);
        let block = Frame::new()
            .inner_margin(ANNOTATION_PADDING)
            .fill(ui.visuals().faint_bg_color)
            .outer_margin(egui::Margin::symmetric(0, 2))
            .show(ui, |ui| {
                let width = match crate::ui::appearance::code_metrics(ui.ctx()).annotation_width {
                    crate::settings::AnnotationWidth::Reading => ui
                        .available_width()
                        .min(800. - 2. * f32::from(ANNOTATION_PADDING)),
                    crate::settings::AnnotationWidth::Full => ui.available_width(),
                };
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 8.;
                content(ui)
            });
        let edge = block.response.rect.shrink2(egui::vec2(0., 2.));
        ui.painter().line_segment(
            [edge.left_top(), edge.left_bottom()],
            Stroke::new(2., color),
        );
        block
    }
}

#[test]
fn annotation_labels_remain_readable_on_cards_and_selected_controls() {
    fn luminance(color: Color32) -> f32 {
        let [r, g, b, _] = egui::Rgba::from(color).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    for (shade, visuals) in [
        (Shade::Dark, egui::Visuals::dark()),
        (Shade::Light, egui::Visuals::light()),
    ] {
        for kind in [AnnotationKind::Ai, AnnotationKind::Review] {
            let ink = luminance(kind.ink(shade));
            for background in [visuals.window_fill(), visuals.selection.bg_fill] {
                let bg = luminance(background);
                let contrast = (ink.max(bg) + 0.05) / (ink.min(bg) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{kind:?} on {background:?} has only {contrast}:1 contrast"
                );
            }
        }
    }
}
