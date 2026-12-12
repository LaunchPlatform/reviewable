//! Sidebar stories: the changed-file list, the file tree, and the branch pickers.

use super::Story;
use super::StoryState;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::git::short_oid;
use crate::ui::commits::CommitSelection;
use crate::ui::fixtures;
use crate::ui::sidebar::BranchEvent;
use crate::ui::sidebar::BranchProps;
use crate::ui::sidebar::SideTab;
use crate::ui::sidebar::SidebarEvent;
use crate::ui::sidebar::SidebarProps;
use crate::ui::sidebar::SidebarRepo;
use crate::worktree::TreeNode;

const GROUP: &str = "Sidebar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "No repository",
            make: || Box::new(Fixture::closed()),
        },
        Story {
            group: GROUP,
            name: "Counts, rename, and binary",
            make: || Box::new(Fixture::open(SideTab::Changes, fixtures::changes(), 320.0)),
        },
        Story {
            group: GROUP,
            name: "Long paths, narrow sidebar",
            make: || {
                Box::new(Fixture::open(
                    SideTab::Changes,
                    fixtures::long_changes(),
                    260.0,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "No changed files",
            make: || Box::new(Fixture::open(SideTab::Changes, Vec::new(), 320.0)),
        },
        Story {
            group: GROUP,
            name: "Deep file tree",
            make: || Box::new(Fixture::open(SideTab::Files, fixtures::changes(), 320.0)),
        },
        Story {
            group: GROUP,
            name: "Commits tab",
            make: || Box::new(Fixture::open(SideTab::Commits, fixtures::changes(), 320.0)),
        },
        Story {
            group: GROUP,
            name: "Branch pickers",
            make: || Box::new(Branches::new()),
        },
    ]
}

struct Fixture {
    tab: SideTab,
    branches: Vec<String>,
    review: String,
    commits: Vec<CommitSummary>,
    commit_selection: CommitSelection,
    repo: Option<(Vec<ChangedFile>, TreeNode)>,
    selected: Option<String>,
    width: f32,
    last: String,
}

impl Fixture {
    fn closed() -> Self {
        Self {
            tab: SideTab::Changes,
            branches: Vec::new(),
            review: String::new(),
            commits: Vec::new(),
            commit_selection: CommitSelection::None,
            repo: None,
            selected: None,
            width: 320.0,
            last: "none".to_owned(),
        }
    }

    fn open(tab: SideTab, changes: Vec<ChangedFile>, width: f32) -> Self {
        let mut paths: Vec<String> = changes.iter().map(|file| file.path.clone()).collect();
        paths.extend(fixtures::deep_paths(8));
        paths.push("README.md".to_owned());
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        Self {
            tab,
            branches: ["feature/sidebar", "main", "release/1.2"]
                .map(str::to_owned)
                .to_vec(),
            review: "feature/sidebar".to_owned(),
            commits: fixtures::commits(),
            commit_selection: CommitSelection::None,
            selected: changes.first().map(|file| file.path.clone()),
            repo: Some((changes, fixtures::tree(&refs))),
            width,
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
        let (diff_base_label, diff_review_label) =
            match self.commit_selection.diff_pair(&self.commits) {
                Some((base, review)) => (short_oid(base).to_owned(), short_oid(review).to_owned()),
                None => ("main".to_owned(), self.review.clone()),
            };
        let props = SidebarProps {
            tab: self.tab,
            repo: self.repo.as_ref().map(|(changes, tree)| SidebarRepo {
                branches: &self.branches,
                checked_out: Some("feature/sidebar"),
                review: &self.review,
                base: "main",
                diff_review_label: &diff_review_label,
                diff_base_label: &diff_base_label,
                changes,
                tree,
                commits: &self.commits,
                commits_has_more: false,
                commit_selection: &self.commit_selection,
                selected: self.selected.as_deref(),
            }),
        };
        let event = ui
            .allocate_ui(egui::vec2(self.width, ui.available_height()), |ui| {
                crate::ui::sidebar::show(ui, &props)
            })
            .inner;
        let Some(event) = event else {
            return;
        };
        self.last = format!("{event:?}");
        match event {
            SidebarEvent::Tab(tab) => self.tab = tab,
            SidebarEvent::Change { path, .. } | SidebarEvent::File { path, .. } => {
                self.selected = Some(path);
            }
            SidebarEvent::SelectBranch(branch) => {
                self.review = branch;
                self.commit_selection = CommitSelection::None;
            }
            SidebarEvent::ClickCommit(oid) => {
                self.commit_selection =
                    std::mem::take(&mut self.commit_selection).toggle(&oid, &self.commits);
            }
            SidebarEvent::SwapCommitSelection => {
                self.commit_selection = std::mem::take(&mut self.commit_selection).swap();
            }
            SidebarEvent::ClearCommitSelection => {
                self.commit_selection = CommitSelection::None;
            }
            SidebarEvent::LoadMoreCommits => {}
        }
    }
}

struct Branches {
    names: Vec<String>,
    review: String,
    base: String,
    last: String,
}

impl Branches {
    fn new() -> Self {
        Self {
            names: ["main", "release/1.2", "feature/sidebar", "fix/rename-marks"]
                .map(str::to_owned)
                .to_vec(),
            review: "feature/sidebar".to_owned(),
            base: "main".to_owned(),
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Branches {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let props = BranchProps {
            branches: &self.names,
            review: &self.review,
            base: &self.base,
            default: "main",
        };
        let events = ui
            .horizontal(|ui| crate::ui::sidebar::show_branches(ui, &props))
            .inner;
        for event in events {
            self.last = format!("{event:?}");
            match event {
                BranchEvent::Review(branch) => self.review = branch,
                BranchEvent::Base(branch) => self.base = branch,
            }
        }
    }
}
