//! Sidebar stories: the Git view (branch switcher, commit history, changed files)
//! and the working-tree file browser.

use std::collections::HashSet;

use super::Story;
use super::StoryState;
use crate::git::ChangedFile;
use crate::git::CommitSummary;
use crate::search::MatchCase;
use crate::search::MatchWord;
use crate::search::ProjectSearchResults;
use crate::ui::commits::CommitSelection;
use crate::ui::commits::HistoryTail;
use crate::ui::fixtures;
use crate::ui::project_search::FilterVisibility;
use crate::ui::project_search::FocusRequest;
use crate::ui::project_search::ProjectSearchEvent;
use crate::ui::project_search::ProjectSearchProps;
use crate::ui::project_search::ProjectSearchRepo;
use crate::ui::sidebar::SidebarEvent;
use crate::ui::sidebar::SidebarProps;
use crate::ui::sidebar::SidebarRepo;
use crate::ui::sidebar::SidebarTab;
use crate::worktree::TreeNode;

const GROUP: &str = "Sidebar";
pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation", "empty"],
            group: GROUP,
            name: "No repository",
            make: || Box::new(Fixture::closed()),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation"],
            group: GROUP,
            name: "Git tab (counts, rename, binary)",
            make: || Box::new(Fixture::open(SidebarTab::Git, fixtures::changes(), None)),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation", "layout"],
            group: GROUP,
            name: "Long paths, narrow sidebar",
            make: || {
                Box::new(Fixture::open(
                    SidebarTab::Git,
                    fixtures::long_changes(),
                    Some(260.0),
                ))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation", "layout"],
            group: GROUP,
            name: "Large change list",
            make: || {
                let changes = fixtures::long_changes()
                    .into_iter()
                    .cycle()
                    .take(1000)
                    .enumerate()
                    .map(|(i, mut file)| {
                        file.path = format!("module_{i}/{}", file.path);
                        file
                    })
                    .collect();
                Box::new(Fixture::open(SidebarTab::Git, changes, Some(300.)))
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation", "empty"],
            group: GROUP,
            name: "No changed files",
            make: || Box::new(Fixture::open(SidebarTab::Git, Vec::new(), None)),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation"],
            group: GROUP,
            name: "Deep file tree",
            make: || Box::new(Fixture::open(SidebarTab::Files, fixtures::changes(), None)),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["files", "navigation", "search"],
            group: GROUP,
            name: "Search tab",
            make: || Box::new(Fixture::open(SidebarTab::Search, fixtures::changes(), None)),
        },
    ]
}

struct Fixture {
    tab: SidebarTab,
    sidebar_upper_height_share: f32,
    branches: Vec<String>,
    remote_tips: Vec<crate::git::RemoteTip>,
    review: String,
    commits: Vec<CommitSummary>,
    commit_selection: CommitSelection,
    repo: Option<(Vec<ChangedFile>, TreeNode)>,
    selected: Option<String>,
    search_query: String,
    search_results: ProjectSearchResults,
    search_collapsed: HashSet<String>,
    width: Option<f32>,
    last: String,
}

impl Fixture {
    fn closed() -> Self {
        Self {
            tab: SidebarTab::Git,
            sidebar_upper_height_share: 0.5,
            branches: Vec::new(),
            remote_tips: Vec::new(),
            review: String::new(),
            commits: Vec::new(),
            commit_selection: CommitSelection::None,
            repo: None,
            selected: None,
            search_query: String::new(),
            search_results: ProjectSearchResults::default(),
            search_collapsed: HashSet::new(),
            width: None,
            last: "none".to_owned(),
        }
    }

