//! Shared Mermaid controls for rendered Markdown and annotation examples.
use super::{
    inline_annotations::thread::green,
    kit::{self, HoverActions, accent, action_label},
};
use egui::{FontId, Ui};
use std::fmt::Write as _;

#[derive(Clone, Default)]
pub(super) struct Diagram {
    pub(super) source: bool,
}

impl Diagram {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        title: &str,
        code: &str,
        draw: impl FnOnce(&mut Ui),
    ) {
        ui.push_id((ui.next_auto_id(), title), |ui| {
            let actions = HoverActions::for_card(ui);
            ui.horizontal(|ui| {
                ui.strong(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    HoverActions::copy_row(ui, |ui| {
                        actions.copy(ui, code, "Copy Mermaid source");
                        let (icon, tip) = if self.source {
                            ("eye", "Show diagram")
                        } else {
                            ("code", "Show Mermaid source")
                        };
                        if actions
                            .show(ui, |ui| kit::icon_button(ui, icon, tip))
                            .clicked()
                        {
                            self.source = !self.source;
                        }
                    });
                });
            });
            if self.source {
                source_block(ui, code);
            } else {
                draw(ui);
            }
        });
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
                ui.label(action_label(ui, "code", "Mermaid", accent(ui)));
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
