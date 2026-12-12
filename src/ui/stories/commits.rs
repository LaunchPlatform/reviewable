//! Stories for the Git commits sidebar view.

use super::Story;
use super::StoryState;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::ui::commits::CommitSelection;
use crate::ui::commits::CommitsEvent;
use crate::ui::commits::CommitsProps;
use crate::ui::fixtures;

const GROUP: &str = "Commits";

#[derive(Clone, Copy)]
enum MoreCommits {
    No,
    Yes,
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Branch history",
            make: || Box::new(Fixture::new(CommitSelection::None, 300.0, MoreCommits::No)),
        },
        Story {
            group: GROUP,
            name: "One commit selected",
            make: || {
                let commits = fixtures::commits();
                let oid = commits[0].oid.clone();
                Box::new(Fixture::new(
                    CommitSelection::One { oid },
                    300.0,
                    MoreCommits::No,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Two commits compared",
            make: || {
                let commits = fixtures::commits();
                Box::new(Fixture::new(
                    CommitSelection::Pair {
                        base_oid: commits[3].oid.clone(),
                        review_oid: commits[0].oid.clone(),
                    },
                    300.0,
                    MoreCommits::No,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Narrow sidebar",
            make: || {
                let commits = fixtures::commits();
                Box::new(Fixture::new(
                    CommitSelection::Pair {
                        base_oid: commits[2].oid.clone(),
                        review_oid: commits[0].oid.clone(),
                    },
                    210.0,
                    MoreCommits::No,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "More commits available",
            make: || Box::new(Fixture::new(CommitSelection::None, 300.0, MoreCommits::Yes)),
        },
        Story {
            group: GROUP,
            name: "Empty history",
            make: || Box::new(Fixture::empty()),
        },
    ]
}

struct Fixture {
    branches: Vec<String>,
    current_branch: String,
    commits: Vec<CommitSummary>,
    has_more: bool,
    selection: CommitSelection,
    changes: Vec<ChangedFile>,
    selected_path: Option<String>,
    width: f32,
    last: String,
}

impl Fixture {
    fn new(selection: CommitSelection, width: f32, more: MoreCommits) -> Self {
        let changes = fixtures::changes();
        let selected_path = changes.first().map(|file| file.path.clone());
        Self {
            branches: ["feature/commits", "main", "release/1.2"]
                .map(str::to_owned)
                .to_vec(),
            current_branch: "feature/commits".to_owned(),
            commits: fixtures::commits(),
            has_more: matches!(more, MoreCommits::Yes),
            selection,
            changes,
            selected_path,
            width,
            last: "none".to_owned(),
        }
    }

    fn empty() -> Self {
        Self {
            branches: vec!["main".to_owned()],
            current_branch: "main".to_owned(),
            commits: Vec::new(),
            has_more: false,
            selection: CommitSelection::None,
            changes: Vec::new(),
            selected_path: None,
            width: 300.0,
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Last event: {}", self.last));
            ui.separator();
            ui.add(egui::Slider::new(&mut self.width, 180.0..=520.0).text("Width"));
        });
        ui.separator();
        let props = CommitsProps {
            branches: &self.branches,
            current_branch: &self.current_branch,
            checked_out: Some("feature/commits"),
            commits: &self.commits,
            has_more: self.has_more,
            selection: &self.selection,
            changes: &self.changes,
            selected_path: self.selected_path.as_deref(),
        };
        let event = ui
            .allocate_ui(egui::vec2(self.width, ui.available_height()), |ui| {
                crate::ui::commits::show(ui, &props)
            })
            .inner;
        let Some(event) = event else {
            return;
        };
        self.last = format!("{event:?}");
        match event {
            CommitsEvent::SelectBranch(branch) => {
                self.current_branch = branch;
                self.selection = CommitSelection::None;
            }
            CommitsEvent::ClickCommit(oid) => {
                self.selection = std::mem::take(&mut self.selection).toggle(&oid, &self.commits);
            }
            CommitsEvent::SwapSelection => {
                self.selection = std::mem::take(&mut self.selection).swap();
            }
            CommitsEvent::ClearSelection => {
                self.selection = CommitSelection::None;
            }
            CommitsEvent::LoadMore => {
                self.has_more = false;
            }
            CommitsEvent::Change { path, .. } => {
                self.selected_path = Some(path);
            }
        }
    }
}