    fn open(tab: SidebarTab, changes: Vec<ChangedFile>, width: Option<f32>) -> Self {
        let mut paths: Vec<String> = changes.iter().map(|file| file.path.clone()).collect();
        paths.extend(fixtures::deep_paths(8));
        paths.push("README.md".to_owned());
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let mut commits = fixtures::commits();
        if let Some(commit) = commits.first_mut() {
            commit.branches.push("origin/main".to_owned());
        }
        Self {
            tab,
            sidebar_upper_height_share: 0.5,
            branches: [
                "feature/sidebar",
                "main",
                "release/1.2",
                "fix/rename-marks",
                "origin/main",
            ]
            .map(str::to_owned)
            .to_vec(),
            remote_tips: vec![crate::git::RemoteTip {
                name: "origin/main".to_owned(),
                host: "github.com".to_owned(),
            }],
            review: "feature/sidebar".to_owned(),
            commits,
            commit_selection: CommitSelection::None,
            selected: changes.first().map(|file| file.path.clone()),
            repo: Some((changes, fixtures::tree(&refs))),
            search_query: "SidebarTab".to_owned(),
            search_results: fixtures::search_results(),
            search_collapsed: HashSet::new(),
            width,
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        let props = SidebarProps {
            review: false,
            pulls: &crate::ui::pulls::State::default(),
            tab: self.tab,
            sidebar_upper_height_share: self.sidebar_upper_height_share,
            repo: self.repo.as_ref().map(|(changes, tree)| SidebarRepo {
                branches: &self.branches,
                remote_tips: &self.remote_tips,
                checked_out: Some("feature/sidebar"),
                review: &self.review,
                base: "main",
                changes,
                tree,
                commits: &self.commits,
                commit_index: None,
                branch_diff_range: (self.review != "main" && self.commits.len() >= 3)
                    .then(|| (self.commits[2].oid.as_str(), self.commits[0].oid.as_str())),
                commits_tail: HistoryTail::Complete,
                commit_selection: &self.commit_selection,
                hunks: None,
                selected: self.selected.as_deref(),
            }),
            search: ProjectSearchProps {
                repo: self.repo.as_ref().map(|_| ProjectSearchRepo {
                    query: &self.search_query,
                    case: MatchCase::Insensitive,
                    word: MatchWord::Any,
                    filters: FilterVisibility::Hidden,
                    include: "",
                    exclude: "",
                    results: &self.search_results,
                    searched_query: &self.search_query,
                    collapsed: &self.search_collapsed,
                    active_hit: None,
                    searching: None,
                    focus: FocusRequest::None,
                }),
            },
        };
        let report = ui
            .allocate_ui(egui::vec2(width, ui.available_height()), |ui| {
                crate::ui::sidebar::show(ui, &props)
            })
            .inner;
        if let Some(event) = report.event {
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
                SidebarEvent::StepHunk(_)
                | SidebarEvent::PullRequest(_)
                | SidebarEvent::Refresh
                | SidebarEvent::Pull
                | SidebarEvent::Fetch
                | SidebarEvent::LoadMoreCommits => {}
                SidebarEvent::ClickCommit { oid, click } => {
                    self.commit_selection = std::mem::take(&mut self.commit_selection).select(
                        &oid,
                        click,
                        &self.commits,
                        None,
                    );
                }
                SidebarEvent::SwapCommitSelection => {
                    self.commit_selection = std::mem::take(&mut self.commit_selection).swap();
                }
                SidebarEvent::ClearCommitSelection => {
                    self.commit_selection = CommitSelection::None;
                }
                SidebarEvent::SidebarUpperHeightShare(ratio) => {
                    self.sidebar_upper_height_share = ratio;
                }
            }
        }
        for event in report.search.events {
            self.last = format!("{event:?}");
            match event {
                ProjectSearchEvent::QueryChanged(query) => self.search_query = query,
                ProjectSearchEvent::ToggleFileCollapsed(path) => {
                    if !self.search_collapsed.remove(&path) {
                        self.search_collapsed.insert(path);
                    }
                }
                ProjectSearchEvent::OpenHit { path, .. } => self.selected = Some(path),
                _ => {}
            }
        }
    }
}
