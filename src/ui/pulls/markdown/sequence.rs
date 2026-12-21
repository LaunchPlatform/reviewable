//! Paint the worker's sequence scene at its measured size, even in narrow panes.
mod arrows;
mod participants;
#[cfg(test)]
mod tests;

use crate::shell::markdown::{
    LABEL_SIZE,
    sequence::layout::{Panel, Primitive, Scene, Text},
};
use crate::ui::{kit, review::thread::accent};
use egui::{Align, Color32, FontId, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, vec2};

pub(super) fn draw(ui: &mut Ui, scene: &Scene) -> Response {
    egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .show(ui, |ui| {
            let (rect, mut response) = ui.allocate_exact_size(scene.size, Sense::click());
            if ui.is_rect_visible(rect) {
                ui.shrink_clip_rect(rect);
                paint(ui, scene, rect, &mut response);
            }
            response
        })
        .inner
}

fn paint(ui: &mut Ui, scene: &Scene, rect: Rect, response: &mut Response) {
    let p = ui.painter_at(rect);
    let offset = rect.min.to_vec2();
    let mut colors = Colors {
        canvas: ui.visuals().panel_fill,
        ink: ui.visuals().strong_text_color(),
        accent: accent(ui),
        amber: Color32::from_rgb(230, 169, 52),
        tints: Vec::new(),
    };
    // Account for arrowheads and strokes extending beyond the logical paths.
    let visible = p.clip_rect().translate(-offset).expand(12.);
    for (id, item) in scene.items.iter().enumerate() {
        if !visible.intersects(item.bounds()) {
            continue;
        }
        match item {
            Primitive::Lifeline(points) => {
                let stroke = Stroke::new(1., colors.accent.gamma_multiply(0.65));
                arrows::dashes(&p, points.map(|pt| pt + offset), stroke, 5.);
            }
            Primitive::Divider(points) => {
                let stroke = Stroke::new(1.2, colors.frame());
                arrows::dashes(&p, points.map(|pt| pt + offset), stroke, 4.);
            }
            Primitive::Message { points, arrow } => {
                arrows::message(&p, points, offset, *arrow, colors.ink);
            }
            Primitive::Panel { rect, kind } => colors.panel(&p, rect.translate(offset), *kind),
            Primitive::Text { rect, label, kind } => {
                let rect = rect.translate(offset);
                let galley = colors.text(&p, rect, label, *kind);
                super::selection::label(ui, response, id, rect.center(), galley);
            }
            Primitive::Symbol { rect, kind } => {
                colors.participant(&p, rect.translate(offset), *kind);
            }
            Primitive::Links { rect, links } => {
                link_menu(ui, id, rect.translate(offset), links);
            }
        }
    }
}

struct Colors {
    canvas: Color32,
    ink: Color32,
    accent: Color32,
    amber: Color32,
    tints: Vec<(Rect, Color32)>,
}

impl Colors {
    fn frame(&self) -> Color32 {
        self.canvas.lerp_to_gamma(self.accent, 0.65)
    }

    fn panel(&mut self, p: &Painter, rect: Rect, kind: Panel) {
        let (radius, fill, stroke) = match kind {
            Panel::Participant(participant) => return self.participant(p, rect, participant),
            Panel::Group(color) | Panel::Highlight(color) => {
                // Limit even nested user colors to a tint on the current theme.
                let fill = match color {
                    Some(Color32::TRANSPARENT) => Color32::TRANSPARENT,
                    Some(c) => {
                        let alpha = f32::from(c.a()) / 255.;
                        self.canvas
                            .lerp_to_gamma(c.to_opaque(), 0.22 * alpha.sqrt())
                    }
                    None => self.canvas.lerp_to_gamma(self.ink, 0.045),
                };
                self.tints.push((rect, fill));
                let stroke = if matches!(kind, Panel::Group(_)) {
                    Stroke::new(1., self.frame().gamma_multiply(0.6))
                } else {
                    Stroke::NONE
                };
                (4., fill, stroke)
            }
            Panel::Frame => (3., Color32::TRANSPARENT, Stroke::new(1.3, self.frame())),
            Panel::Activation => (
                1.,
                self.canvas.lerp_to_gamma(self.accent, 0.32),
                Stroke::new(1.2, self.accent),
            ),
            Panel::Note => (
                3.,
                self.canvas.lerp_to_gamma(self.amber, 0.18),
                Stroke::new(1., self.amber.gamma_multiply(0.85)),
            ),
            Panel::Tag => (
                3.,
                self.canvas.lerp_to_gamma(self.accent, 0.17),
                Stroke::new(1., self.frame()),
            ),
            Panel::Number => (rect.height() / 2., self.accent, Stroke::NONE),
        };
        p.rect(rect, radius, fill, stroke, StrokeKind::Inside);
    }

    fn text(
        &self,
        p: &Painter,
        rect: Rect,
        label: &str,
        kind: Text,
    ) -> std::sync::Arc<egui::Galley> {
        let ink = match kind {
            Text::Title | Text::Tag => self.accent,
            Text::Number => self.canvas,
            Text::Label | Text::Plain => self.ink,
        };
        let mut job = egui::text::LayoutJob::simple(
            label.to_owned(),
            FontId::proportional(LABEL_SIZE),
            ink,
            f32::INFINITY,
        );
        job.halign = Align::Center;
        let galley = p.layout_job(job);
        if matches!(kind, Text::Label) {
            // Long messages and branch labels can span intervening lifelines.
            let mask = Rect::from_center_size(rect.center(), galley.size()).expand2(vec2(3., 1.));
            p.rect_filled(mask, 2., self.canvas);
            // Restore each visible group and rect tint in paint order so the
            // mask stays invisible, even when a label crosses two groups.
            for &(area, fill) in &self.tints {
                if area.intersects(mask) {
                    p.rect_filled(area.intersect(mask), 0., fill);
                }
            }
        }
        galley
    }
}

fn link_menu(ui: &mut Ui, id: usize, rect: Rect, links: &[(String, String)]) {
    // IDs are based on scene order, independent of which participants are visible.
    let response = ui
        .interact(rect, ui.scope_id().with(("links", id)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Participant links");
    let (icon, font) =
        kit::phosphor_icon("link").unwrap_or(('↗', FontId::proportional(LABEL_SIZE)));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        font,
        accent(ui),
    );
    egui::Popup::menu(&response).show(|ui| {
        ui.set_max_width(300.);
        for (label, url) in links {
            ui.hyperlink_to(label, url);
        }
    });
}
