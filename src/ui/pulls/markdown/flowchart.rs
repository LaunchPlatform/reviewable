//! Draw prepared paths using the current theme. No parsing during a repaint.
use crate::shell::markdown::{Flowchart, LABEL_SIZE};
use crate::ui::mermaid::Diagram;
use egui::{Align2, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui, vec2};
use egui_mermaid::layout;

pub(super) fn show(ui: &mut Ui, chart: &Flowchart) {
    let id = ui.auto_id_with(("mermaid", &chart.source));
    let mut view = ui
        .data(|data| data.get_temp::<Diagram>(id))
        .unwrap_or_default();
    view.show(ui, "Flowchart", &chart.source, |ui| draw(ui, chart));
    ui.data_mut(|data| data.insert_temp(id, view));
}

fn draw(ui: &mut Ui, chart: &Flowchart) {
    let flow = &chart.flow;
    let scale = (ui.available_width() / flow.size.0).clamp(0.8, 1.);
    let size = vec2(flow.size.0, flow.size.1) * scale;
    let area = egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            if !ui.is_rect_visible(rect) {
                return;
            }
            let painter = ui.painter_at(rect);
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
            for edge in &flow.edges {
                if !edge.label.is_empty() {
                    let galley = painter.layout_no_wrap(edge.label.clone(), font.clone(), ink);
                    let tag = Rect::from_center_size(at(edge.label_at), galley.size());
                    painter.rect_filled(tag.expand(2.), 2., fill);
                    painter.galley(tag.min, galley, ink);
                }
            }
            for node in &flow.nodes {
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
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    &node.label,
                    font.clone(),
                    ink,
                );
            }
        });
    ui.interact(area.inner_rect, area.id.with("source"), Sense::click())
        .context_menu(|ui| {
            if ui.button("Copy Mermaid source").clicked() {
                ui.ctx().copy_text(chart.source.clone());
                ui.close();
            }
        });
}
