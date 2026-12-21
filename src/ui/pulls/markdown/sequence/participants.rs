//! Participant silhouettes, centered in the worker's header or footer bounds.
use super::Colors;
use crate::shell::markdown::sequence::parser::Kind;
use egui::{Color32, Painter, Rect, Shape, Stroke, StrokeKind, vec2};

impl Colors {
    pub(super) fn participant(&self, p: &Painter, rect: Rect, kind: Kind) {
        let stroke = Stroke::new(1.45, self.accent);
        let fill = self.canvas.lerp_to_gamma(self.accent, 0.12);
        let c = rect.center();
        match kind {
            Kind::Participant => {
                p.rect(rect, 5., fill, stroke, StrokeKind::Inside);
            }
            Kind::Collections => {
                let front = Rect::from_min_max(rect.min + vec2(0., 4.), rect.max - vec2(4., 0.));
                p.rect(
                    front.translate(vec2(4., -4.)),
                    2.,
                    fill,
                    stroke,
                    StrokeKind::Inside,
                );
                p.rect(front, 2., fill, stroke, StrokeKind::Inside);
            }
            Kind::Actor => {
                p.circle(c - vec2(0., 10.), 5., fill, stroke);
                p.line_segment([c - vec2(0., 5.), c + vec2(0., 6.)], stroke);
                p.line_segment([c - vec2(9., 1.), c + vec2(9., -1.)], stroke);
                p.line(
                    vec![c + vec2(-9., 15.), c + vec2(0., 6.), c + vec2(9., 15.)],
                    stroke,
                );
            }
            Kind::Boundary => {
                p.circle(c + vec2(5., 0.), 10., fill, stroke);
                p.line_segment([c - vec2(15., 0.), c - vec2(5., 0.)], stroke);
                p.line_segment([c - vec2(15., 7.), c + vec2(-15., 7.)], stroke);
            }
            Kind::Control => {
                p.circle(c + vec2(0., 3.), 12., fill, stroke);
                p.add(Shape::convex_polygon(
                    vec![c - vec2(4., 9.), c + vec2(4., -15.), c + vec2(4., -3.)],
                    self.canvas,
                    stroke,
                ));
            }
            Kind::Entity => {
                p.circle(c, 13., fill, stroke);
                p.line_segment([c + vec2(-13., 13.), c + vec2(13., 13.)], stroke);
            }
            Kind::Database => cylinder(p, rect.shrink2(vec2(2., 3.)), kind, fill, stroke),
            Kind::Queue => cylinder(p, rect.shrink(1.), kind, fill, stroke),
        }
    }
}

fn cylinder(p: &Painter, rect: Rect, kind: Kind, fill: Color32, stroke: Stroke) {
    let (cap, base, radii, side) = if kind == Kind::Database {
        let offset = vec2(0., 4.);
        let side = vec2(rect.width() / 2., 0.);
        (
            rect.center_top() + offset,
            rect.center_bottom() - offset,
            side + offset,
            side,
        )
    } else {
        let offset = vec2(5., 0.);
        let side = vec2(0., rect.height() / 2.);
        (
            rect.right_center() - offset,
            rect.left_center() + offset,
            side + offset,
            side,
        )
    };
    p.add(Shape::ellipse_filled(base, radii, fill));
    p.add(Shape::ellipse_stroke(base, radii, stroke));
    p.rect_filled(Rect::from_two_pos(cap - side, base + side), 0., fill);
    p.line_segment([cap - side, base - side], stroke);
    p.line_segment([cap + side, base + side], stroke);
    p.add(Shape::ellipse_filled(cap, radii, fill));
    p.add(Shape::ellipse_stroke(cap, radii, stroke));
}
