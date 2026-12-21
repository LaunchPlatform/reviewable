//! Draw prepared paths using the current theme. No parsing during a repaint.
use crate::shell::markdown::LABEL_SIZE;
use egui::{FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2};
use egui_mermaid::layout;

pub(super) fn draw(ui: &mut Ui, flow: &layout::Flow) -> egui::Response {
    let scale = (ui.available_width() / flow.size.0).clamp(0.8, 1.);
    let size = vec2(flow.size.0, flow.size.1) * scale;
    egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .show(ui, |ui| {
            let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
            if !ui.is_rect_visible(rect) {
                return response;
            }
            ui.shrink_clip_rect(rect);
            let painter = ui.painter();
            let at = |(x, y)| rect.min + vec2(x, y) * scale;
            let visuals = ui.visuals();
            let ink = visuals.text_color();
            let stroke = Stroke::new(1.4, visuals.hyperlink_color);
            let fill = visuals.code_bg_color;
            let font = FontId::proportional(LABEL_SIZE * scale);
            for edge in &flow.edges {
                let points: Vec<_> = edge.points.iter().copied().map(at).collect();
                if let [.., prev, tip] = points.as_slice() {
                    let dir = (*tip - *prev).normalized() * scale;
                    let base = *tip - dir * 8.;
                    let wing = dir.rot90() * 4.;
                    painter.add(Shape::convex_polygon(
                        vec![*tip, base + wing, base - wing],
                        ink,
                        Stroke::NONE,
                    ));
                }
                painter.add(Shape::line(points, Stroke::new(1.3, ink)));
            }
            for (index, edge) in flow.edges.iter().enumerate() {
                if !edge.label.is_empty() {
                    let galley = painter.layout_no_wrap(edge.label.clone(), font.clone(), ink);
                    let tag = Rect::from_center_size(at(edge.label_at), galley.size());
                    painter.rect_filled(tag.expand(2.), 2., fill);
                    super::selection::label(
                        ui,
                        &mut response,
                        ("edge", index),
                        tag.center(),
                        galley,
                    );
                }
            }
            for (index, node) in flow.nodes.iter().enumerate() {
                let center = at((node.x, node.y));
                let bounds = Rect::from_center_size(center, vec2(node.w, node.h) * scale);
                if !painter.clip_rect().intersects(bounds) {
                    continue;
                }
                if node.shape == layout::Shape::Diamond {
                    painter.add(Shape::convex_polygon(
                        vec![
                            bounds.center_top(),
                            bounds.right_center(),
                            bounds.center_bottom(),
                            bounds.left_center(),
                        ],
                        fill,
                        stroke,
                    ));
                } else {
                    let radius = if node.shape == layout::Shape::Round {
                        9.
                    } else {
                        3.
                    };
                    painter.rect(bounds, radius, fill, stroke, StrokeKind::Inside);
                }
                let galley = painter.layout_no_wrap(node.label.clone(), font.clone(), ink);
                super::selection::label(ui, &mut response, ("node", index), center, galley);
            }
            response
        })
        .inner
}
