//! Orthogonal sequence paths, including the four points of a self-call.
use crate::shell::markdown::sequence::parser::{Arrow, Central, Head};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};

/// Clip before allocating dashes. Preserve their phase relative to the original
/// line so lifelines don't appear to slide as the document scrolls.
pub(super) fn dashes(p: &Painter, [a, b]: [Pos2; 2], stroke: Stroke, length: f32) {
    let clip = p.clip_rect().expand(stroke.width);
    if !clip.intersects(Rect::from_two_pos(a, b)) {
        return;
    }
    let visible_start = clip.clamp(a);
    let skipped = (visible_start - a).length();
    let start = visible_start - (b - a).normalized() * (skipped % (2. * length));
    p.extend(Shape::dashed_line(
        &[start, clip.clamp(b)],
        stroke,
        length,
        length,
    ));
}

pub(super) fn message(p: &Painter, points: &[Pos2], offset: Vec2, arrow: Arrow, ink: Color32) {
    let stroke = Stroke::new(1.45, ink);
    for (i, [a, b]) in points.array_windows().enumerate() {
        let (mut start, mut end) = (*a + offset, *b + offset);
        let direction = (end - start).normalized();
        if i == 0 {
            if matches!(arrow.central, Central::Start | Central::Both) {
                p.circle_filled(start, 4., ink);
                start += direction * 4.;
            }
            if arrow.bidirectional {
                start += direction * head(p, start, -direction, arrow.head, ink);
            }
        }
        if i + 2 == points.len() {
            if matches!(arrow.central, Central::End | Central::Both) {
                p.circle_filled(end, 4., ink);
                end -= direction * 6.;
            }
            end -= direction * head(p, end, direction, arrow.head, ink);
        }
        if arrow.dashed {
            dashes(p, [start, end], stroke, 3.5);
        } else {
            p.line_segment([start, end], stroke);
        }
    }
}

/// Returns the inset for the shaft, to keep it from sticking out of the tip.
fn head(p: &Painter, tip: Pos2, dir: Vec2, kind: Head, ink: Color32) -> f32 {
    let base = tip - dir * 9.;
    let wing = vec2(0., 6.);
    let triangle = |a, b, c| p.add(Shape::convex_polygon(vec![a, b, c], ink, Stroke::NONE));
    let stroke = Stroke::new(1.8, ink);
    match kind {
        Head::None => 0.,
        Head::Filled => {
            triangle(tip, base + wing * 0.8, base - wing * 0.8);
            7.
        }
        Head::Open => {
            let notch = tip - dir * 5.;
            triangle(tip, base + wing, notch);
            triangle(tip, base - wing, notch);
            3.
        }
        Head::Cross => {
            let center = tip - dir * 4.;
            for d in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
                p.line_segment([center - d, center + d], stroke);
            }
            4.
        }
        Head::Top | Head::Bottom => {
            let corner = if kind == Head::Top {
                base - wing
            } else {
                base + wing
            };
            triangle(tip, corner, base);
            1.
        }
        Head::TopStick | Head::BottomStick => {
            let corner = if kind == Head::TopStick {
                base - wing
            } else {
                base + wing
            };
            p.line_segment([tip, corner], stroke);
            0.
        }
    }
}
