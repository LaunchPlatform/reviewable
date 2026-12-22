//! File preview controls without network requests.
use super::{Story, StoryState};
use crate::ui::{DiffMode, context::widgets, pulls::file_preview::Preview};

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "Markdown",
            name: "File preview with blocked images",
            make: || {
                Box::new(Fixture {
                    active: true,
                    ..Fixture::default()
                })
            },
        },
        Story {
            group: "Markdown",
            name: "README reading width",
            make: || {
                Box::new(Fixture {
                    active: true,
                    path: "README.md",
                    source: include_str!("../../../README.md"),
                    ..Fixture::default()
                })
            },
        },
        Story {
            group: "Markdown",
            name: "Source with Preview button",
            make: || Box::new(Fixture::default()),
        },
    ]
}

struct Fixture {
    path: &'static str,
    source: &'static str,
    active: bool,
    mode: DiffMode,
    preview: Preview,
}

const SOURCE: &str = "# Review checklist\n\nCheck the **release build** before merging.\n\n- [x] Run tests\n- [ ] Inspect the diagram\n\n![Architecture](https://images.example.org/chart.png)";

impl Default for Fixture {
    fn default() -> Self {
        Self {
            path: "docs/release.md",
            source: SOURCE,
            active: false,
            mode: DiffMode::Unified,
            preview: Preview::default(),
        }
    }
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if self.active {
            self.preview.sample(ctx, self.source);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        widgets::style(ui);
        widgets::document_toolbar(
            ui,
            &widgets::Title {
                path: self.path,
                notice: "",
                change: None,
            },
            Some(&mut self.mode),
            Some(&mut self.active),
        );
        ui.separator();
        if self.active {
            self.preview.show(ui);
        } else {
            self.preview = Preview::default();
            ui.monospace(self.source);
        }
    }
}
