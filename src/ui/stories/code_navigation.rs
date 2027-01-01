//! Exercise the same initial line as a jump to an unchanged PR file.
use super::{Story, StoryState};
use crate::ui::{Center, DiffOrigin, text_view::PatchState};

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
    center: Center,
    definition: u32,
}

impl Definition {
    fn new() -> Self {
        let settings = include_str!("../../settings.rs");
        let source = format!("fn open(views: MarkdownViews) {{}}\n{settings}");
        let definition = source
            .lines()
            .position(|s| s.contains("struct MarkdownViews "))
            .unwrap();
        let diff = crate::git::full_file_diff(Some(&source), Some(&source)).unwrap();
        let mut viewer = PatchState::default();
        viewer.file_mode();
        Self {
            viewer,
            definition: u32::try_from(definition + 1).unwrap(),
            center: Center::diff(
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
                self.viewer.initial_line = Some((self.definition, None));
            }
            ui.label("Or Ctrl/Cmd-click MarkdownViews on line 1.");
        });
        self.viewer.poll(ui.ctx());
        self.viewer
            .show(ui, &self.center, None, None, ("head", "head"), &|_| None);
    }
}
