//! Progress banner stories.

use super::Story;
use super::StoryState;
use crate::ui::progress;
use crate::ui::progress::ProgressEvent;
use crate::ui::progress::ProgressProps;

const GROUP: &str = "Progress banner";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Determinate with cancel",
            make: || {
                Box::new(Fixture {
                    title: "Opening reviewable",
                    detail: "Comparing branches…",
                    fraction: Some(0.45),
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
        Story {
            group: GROUP,
            name: "Indeterminate with cancel",
            make: || {
                Box::new(Fixture {
                    title: "Opening monorepo",
                    detail: "Scanning repository…",
                    fraction: None,
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
        Story {
            group: GROUP,
            name: "Non-cancellable",
            make: || {
                Box::new(Fixture {
                    title: "Saving cache",
                    detail: "Finalizing index…",
                    fraction: Some(0.85),
                    cancel_label: None,
                    cancelled: false,
                })
            },
        },
    ]
}

struct Fixture {
    title: &'static str,
    detail: &'static str,
    fraction: Option<f32>,
    cancel_label: Option<&'static str>,
    cancelled: bool,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if self.cancelled {
            ui.horizontal(|ui| {
                ui.label("Operation cancelled.");
                if ui.button("Restart").clicked() {
                    self.cancelled = false;
                }
            });
            return;
        }
        let props = ProgressProps {
            title: self.title,
            detail: self.detail,
            fraction: self.fraction,
            cancel_label: self.cancel_label,
        };
        if progress::show(ui, &props) == Some(ProgressEvent::Cancel) {
            self.cancelled = true;
        }
    }
}
