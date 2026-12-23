//! Progress indicator stories (status bar, floating Zen overlay, and modal dialog banners).

use super::Story;
use super::StoryState;
use crate::ui::progress;
use crate::ui::progress::ProgressEvent;
use crate::ui::progress::ProgressProps;

const GROUP: &str = "Progress";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Feedback",
            tags: &["loading"],
            group: GROUP,
            name: "Status bar (with cancel)",
            make: || {
                Box::new(Fixture {
                    presentation: Presentation::StatusBar,
                    title: "Opening reviewable",
                    detail: "Comparing branches…",
                    fraction: Some(0.45),
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
        Story {
            folder: "Components/Feedback",
            tags: &["loading"],
            group: GROUP,
            name: "Status bar (quiet, no cancel)",
            make: || {
                Box::new(Fixture {
                    presentation: Presentation::StatusBar,
                    title: "Indexing symbols",
                    detail: "12 / 40 files",
                    fraction: Some(0.30),
                    cancel_label: None,
                    cancelled: false,
                })
            },
        },
        Story {
            folder: "Components/Feedback",
            tags: &["loading"],
            group: GROUP,
            name: "Floating overlay (Zen mode)",
            make: || {
                Box::new(Fixture {
                    presentation: Presentation::Overlay,
                    title: "Analyzing Rust types",
                    detail: "Loading workspace…",
                    fraction: None,
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
        Story {
            folder: "Components/Feedback",
            tags: &["loading"],
            group: GROUP,
            name: "Modal banner (determinate)",
            make: || {
                Box::new(Fixture {
                    presentation: Presentation::ModalBanner,
                    title: "Installing 'revw'",
                    detail: "Writing launcher…",
                    fraction: Some(0.45),
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
        Story {
            folder: "Components/Feedback",
            tags: &["loading"],
            group: GROUP,
            name: "Modal banner (indeterminate)",
            make: || {
                Box::new(Fixture {
                    presentation: Presentation::ModalBanner,
                    title: "Opening folder",
                    detail: "Reading folders…",
                    fraction: None,
                    cancel_label: Some("Cancel"),
                    cancelled: false,
                })
            },
        },
    ]
}

#[derive(Clone, Copy)]
enum Presentation {
    StatusBar,
    Overlay,
    ModalBanner,
}

struct Fixture {
    presentation: Presentation,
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
        let event = match self.presentation {
            Presentation::StatusBar => {
                let mut clicked = None;
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        let ((), right) = egui::Sides::new().shrink_left().show(
                            ui,
                            |ui| {
                                ui.label("main…feature · 12 files");
                            },
                            |ui| {
                                ui.label(egui::RichText::new("v0.0.3").weak());
                                ui.separator();
                                progress::show_status(ui, &props)
                            },
                        );
                        clicked = right;
                    });
                clicked
            }
            Presentation::Overlay => {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(640.0, 220.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
                ui.painter().rect_stroke(
                    rect,
                    4.0,
                    ui.visuals().widgets.noninteractive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
                progress::show_overlay(ui, rect, &props)
            }
            Presentation::ModalBanner => progress::show(ui, &props),
        };
        if event == Some(ProgressEvent::Cancel) {
            self.cancelled = true;
        }
    }
}
