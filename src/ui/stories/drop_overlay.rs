//! Drag-and-drop overlay stories.

use std::path::PathBuf;

use super::Story;
use super::StoryState;
use crate::ui::drop_overlay::DropOverlayProps;
use crate::ui::drop_overlay::DropPreview;

const GROUP: &str = "Drop overlay";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Application",
            tags: &["drag-and-drop"],
            group: GROUP,
            name: "Folder",
            make: || {
                Box::new(Fixture {
                    preview: DropPreview::Folder(PathBuf::from("/home/ada/code/reviewable")),
                })
            },
        },
        Story {
            folder: "Components/Application",
            tags: &["drag-and-drop", "error"],
            group: GROUP,
            name: "Unknown path",
            make: || {
                Box::new(Fixture {
                    preview: DropPreview::Unknown,
                })
            },
        },
        Story {
            folder: "Components/Application",
            tags: &["drag-and-drop", "error"],
            group: GROUP,
            name: "Not a folder",
            make: || {
                Box::new(Fixture {
                    preview: DropPreview::NotAFolder(PathBuf::from(
                        "/home/ada/code/reviewable/Cargo.toml",
                    )),
                })
            },
        },
        Story {
            folder: "Components/Application",
            tags: &["drag-and-drop"],
            group: GROUP,
            name: "Multiple items",
            make: || {
                Box::new(Fixture {
                    preview: DropPreview::Multiple(3),
                })
            },
        },
    ]
}

struct Fixture {
    preview: DropPreview,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let size = ui.available_size().max(egui::vec2(320.0, 240.0));
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0, ui.visuals().panel_fill);
        crate::ui::drop_overlay::show(
            ui,
            &DropOverlayProps {
                rect,
                preview: &self.preview,
            },
        );
    }
}
