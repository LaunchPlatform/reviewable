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

pub(super) fn default_branch() -> Box<dyn StoryState> {
    Box::new(Fixture::new(
        CommitSelection::None,
        None,
        HistoryTail::Complete,
    ))
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git"],
            group: GROUP,
            name: "Default branch diff",
            make: default_branch,
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git"],
            group: GROUP,
            name: "Single commit selected",
            make: || {
                let commits = fixtures::commits();
                let oid = commits[0].oid.clone();
                Box::new(Fixture::new(
                    CommitSelection::One { oid },
                    None,
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git"],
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
                    None,
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git"],
            group: GROUP,
            name: "Many searchable branches",
            make: || Box::new(Fixture::many_branches()),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git", "layout"],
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
                    Some(210.0),
                    HistoryTail::Complete,
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git"],
            group: GROUP,
            name: "More commits available",
            make: || {
                Box::new(Fixture::new(
                    CommitSelection::None,
                    None,
                    HistoryTail::HasMore,
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git", "loading"],
            group: GROUP,
            name: "Loading more commits",
            make: || {
                Box::new(Fixture::new(
                    CommitSelection::None,
                    None,
                    HistoryTail::Loading,
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["history", "git", "empty"],
            group: GROUP,
            name: "Empty history",
            make: || Box::new(Fixture::empty()),
        },
    ]
}

struct Fixture {
    marks: crate::ui::marks::Files,
    branches: Vec<String>,
    remote_tips: Vec<crate::git::RemoteTip>,
    current_branch: String,
    commits: Vec<CommitSummary>,
    tail: HistoryTail,
    selection: CommitSelection,
    changes: Vec<ChangedFile>,
    selected_path: Option<String>,
    split_ratio: f32,
    width: Option<f32>,
    last: String,
}

impl Fixture {
    fn new(selection: CommitSelection, width: Option<f32>, tail: HistoryTail) -> Self {
        let changes = fixtures::changes();
        let selected_path = changes.first().map(|file| file.path.clone());
        let mut commits = fixtures::commits();
        if let Some(commit) = commits.first_mut() {
            commit.branches.push("origin/main".to_owned());
        }
        Self {
            branches: [
                "feature/commits",
                "main",
                "release/1.2",
                "origin/main",
                "upstream/topic",
            ]
            .map(str::to_owned)
            .to_vec(),
            remote_tips: vec![
                crate::git::RemoteTip {
                    name: "origin/main".to_owned(),
                    host: "github.com".to_owned(),
                },
                crate::git::RemoteTip {
                    name: "upstream/topic".to_owned(),
                    host: "gitlab.com".to_owned(),
                },
            ],
            current_branch: "feature/commits".to_owned(),
            marks: crate::ui::marks::Files::default(),
            commits,
            tail,
            selection,
            changes,
            selected_path,
            split_ratio: 0.5,
            width,
            last: "none".to_owned(),
        }
    }

    fn many_branches() -> Self {
        let mut fixture = Self::new(CommitSelection::None, None, HistoryTail::Complete);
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
            marks: crate::ui::marks::Files::default(),
            branches: vec!["main".to_owned()],
            remote_tips: Vec::new(),
            current_branch: "main".to_owned(),
            commits: Vec::new(),
            tail: HistoryTail::Complete,
            selection: CommitSelection::None,
            changes: Vec::new(),
            selected_path: None,
            split_ratio: 0.5,
            width: None,
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        let branch_diff_range = (self.current_branch != "main" && self.commits.len() >= 3)
            .then(|| (self.commits[2].oid.as_str(), self.commits[0].oid.as_str()));
        let props = CommitsProps {
            marks: crate::ui::marks::View {
                files: Some(&self.marks),
                current: self
                    .selected_path
                    .as_ref()
                    .map(|path| self.marks.contains(path, 0)),
            },
            branches: &self.branches,
            remote_tips: &self.remote_tips,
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
            hunks: None,
            split_ratio: self.split_ratio,
        };
        let event = ui
            .allocate_ui(egui::vec2(width, ui.available_height()), |ui| {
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
            CommitsEvent::ToggleGood => {
                if let Some(path) = &self.selected_path {
                    if self.marks.contains(path, 0) {
                        self.marks.unmark(path, 0);
                    } else {
                        self.marks.mark(path, 0);
                    }
                }
            }
            CommitsEvent::StepHunk(key) => {
                // Each changed file in this fixture represents one hunk.
                use crate::ui::nav::NavKey;
                let current = self
                    .changes
                    .iter()
                    .position(|f| Some(&f.path) == self.selected_path.as_ref());
                let next = match key {
                    NavKey::J => Some(current.map_or(0, |i| i + 1)),
                    NavKey::K => current.and_then(|i| i.checked_sub(1)),
                    _ => None,
                };
                if let Some(file) = next.and_then(|i| self.changes.get(i)) {
                    self.selected_path = Some(file.path.clone());
                }
            }
            CommitsEvent::Refresh | CommitsEvent::Pull | CommitsEvent::Fetch => {}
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
