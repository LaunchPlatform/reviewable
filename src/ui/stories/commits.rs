//! Stories for the Git sidebar view.

use super::Story;
use super::StoryState;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::ui::commits::CommitSelection;
use crate::ui::commits::CommitsEvent;
use crate::ui::commits::CommitsProps;
use crate::ui::commits::HistoryTail;
use crate::ui::fixtures;

const GROUP: &str = "Git view";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Default branch diff",
            make: || {
                Box::new(Fixture::new(
                    CommitSelection::None,
                    300.0,
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Single commit selected",
            make: || {
                let commits = fixtures::commits();
                let oid = commits[0].oid.clone();
                Box::new(Fixture::new(
                    CommitSelection::One { oid },
                    300.0,
                    HistoryTail::Complete,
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
                        anchor_oid: commits[0].oid.clone(),
                        base_oid: commits[3].oid.clone(),
                        review_oid: commits[0].oid.clone(),
                    },
                    300.0,
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Many searchable branches",
            make: || Box::new(Fixture::many_branches()),
        },
        Story {
            group: GROUP,
            name: "Narrow sidebar",
            make: || {
                let commits = fixtures::commits();
                Box::new(Fixture::new(
                    CommitSelection::Pair {
                        anchor_oid: commits[0].oid.clone(),
                        base_oid: commits[2].oid.clone(),
                        review_oid: commits[0].oid.clone(),
                    },
                    210.0,
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "More commits available",
            make: || {
                Box::new(Fixture::new(
                    CommitSelection::None,
                    300.0,
                    HistoryTail::HasMore,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Loading more commits",
            make: || {
                Box::new(Fixture::new(
                    CommitSelection::None,
                    300.0,
                    HistoryTail::Loading,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Empty history",
            make: || Box::new(Fixture::empty()),
        },
        Story {
            group: GROUP,
            name: "Upstream behind",
            make: || Box::new(Fixture::behind()),
        },
    ]
}

struct Fixture {
    branches: Vec<String>,
    current_branch: String,
    commits: Vec<CommitSummary>,
    tail: HistoryTail,
    selection: CommitSelection,
    changes: Vec<ChangedFile>,
    selected_path: Option<String>,
    split_ratio: f32,
    upstream: Result<crate::git::UpstreamReading, String>,
    git_note: String,
    width: f32,
    last: String,
}

impl Fixture {
    fn new(selection: CommitSelection, width: f32, tail: HistoryTail) -> Self {
        let changes = fixtures::changes();
        let selected_path = changes.first().map(|file| file.path.clone());
        Self {
            branches: ["feature/commits", "main", "release/1.2"]
                .map(str::to_owned)
                .to_vec(),
            current_branch: "feature/commits".to_owned(),
            commits: fixtures::commits(),
            tail,
            selection,
            changes,
            selected_path,
            split_ratio: 0.5,
            upstream: Ok(crate::git::UpstreamReading::Untracked {
                branch: "feature/commits".to_owned(),
            }),
            git_note: String::new(),
            width,
            last: "none".to_owned(),
        }
    }

    fn behind() -> Self {
        let mut fixture = Self::new(CommitSelection::None, 300.0, HistoryTail::Complete);
        fixture.upstream = Ok(crate::git::UpstreamReading::Tracked {
            branch: "feature/commits".to_owned(),
            upstream: "origin/feature/commits".to_owned(),
            ahead: crate::git::CommitDistance::Exact(2),
            behind: crate::git::CommitDistance::Exact(1),
        });
        "Fetched origin.".clone_into(&mut fixture.git_note);
        fixture
    }

    fn many_branches() -> Self {
        let mut fixture = Self::new(CommitSelection::None, 300.0, HistoryTail::Complete);
        let mut branches = vec!["main".to_owned(), "feature/commits".to_owned()];
        for n in 1..=25 {
            branches.push(format!("feature/issue-{n:03}-sidebar-polish"));
            branches.push(format!("fix/bug-{n:03}-diff-scroll"));
        }
        fixture.branches = branches;
        fixture
    }

    fn empty() -> Self {
        Self {
            branches: vec!["main".to_owned()],
            current_branch: "main".to_owned(),
            commits: Vec::new(),
            tail: HistoryTail::Complete,
            selection: CommitSelection::None,
            changes: Vec::new(),
            selected_path: None,
            split_ratio: 0.5,
            upstream: Ok(crate::git::UpstreamReading::Detached),
            git_note: String::new(),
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
        let branch_diff_range = (self.current_branch != "main" && self.commits.len() >= 3)
            .then(|| (self.commits[2].oid.as_str(), self.commits[0].oid.as_str()));
        let props = CommitsProps {
            branches: &self.branches,
            current_branch: &self.current_branch,
            base_branch: "main",
            checked_out: Some("feature/commits"),
            commits: &self.commits,
            commit_index: None,
            branch_diff_range,
            tail: self.tail,
            selection: &self.selection,
            changes: &self.changes,
            selected_path: self.selected_path.as_deref(),
            split_ratio: self.split_ratio,
            upstream: self.upstream.as_ref().map_err(String::as_str),
            git_note: &self.git_note,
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
            CommitsEvent::Refresh | CommitsEvent::Fetch | CommitsEvent::ReadUpstream => {}
            CommitsEvent::ClickCommit { oid, click } => {
                self.selection =
                    std::mem::take(&mut self.selection).select(&oid, click, &self.commits, None);
            }
            CommitsEvent::SwapSelection => {
                self.selection = std::mem::take(&mut self.selection).swap();
            }
            CommitsEvent::ClearSelection => {
                self.selection = CommitSelection::None;
            }
            CommitsEvent::LoadMore => {
                self.tail = HistoryTail::Complete;
            }
            CommitsEvent::Change { path, .. } => {
                self.selected_path = Some(path);
            }
            CommitsEvent::SplitRatio(ratio) => self.split_ratio = ratio,
        }
    }
}
