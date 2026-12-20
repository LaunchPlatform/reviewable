//! Bounded, in-memory diagnostics. Never persist source or worker output.
use super::worker::Worker;
use std::collections::VecDeque;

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

    pub(super) fn edit(&mut self, ctx: egui::Context) {
        self.visible = true;
        if self.editor.is_some() {
            return;
        }
        match Worker::start("containerfile", ctx, |_| crate::analysis::isolated::edit()) {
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
                    ui.strong("Language server logs");
                    if ui.small_button("Clear").clicked() {
                        self.lines.clear();
                    }
                    if ui.small_button("Close").clicked() {
                        self.visible = false;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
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
    fn diagnostics_are_bounded() {
        let mut logs = super::Logs::default();
        for _ in 0..210 {
            logs.push(&"x".repeat(550));
        }
        assert_eq!(logs.lines.len(), 200);
        assert_eq!(logs.lines[0].len(), 512);
    }
}
