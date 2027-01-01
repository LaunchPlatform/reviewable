//! Exercise the same initial line as a jump to an unchanged PR file.
use super::{Story, StoryState};
use crate::ui::{DiffOrigin, SourceDocument, text_view::PatchState};

pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        folder: "Components/Code",
        tags: &["navigation"],
        group: "Code navigation",
        name: "Offscreen definition",
        make: || Box::new(Definition::new()),
    }]
}

struct Definition {
    viewer: PatchState,
    center: SourceDocument,
    line: u32,
}

impl Definition {
    fn new() -> Self {
        let settings = include_str!("../../settings.rs");
        let source = format!("fn open(views: MarkdownViews) {{}}\n{settings}");
        let definition = source
            .lines()
            .position(|s| s.contains("struct MarkdownViews "))
            .expect("MarkdownViews declaration in settings fixture");
        let diff = crate::git::full_file_diff(Some(&source), Some(&source))
            .expect("unchanged text fixture");
        let mut viewer = PatchState::default();
        viewer.file_mode();
        Self {
            viewer,
            line: u32::try_from(definition + 1).expect("fixture line fits u32"),
            center: SourceDocument::diff(
                "src/settings.rs".into(),
                crate::diff::parse_unified(&diff),
                DiffOrigin::GitHub,
            ),
        }
    }
}

impl StoryState for Definition {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Go to use").clicked() {
                self.viewer.initial_line = Some((1, None));
            }
            if ui.button("Go to definition").clicked() {
                self.viewer.initial_line = Some((self.line, None));
            }
            ui.label("Or Ctrl/Cmd-click MarkdownViews on line 1.");
        });
        self.viewer.poll(ui.ctx());
        self.viewer
            .show(ui, &self.center, None, None, ("head", "head"), &|_| None);
    }
}
