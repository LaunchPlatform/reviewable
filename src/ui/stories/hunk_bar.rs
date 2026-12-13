//! Hunk bar stories. Previous and Next move through a fixture diff's hunks.

use super::Story;
use super::StoryState;
use crate::diff::HunkMark;
use crate::ui::hunk_bar::HunkBarProps;

const GROUP: &str = "Hunk bar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "None selected",
            make: || Box::new(Fixture::new(5, None)),
        },
        Story {
            group: GROUP,
            name: "Middle hunk",
            make: || Box::new(Fixture::new(5, Some(2))),
        },
        Story {
            group: GROUP,
            name: "Single hunk",
            make: || Box::new(Fixture::new(1, Some(0))),
        },
        Story {
            group: GROUP,
            name: "No hunks",
            make: || Box::new(Fixture::new(0, None)),
        },
    ]
}

struct Fixture {
    marks: Vec<HunkMark>,
    current: u32,
    current_index: Option<usize>,
}

impl Fixture {
    fn new(regions: usize, selected: Option<usize>) -> Self {
        let parsed = crate::ui::fixtures::regions_diff(regions);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        let current = selected.map_or(0, |index| marks[index].line);
        Self {
            marks,
            current,
            current_index: selected,
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let Some(props) = HunkBarProps::new_at(&self.marks, self.current_index, self.current)
        else {
            ui.label("The file has no hunks, so the bar is not drawn.");
            return;
        };
        if let Some(event) = crate::ui::hunk_bar::show(ui, &props)
            && let Some((index, mark)) =
                event.target_at(&self.marks, self.current_index, self.current)
        {
            self.current = mark.line;
            self.current_index = Some(index);
        }
        ui.add_space(8.0);
        ui.label(format!("current line: {}", self.current));
    }
}
