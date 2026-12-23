//! Offline GitHub states. Story interactions never send requests.
use super::{Story, StoryState};
use crate::ui::pulls::{self, Event, State, Tab};
use crate::ui::sidebar::SidebarEvent;

fn pull_story(name: &'static str, make: fn() -> Box<dyn StoryState>) -> Story {
    Story {
        group: "Pull requests",
        name,
        make,
    }
}

pub(super) fn stories() -> Vec<Story> {
    let mut stories = vec![
        pull_story("Connect GitHub", || {
            Box::new(Fixture(State::signed_out(), Layout::Workspace))
        }),
        pull_story("Search open PRs", || {
            Box::new(Fixture(State::list_sample(), Layout::List))
        }),
        pull_story("Merging in the background", || {
            Box::new(Fixture(State::merge_list_sample(), Layout::List))
        }),
        pull_story("Refreshing open PRs", || {
            Box::new(Fixture(State::refreshing_sample(), Layout::List))
        }),
        pull_story("Checking GitHub access", || {
            Box::new(Fixture(State::default(), Layout::Workspace))
        }),
        pull_story("Select repository", || {
            Box::new(Fixture(State::missing_access(), Layout::Workspace))
        }),
        Story {
            group: "Pull requests",
            name: "Overview and changed files",
            make: || Box::new(Fixture(State::sample(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Loading changed files",
            make: || Box::new(Fixture(State::loading_sample(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Markdown and external images",
            make: || Box::new(Fixture(State::markdown_sample(), Layout::Page)),
        },
        pull_story("Stacked pull requests", || {
            Box::new(Fixture(State::stack_sample(), Layout::Page))
        }),
        pull_story("Partially merged stack", partial_stack),
        pull_story("Merged PR stack", || {
            Box::new(Fixture(State::merged_stack_sample(), Layout::Page))
        }),
        pull_story("Confirm stacked merge", stack_confirmation),
        pull_story("Bypass repository rules", bypass_fixture),
        pull_story("Long PR stack", long_stack),
        pull_story("Checking before merge", || {
            Box::new(Fixture(State::merging_sample(), Layout::Page))
        }),
        pull_story("Background PR actions", || {
            Box::new(Fixture(State::status_workspace(), Layout::Workspace))
        }),
        pull_story("Squash with branch cleanup", cleanup_fixture),
        Story {
            group: "Pull requests",
            name: "Checked out branch cleanup",
            make: || Box::new(Fixture(State::cleanup_sample(), Layout::Page)),
        },
        Story {
            group: "Pull requests",
            name: "Approve a pull request",
            make: || Box::new(Fixture(State::approval_sample(), Layout::Page)),
        },
        Story {
            group: "Pull requests",
            name: "Review your own pull request",
            make: || Box::new(Fixture(State::own_review_sample(), Layout::Page)),
        },
        Story {
            group: "Pull requests",
            name: "Pending GitHub review",
            make: || Box::new(Fixture(State::review_sample(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Merged pull request",
            make: || Box::new(Fixture(State::merged_sample(), Layout::Workspace)),
        },
        pull_story("Commit range", commit_range_fixture),
        pull_story("Author approval", || {
            Box::new(Fixture(State::pending_sample(), Layout::Page))
        }),
        pull_story("Closed pull request actions", || {
            Box::new(Fixture(State::closed_sample(), Layout::Page))
        }),
        pull_story("Draft pull request actions", || {
            Box::new(Fixture(State::draft_sample(), Layout::Page))
        }),
        pull_story("Changed file diff", changed_file_fixture),
        pull_story("Navigating while sending", || {
            Box::new(Fixture(State::sending_sample(), Layout::Workspace))
        }),
        pull_story("Pull request page", || {
            Box::new(Fixture(State::sample(), Layout::Page))
        }),
        pull_story("Copy labels", || Box::new(CopyLabelsStory)),
        pull_story("Copy branch names", || {
            Box::new(Fixture(State::long_branch_sample(), Layout::Page))
        }),
    ];
    stories.extend(review_status_stories());
    stories
}

struct CopyLabelsStory;

impl StoryState for CopyLabelsStory {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut copy = pulls::CopyLabels::new(ui, "story");
        ui.label("Hover over the PR number or a branch and click the copy icon.");
        ui.add_space(12.);
        copy.title(
            ui,
            "Add keyboard shortcuts",
            248,
            egui::FontId::proportional(23.),
        );
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            ui.label("into");
            copy.branch(ui, "master");
            ui.label("from");
            copy.branch(ui, "codex/ai-worker");
        });
        ui.add_space(16.);
        ui.weak("Truncated branch name");
        ui.horizontal(|ui| {
            ui.set_max_width(220.);
            copy.branch(ui, "feature/keyboard-shortcuts-for-diff-navigation");
        });
        copy.feedback(ui);
    }
}

fn review_status_stories() -> [Story; 5] {
    [
        Story {
            group: "Pull requests",
            name: "Review status · Overview",
            make: || review_status(Tab::Overview, MIXED),
        },
        Story {
            group: "Pull requests",
            name: "Review status · Approval",
            make: || review_status(Tab::Review, &[("leopark", "APPROVED")]),
        },
        Story {
            group: "Pull requests",
            name: "Review status · Disagreement",
            make: || review_status(Tab::Review, MIXED),
        },
        Story {
            group: "Pull requests",
            name: "Review status · Unreviewed",
            make: || review_status(Tab::Review, &[]),
        },
        Story {
            group: "Pull requests",
            name: "Review status · Overflow",
            make: || {
                review_status(
                    Tab::Review,
                    &[
                        ("leopark", "APPROVED"),
                        ("sam", "COMMENTED"),
                        ("alex", "DISMISSED"),
                        ("olivia", "APPROVED"),
                        ("li", "APPROVED"),
                        ("sasha", "CHANGES_REQUESTED"),
                    ],
                )
            },
        },
    ]
}

const MIXED: &[(&str, &str)] = &[("leopark", "APPROVED"), ("sasha", "CHANGES_REQUESTED")];

fn review_status(tab: Tab, reviewers: &[(&str, &str)]) -> Box<dyn StoryState> {
    Box::new(Fixture(
        State::review_status_sample(tab, reviewers),
        Layout::Page,
    ))
}

fn changed_file_fixture() -> Box<dyn StoryState> {
    let mut state = State::sample_with_patch(
        "@@ -1,2 +1,3 @@\n-let jump = navigate(current, Direction::Back, 1);\n+let jump = navigate(current, Direction::Forward, 3);\n render(jump);\n+focus_editor();",
    );
    state.handle(
        Event::File(0),
        &egui::Context::default(),
        std::path::Path::new("."),
    );
    Box::new(Fixture(state, Layout::Workspace))
}

fn commit_range_fixture() -> Box<dyn StoryState> {
    use crate::ui::commits::CommitClick;
    let mut state = State::sample();
    let ctx = egui::Context::default();
    state.preview(Event::Expand(248), &ctx);
    state.preview(Event::Commit(0, 0, CommitClick::Single), &ctx);
    state.preview(Event::Commit(0, 2, CommitClick::RangeCompare), &ctx);
    Box::new(Fixture(state, Layout::Workspace))
}

enum Layout {
    List,
    Workspace,
    Page,
    Connection,
    Git(Box<dyn StoryState>),
}
struct Fixture(State, Layout);

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if let Layout::Git(git) = &mut self.1 {
            git.ui(ui);
            return;
        }
        self.0.tick_status_preview(ui.ctx());
        self.0.poll_viewer(ui.ctx());
        let mut event = None;
        if matches!(self.1, Layout::Connection) {
            let mut account = crate::ui::github::View::default();
            if self.0.needs_access() {
                account.login = Some("octocat".into());
                account.access = Some(Vec::new());
            }
            let _ = crate::ui::github::show(ui, &account);
            return;
        }
        if matches!(self.1, Layout::List) {
            ui.set_max_width(328.);
            if let Some(SidebarEvent::PullRequest(action)) = pulls::column(ui, &self.0, 0.85) {
                if action == Event::Refresh {
                    self.0 = State::list_sample();
                } else {
                    self.0.preview(action, ui.ctx());
                }
            }
            return;
        }
        if matches!(self.1, Layout::Page) {
            if let Some(n) = self.0.number() {
                egui::Panel::bottom("review_status")
                    .exact_size(28.)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            event = pulls::status(ui, &self.0, n).map(SidebarEvent::PullRequest);
                        });
                    });
            }
            event = pulls::page(ui, &self.0)
                .map(SidebarEvent::PullRequest)
                .or(event);
        } else {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(
                        if self.0.unavailable() { 332. } else { 285. },
                        ui.available_height(),
                    ),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let id = ui.scope_id().with("pull-ratio");
                        let ratio = ui.data(|d| d.get_temp(id)).unwrap_or(0.5);
                        event = pulls::column(ui, &self.0, ratio);
                        if let Some(SidebarEvent::GitSplitRatio(ratio)) = event {
                            ui.data_mut(|d| d.insert_temp(id, ratio));
                        }
                    },
                );
                ui.separator();
                ui.vertical(|ui| {
                    if let Some(action) = pulls::page(ui, &self.0) {
                        event = Some(SidebarEvent::PullRequest(action));
                    }
                });
            });
        }
        match event {
            Some(SidebarEvent::Tab(_) | SidebarEvent::PullRequest(Event::LeaveReview)) => {
                self.1 = Layout::Git(super::commits::default_branch());
            }
            Some(SidebarEvent::PullRequest(Event::Connect)) => self.1 = Layout::Connection,
            Some(SidebarEvent::PullRequest(action)) => self.0.preview(action, ui.ctx()),
            _ => {}
        }
    }
}

fn partial_stack() -> Box<dyn StoryState> {
    Box::new(Fixture(State::partial_stack_sample(), Layout::Page))
}

fn long_stack() -> Box<dyn StoryState> {
    Box::new(Fixture(State::long_stack_sample(), Layout::Page))
}

fn bypass_fixture() -> Box<dyn StoryState> {
    Box::new(Fixture(State::bypass_sample(), Layout::Page))
}

fn stack_confirmation() -> Box<dyn StoryState> {
    let mut state = State::stack_sample();
    state.preview(Event::Confirm, &egui::Context::default());
    Box::new(Fixture(state, Layout::Page))
}

fn cleanup_fixture() -> Box<dyn StoryState> {
    let mut state = State::sample();
    state.sync_pull_settings(&crate::settings::UserSettings {
        delete_branch_after_merge: true,
        delete_local_branch: true,
        ..Default::default()
    });
    state.preview(
        Event::ChooseMethod(crate::github::MergeMethod::Squash),
        &egui::Context::default(),
    );
    Box::new(Fixture(state, Layout::Page))
}
