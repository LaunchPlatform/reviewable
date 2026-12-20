//! Bounded, in-memory diagnostics. Never persist source or worker output.
use super::kit;
use super::worker::Worker;
use std::collections::VecDeque;

pub(super) const ICON: &str = "scroll";

#[derive(Default)]
pub(super) struct Logs {
    pub(super) visible: bool,
    lines: VecDeque<String>,
    editor: Option<Worker<std::io::Result<String>>>,
}

impl Logs {
    pub(super) fn push(&mut self, line: &str) {
        if self.lines.len() == 200 {
            self.lines.pop_front();
        }
        self.lines
            .push_back(line.chars().filter(|c| !c.is_control()).take(512).collect());
    }

    pub(super) fn edit(&mut self, ctx: egui::Context, kind: crate::analysis::AnalyzerKind) {
        self.visible = true;
        if self.editor.is_some() {
            return;
        }
        match Worker::start("containerfile", ctx, move |_| {
            crate::analysis::isolated::edit(kind)
        }) {
            Ok(worker) => self.editor = Some(worker),
            Err(err) => self.push(&err.to_string()),
        }
    }

    pub(super) fn poll(&mut self) {
        if let Some(result) = Worker::poll(&mut self.editor) {
            match result {
                Ok(Ok(line)) => self.push(&line),
                Ok(Err(err)) => self.push(&err.to_string()),
                Err(_) => self.push("Editor task stopped."),
            }
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        if !self.visible {
            return;
        }
        egui::Panel::bottom("analysis-logs")
            .resizable(true)
            .default_size(160.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    kit::icon(ui, ICON, 16.0);
                    ui.strong("Language server logs");
                    if ui
                        .small_button(kit::labeled_icon("eraser", "Clear"))
                        .clicked()
                    {
                        self.lines.clear();
                    }
                    if ui.small_button(kit::labeled_icon("x", "Close")).clicked() {
                        self.visible = false;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.lines.is_empty() {
                            ui.weak("No analysis events yet.");
                        }
                        for line in &self.lines {
                            ui.monospace(line);
                        }
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn logs_keep_dragged_height_after_release_and_clear() {
        use egui::{Event, PointerButton, pos2};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut logs = super::Logs {
            visible: true,
            ..Default::default()
        };
        logs.push("Starting analysis");
        let frame = |logs: &mut super::Logs, events| {
            let mut edge = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                logs.show(ui);
                edge = ui.available_rect_before_wrap().bottom();
            })
            .drop_without_applying_deltas();
            pos2(400.0, edge)
        };
        frame(&mut logs, vec![]);
        let start = frame(&mut logs, vec![]);
        let end = start - egui::vec2(0.0, 120.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut logs,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        frame(&mut logs, vec![Event::PointerMoved(end)]);
        frame(&mut logs, vec![button(end, false)]);
        let settled = frame(&mut logs, vec![]);
        assert!(
            (settled.y - end.y).abs() < 2.0,
            "dragged to {end:?}, settled at {settled:?}"
        );
        logs.lines.clear();
        assert_eq!(frame(&mut logs, vec![]), settled);
        logs.visible = false;
        frame(&mut logs, vec![]);
        logs.visible = true;
        assert_eq!(frame(&mut logs, vec![]), settled);
    }

    #[test]
    fn diagnostics_are_bounded() {
        let mut logs = super::Logs::default();
        for _ in 0..210 {
            logs.push(&"x".repeat(550));
        }
        assert_eq!(logs.lines.len(), 200);
        assert_eq!(logs.lines[0].len(), 512);
    }
}
