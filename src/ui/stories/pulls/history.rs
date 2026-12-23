//! Interactive split-view design with local examples only.
use super::StoryState;
use egui::{Button, Frame, RichText, ScrollArea, Ui};

struct Thread {
    location: &'static str,
    comment: &'static str,
    original: &'static str,
    change: Option<&'static str>,
    reply: &'static str,
    resolved: bool,
    outdated: bool,
}

const THREADS: &[Thread] = &[
    Thread {
        location: ".circleci/config.yml · L42",
        comment: "Pin the CI image to 3.2.5 so retries use the same sandbox.",
        original: "image: sandbox:3.2.4",
        change: Some("image: sandbox:3.2.5"),
        reply: "Pinned the CircleCI job to 3.2.5. The retry passed.",
        resolved: true,
        outdated: true,
    },
    Thread {
        location: "deploy/values-prod.yaml · L18",
        comment: "Verify the production image digest before merging.",
        original: "tag: 3.2.5",
        change: None,
        reply: "The tag is set. Digest verification is still pending.",
        resolved: false,
        outdated: false,
    },
    Thread {
        location: "config.py · L67",
        comment: "Update the application default too.",
        original: "VERSION = '3.2.4'",
        change: Some("VERSION = '3.2.5'"),
        reply: "Updated the default and checked the configuration.",
        resolved: true,
        outdated: false,
    },
    Thread {
        location: "AGENTS.md · L24",
        comment: "Keep the Podman example in sync with the setup script.",
        original: "podman pull sandbox:3.2.4",
        change: Some("podman pull sandbox:latest"),
        reply: "I used latest. Should the example pin the exact version?",
        resolved: false,
        outdated: true,
    },
    Thread {
        location: "run_benchmarks.py · L93",
        comment: "Please update the benchmark runner too.",
        original: "run('sandbox:3.2.4')",
        change: Some("run('sandbox:3.2.5')"),
        reply: "Updated the runner and ran the smoke benchmark.",
        resolved: true,
        outdated: false,
    },
];

#[derive(Default)]
pub(super) struct History {
    query: String,
    resolved: Option<bool>,
    outdated_only: bool,
    selected: usize,
    original: bool,
}

fn heading(ui: &mut Ui, thread: &Thread) {
    ui.colored_label(ui.visuals().hyperlink_color, thread.location);
    ui.horizontal_wrapped(|ui| {
        let (label, color) = if thread.resolved {
            ("Resolved", crate::ui::review::thread::green(ui))
        } else {
            ("Open", ui.visuals().hyperlink_color)
        };
        ui.label(RichText::new(label).size(12.).color(color));
        if thread.outdated {
            ui.label(
                RichText::new("Outdated")
                    .size(12.)
                    .color(ui.visuals().warn_fg_color),
            );
        }
    });
}

impl History {
    fn select(&mut self, index: usize) {
        self.selected = index;
        self.original = false;
    }

    fn details(&mut self, ui: &mut Ui, visible: &[usize]) {
        let Some(pos) = visible.iter().position(|&n| n == self.selected) else {
            return;
        };
        Frame::group(ui.style()).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(pos > 0, Button::new("←"))
                    .on_hover_text("Previous thread")
                    .clicked()
                {
                    self.select(visible[pos - 1]);
                }
                ui.label(format!("{} of {}", pos + 1, visible.len()));
                if ui
                    .add_enabled(pos + 1 < visible.len(), Button::new("→"))
                    .on_hover_text("Next thread")
                    .clicked()
                {
                    self.select(visible[pos + 1]);
                }
                ui.toggle_value(&mut self.original, "Original line");
            });
            ui.separator();
            let t = &THREADS[self.selected];
            heading(ui, t);
            ui.add_space(10.);
            ui.strong("You");
            ui.label(RichText::new(t.comment).color(ui.visuals().strong_text_color()));
            ui.add_space(10.);
            if let Some(change) = t.change
                && !self.original
            {
                ui.label("Code change   19fa9ff → 4aa3e4c");
                ui.label(
                    RichText::new(format!("- {}", t.original))
                        .monospace()
                        .color(crate::ui::review::thread::red(ui)),
                );
                ui.label(
                    RichText::new(format!("+ {change}"))
                        .monospace()
                        .color(crate::ui::review::thread::green(ui)),
                );
            } else {
                ui.label(if self.original {
                    "Original line   19fa9ff"
                } else {
                    "No change since review"
                });
                ui.monospace(t.original);
            }
            ui.add_space(12.);
            ui.strong("Codex");
            ui.label(RichText::new(t.reply).color(ui.visuals().strong_text_color()));
            ui.add_space(10.);
            ui.separator();
            ui.label(if t.resolved {
                "You resolved this thread · 12 min ago"
            } else {
                "Awaiting your review"
            });
        });
    }
}

impl StoryState for History {
    fn ui(&mut self, ui: &mut Ui) {
        ui.strong("Bump sandbox image to beanhub-sandbox-env:3.2.5  #243");
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            ui.strong("Review comments");
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .desired_width(180.)
                    .hint_text("Find a thread…"),
            );
            ui.checkbox(&mut self.outdated_only, "Outdated only");
        });
        let query = self.query.trim().to_lowercase();
        let mut visible: Vec<_> = THREADS
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                ((!self.outdated_only || t.outdated)
                    && [
                        t.location,
                        t.comment,
                        t.reply,
                        t.original,
                        t.change.unwrap_or_default(),
                    ]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&query)))
                .then_some(i)
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            for (name, filter) in [
                ("All", None),
                ("Open", Some(false)),
                ("Resolved", Some(true)),
            ] {
                let count = visible
                    .iter()
                    .filter(|&&i| filter.is_none_or(|r| r == THREADS[i].resolved))
                    .count();
                ui.selectable_value(&mut self.resolved, filter, format!("{name}  {count}"));
            }
        });
        ui.separator();
        visible.retain(|&i| self.resolved.is_none_or(|r| r == THREADS[i].resolved));
        let Some(&first) = visible.first() else {
            ui.label("No matching threads");
            if ui.button("Clear filters and search").clicked() {
                *self = Self::default();
            }
            return;
        };
        if !visible.contains(&self.selected) {
            self.select(first);
        }
        ui.columns(2, |cols| {
            ScrollArea::vertical()
                .id_salt("threads")
                .show(&mut cols[0], |ui| {
                    for &i in &visible {
                        let t = &THREADS[i];
                        let mut frame = Frame::group(ui.style()).inner_margin(9);
                        if self.selected == i {
                            frame = frame
                                .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.28))
                                .stroke(ui.visuals().selection.stroke);
                        }
                        let row = frame.show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            heading(ui, t);
                            ui.label(
                                RichText::new(t.comment).color(ui.visuals().strong_text_color()),
                            );
                        });
                        if row
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.select(i);
                        }
                    }
                });
            ScrollArea::vertical()
                .id_salt("conversation")
                .show(&mut cols[1], |ui| self.details(ui, &visible));
        });
    }
}
