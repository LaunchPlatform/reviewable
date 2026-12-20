//! Offline diagram fixtures. Both views of the sequence use the same messages.
use super::{accent, green, red};
use egui::{Align2, Color32, FontId, Stroke, Ui, vec2};
use std::fmt::Write as _;

fn flow(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 116.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(area, 6, ui.visuals().extreme_bg_color);
    let lookup =
        egui::Rect::from_center_size(area.left_center() + vec2(65.0, 0.0), vec2(104.0, 34.0));
    let node = |rect: egui::Rect, color: Color32, label: &str| {
        painter.rect_filled(rect, 5, color.gamma_multiply(0.1));
        painter.rect_stroke(
            rect,
            5,
            Stroke::new(1.0, color.gamma_multiply(0.65)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(12.0),
            color,
        );
    };
    node(lookup, accent(ui), "cache.get");
    for (offset, color, branch, label) in [
        (-25.0, green(ui), "Hit", "Return clone"),
        (25.0, red(ui), "Miss", "Parse + store"),
    ] {
        let target = egui::Rect::from_center_size(
            area.right_center() + vec2(-76.0, offset),
            vec2(126.0, 34.0),
        );
        let origin = lookup.right_center();
        let fork = origin + vec2(16.0, 0.0);
        let elbow = fork + vec2(0.0, offset);
        let end = target.left_center();
        let stroke = Stroke::new(1.5, color);
        painter.line_segment([origin, fork], Stroke::new(1.5, accent(ui)));
        painter.line_segment([fork, elbow], stroke);
        painter.line_segment([elbow, end - vec2(12.0, 0.0)], stroke);
        painter.arrow(end - vec2(14.0, 0.0), vec2(14.0, 0.0), stroke);
        painter.text(
            elbow.lerp(end, 0.5) - vec2(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            branch,
            FontId::proportional(12.0),
            color,
        );
        node(target, color, label);
    }
}

const ACTORS: [&str; 4] = ["Caller", "Loader", "Cache", "Parser"];
const MESSAGES: [(usize, usize, &str); 7] = [
    (0, 1, "load(id)"),
    (1, 2, "get(id)"),
    (2, 1, "Miss"),
    (1, 3, "parse(id)"),
    (3, 1, "Tree"),
    (1, 2, "insert(id, clone)"),
    (1, 0, "Tree"),
];

fn mermaid() -> String {
    let mut source = String::from("sequenceDiagram\n");
    for (from, to, label) in MESSAGES {
        let arrow = if from < to { "->>" } else { "-->>" };
        let _ = writeln!(source, "    {}{arrow}{}: {label}", ACTORS[from], ACTORS[to]);
    }
    source
}

const FLOW: &str = "flowchart LR
    A[cache.get] -->|Hit| B[Return clone]
    A -->|Miss| C[Parse + store]";

#[derive(Default)]
pub(super) struct Views {
    flow: Diagram,
    sequence: Diagram,
}

impl Views {
    pub(super) fn source_example() -> Self {
        Self {
            sequence: Diagram {
                source: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn flow(&mut self, ui: &mut Ui) {
        self.flow.show(ui, "Lookup paths", || FLOW.to_owned(), flow);
    }

    pub(super) fn sequence(&mut self, ui: &mut Ui) {
        self.sequence.show(ui, "Cache miss", mermaid, sequence);
    }
}

#[derive(Default)]
struct Diagram {
    source: bool,
    copied_until: f64,
}

impl Diagram {
    fn show(&mut self, ui: &mut Ui, title: &str, code: fn() -> String, draw: fn(&mut Ui)) {
        ui.push_id(title, |ui| {
            ui.horizontal(|ui| {
                ui.strong(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let now = ui.input(|i| i.time);
                    let icon = if now < self.copied_until {
                        "check"
                    } else {
                        "copy"
                    };
                    if super::kit::icon_button(ui, icon, "Copy Mermaid source").clicked() {
                        ui.ctx().copy_text(code());
                        self.copied_until = now + 1.5;
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(1500));
                    }
                    let (icon, tip) = if self.source {
                        ("eye", "Show diagram")
                    } else {
                        ("code", "Show Mermaid source")
                    };
                    if super::kit::icon_button(ui, icon, tip).clicked() {
                        self.source = !self.source;
                    }
                });
            });
            if self.source {
                source_block(ui, &code());
            } else {
                draw(ui);
            }
        });
    }
}

fn sequence(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 248.), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(area, 5, ui.visuals().extreme_bg_color);
    let color = accent(ui);
    let centers = [0.11, 0.37, 0.65, 0.89].map(|fraction| area.left() + area.width() * fraction);
    let mut y = area.top() + 19.;
    for (actor, x) in ACTORS.into_iter().zip(centers) {
        let center = egui::pos2(x, y);
        let rect = egui::Rect::from_center_size(center, vec2(66., 25.));
        painter.rect_filled(rect, 4, color.gamma_multiply(0.13));
        painter.text(
            center,
            Align2::CENTER_CENTER,
            actor,
            FontId::monospace(13.),
            color,
        );
        painter.extend(egui::Shape::dashed_line(
            &[rect.center_bottom(), egui::pos2(x, area.bottom() - 6.)],
            Stroke::new(1., ui.visuals().text_color().gamma_multiply(0.45)),
            4.,
            4.,
        ));
    }
    for (from, to, label) in MESSAGES {
        y += 30.;
        let start = egui::pos2(centers[from], y);
        let end = egui::pos2(centers[to], y);
        let stroke = Stroke::new(1.5, if from < to { color } else { green(ui) });
        let head = (end - start).normalized() * 13.;
        if from < to {
            painter.line_segment([start, end], stroke);
        } else {
            painter.extend(egui::Shape::dashed_line(&[start, end], stroke, 5., 4.));
        }
        painter.arrow(end - head, head, stroke);
        let pos = start.lerp(end, 0.5) - vec2(0., 10.);
        let font = FontId::monospace(12.);
        let text = painter.layout_no_wrap(label.into(), font, ui.visuals().strong_text_color());
        let rect = egui::Rect::from_center_size(pos, text.size());
        painter.rect_filled(rect.expand(1.), 2, ui.visuals().extreme_bg_color);
        painter.galley(rect.min, text, color);
    }
}

fn source_block(ui: &mut Ui, code: &str) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(5)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(super::icon_label(ui, "code", "Mermaid", accent(ui)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.monospace(format!("{} lines", code.lines().count()));
                });
            });
            ui.separator();
            egui::ScrollArea::horizontal().show(ui, |ui| {
                let mut job = egui::text::LayoutJob::default();
                let mut line_numbers = String::new();
                for (index, line) in code.lines().enumerate() {
                    if index > 0 {
                        line_numbers.push('\n');
                    }
                    let _ = write!(line_numbers, "{}", index + 1);
                    let mut span = |text: &str, color| {
                        job.append(
                            text,
                            0.,
                            egui::TextFormat::simple(FontId::monospace(13.), color),
                        );
                    };
                    if index == 0 {
                        span(line, accent(ui));
                    } else {
                        span("\n", accent(ui));
                        if let Some((path, message)) = line.split_once(':') {
                            span(path, ui.visuals().strong_text_color());
                            span(":", accent(ui));
                            span(message, green(ui));
                        } else {
                            span(line, ui.visuals().strong_text_color());
                        }
                    }
                }
                ui.horizontal_top(|ui| {
                    let gutter = ui.label(
                        egui::RichText::new(line_numbers)
                            .font(FontId::monospace(13.))
                            .color(ui.visuals().text_color()),
                    );
                    ui.painter().vline(
                        gutter.rect.right() + 6.,
                        gutter.rect.y_range(),
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                    ui.add_space(5.);
                    ui.add(egui::Label::new(job).extend().selectable(true));
                });
            });
        });
}
