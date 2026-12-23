//! Offline GitHub states. Story interactions never send requests.
use super::{Story, StoryState};
use crate::ui::pulls::{self, Event, State, Tab};
use crate::ui::sidebar::SidebarEvent;

const COMPONENT: &str = "Components/GitHub";
const INTEGRATION: &str = "Integrations/GitHub";

fn pull_story(
    folder: &'static str,
    tags: &'static [&'static str],
    group: &'static str,
    name: &'static str,
    make: fn() -> Box<dyn StoryState>,
) -> Story {
    Story {
        folder,
        tags,
        group,
        name,
        make,
    }
}

pub(super) fn stories() -> Vec<Story> {
    [
        overview(),
        stack_stories(),
        stack_pages(),
        changes(),
        actions(),
        vec![pull_story(
            COMPONENT,
            &["pull-requests", "checks"],
            "PR checks",
            "Mixed results and CI links",
            || Box::new(Checks(State::checks_sample(), 264.)),
        )],
        reviews(),
        review_status_stories().to_vec(),
    ]
    .concat()
}

fn overview() -> Vec<Story> {
    const GROUP: &str = "Pull requests";
    vec![
        pull_story(
            INTEGRATION,
            &["pull-requests", "workspace"],
            GROUP,
            "Connect GitHub",
            || Box::new(Fixture(State::signed_out(), Layout::Workspace)),
        ),
        pull_story(
            COMPONENT,
            &["pull-requests", "list"],
            GROUP,
            "Search open PRs",
            || Box::new(Fixture(State::list_sample(), Layout::List)),
        ),
        pull_story(
            COMPONENT,
            &["pull-requests", "list", "loading"],
            GROUP,
            "Refreshing open PRs",
            || Box::new(Fixture(State::refreshing_sample(), Layout::List)),
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "workspace", "loading"],
            GROUP,
            "Checking GitHub access",
            || Box::new(Fixture(State::default(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "workspace"],
            GROUP,
            "Select repository",
            || Box::new(Fixture(State::missing_access(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "workspace"],
            GROUP,
            "Overview and changed files",
            || Box::new(Fixture(State::sample(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "page"],
            GROUP,
            "Pull request page",
            || Box::new(Fixture(State::sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "page"],
            GROUP,
            "Custom pull request page",
            || {
                let mut state = State::sample();
                state.sync_pull_settings(&crate::settings::UserSettings {
                    pull_page_width: crate::settings::PullPageWidth::Custom,
                    custom_pull_width: 1120,
                    ..Default::default()
                });
                Box::new(Fixture(state, Layout::Page))
            },
        ),
        pull_story(
            INTEGRATION,
            &["pull-requests", "page"],
            GROUP,
            "Full-width pull request page",
            || {
                let mut state = State::sample();
                state.sync_pull_settings(&crate::settings::UserSettings {
                    pull_page_width: crate::settings::PullPageWidth::Full,
                    ..Default::default()
                });
                Box::new(Fixture(state, Layout::Page))
            },
        ),
    ]
}

fn stack_pages() -> Vec<Story> {
    const GROUP: &str = "PR stack pages";
    vec![
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Stacked pull requests",
            || Box::new(Fixture(State::stack_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Partially merged stack",
            partial_stack,
        ),
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Merged PR stack",
            || Box::new(Fixture(State::merged_stack_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Long PR stack",
            long_stack,
        ),
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Confirm stacked merge",
            stack_confirmation,
        ),
        pull_story(
            INTEGRATION,
            &["stack", "page"],
            GROUP,
            "Bypass repository rules",
            bypass_fixture,
        ),
    ]
}

fn changes() -> Vec<Story> {
    const GROUP: &str = "PR changes";
    vec![
        pull_story(
            INTEGRATION,
            &["diff", "workspace", "loading"],
            GROUP,
            "Loading changed files",
            || Box::new(Fixture(State::loading_sample(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["markdown", "page"],
            GROUP,
            "Markdown and external images",
            || Box::new(Fixture(State::markdown_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["diff", "workspace"],
            GROUP,
            "Commit range",
            commit_range_fixture,
        ),
        pull_story(
            INTEGRATION,
            &["diff", "workspace"],
            GROUP,
            "Changed file diff",
            changed_file_fixture,
        ),
        pull_story(COMPONENT, &["clipboard"], GROUP, "Copy labels", || {
            Box::new(CopyLabelsStory)
        }),
        pull_story(
            INTEGRATION,
            &["clipboard", "page"],
            GROUP,
            "Copy branch names",
            || Box::new(Fixture(State::long_branch_sample(), Layout::Page)),
        ),
    ]
}

fn actions() -> Vec<Story> {
    const GROUP: &str = "PR actions";
    vec![
        pull_story(
            INTEGRATION,
            &["merge", "workspace", "loading"],
            GROUP,
            "Background PR actions",
            || Box::new(Fixture(State::status_workspace(), Layout::Workspace)),
        ),
        pull_story(
            COMPONENT,
            &["pull-requests", "actions"],
            GROUP,
            "Open pull request actions",
            || Box::new(Fixture(State::sample(), Layout::Actions(294.))),
        ),
        pull_story(
            INTEGRATION,
            &["merge", "page"],
            GROUP,
            "Closed pull request actions",
            || Box::new(Fixture(State::closed_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["merge", "page"],
            GROUP,
            "Draft pull request actions",
            || Box::new(Fixture(State::draft_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["merge", "page", "loading"],
            GROUP,
            "Checking before merge",
            || Box::new(Fixture(State::merging_sample(), Layout::Page)),
        ),
        pull_story(
            COMPONENT,
            &["merge", "list", "loading"],
            GROUP,
            "Merging in the background",
            || Box::new(Fixture(State::merge_list_sample(), Layout::List)),
        ),
        pull_story(
            INTEGRATION,
            &["merge", "workspace"],
            GROUP,
            "Merged pull request",
            || Box::new(Fixture(State::merged_sample(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["merge", "page"],
            GROUP,
            "Squash with branch cleanup",
            cleanup_fixture,
        ),
        pull_story(
            INTEGRATION,
            &["merge", "page"],
            GROUP,
            "Checked out branch cleanup",
            || Box::new(Fixture(State::cleanup_sample(), Layout::Page)),
        ),
    ]
}

fn reviews() -> Vec<Story> {
    const GROUP: &str = "PR review";
    vec![
        pull_story(
            INTEGRATION,
            &["review", "page"],
            GROUP,
            "Approve a pull request",
            || Box::new(Fixture(State::approval_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["review", "page"],
            GROUP,
            "Review your own pull request",
            || Box::new(Fixture(State::own_review_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["review", "workspace"],
            GROUP,
            "Pending GitHub review",
            || Box::new(Fixture(State::review_sample(), Layout::Workspace)),
        ),
        pull_story(
            INTEGRATION,
            &["review", "page"],
            GROUP,
            "Author approval",
            || Box::new(Fixture(State::pending_sample(), Layout::Page)),
        ),
        pull_story(
            INTEGRATION,
            &["review", "workspace", "loading"],
            GROUP,
            "Navigating while sending",
            || Box::new(Fixture(State::sending_sample(), Layout::Workspace)),
        ),
    ]
}

fn stack_stories() -> Vec<Story> {
    const GROUP: &str = "PR stack";
    vec![
        pull_story(COMPONENT, &["stack"], GROUP, "Open dependencies", || {
            stack(State::stack_sample())
        }),
        pull_story(COMPONENT, &["stack"], GROUP, "Merged dependency", || {
            stack(State::partial_stack_sample())
        }),
        pull_story(COMPONENT, &["stack"], GROUP, "After merge", || {
            stack(State::merged_stack_sample())
        }),
        pull_story(
            COMPONENT,
            &["stack"],
            GROUP,
            "Long titles and draft",
            || stack(State::long_stack_sample()),
        ),
    ]
}

fn stack(state: State) -> Box<dyn StoryState> {
    Box::new(StackStory {
        state,
        width: Some(270.),
        last: "None".into(),
    })
}

struct StackStory {
    state: State,
    width: Option<f32>,
    last: String,
}

fn stack_action(event: &Event) -> Option<String> {
    let Event::OpenStackPull {
        number, new_tab, ..
    } = event
    else {
        return None;
    };
    let target = if *new_tab { " in new tab" } else { "" };
    Some(format!("Open #{number}{target}"))
}

impl StoryState for StackStory {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let width = super::preview_width(ui, &mut self.width, &self.last);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_max_width(width.min(ui.available_width()));
            if let Some(action) = self.state.preview_stack(ui).as_ref().and_then(stack_action) {
                self.last = action;
            }
        });
    }
}

struct CopyLabelsStory;

impl StoryState for CopyLabelsStory {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut copy = pulls::CopyLabels::new(ui, "story");
        ui.label("Hover over the PR number or a branch and click the copy icon.");
        ui.label("Double-click codex and right-click to copy just that word.");
        ui.add_space(12.);
        copy.title(
            ui,
            "Add keyboard shortcuts",
            248,
            egui::FontId::proportional(25.),
        );
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            ui.label("into");
            copy.branch(ui, "master");
            ui.label("from");
            copy.branch(ui, "codex/text-copy-menu");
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

fn review_status_stories() -> [Story; 6] {
    [
        Story {
            folder: INTEGRATION,
            tags: &["review", "status", "page"],
            group: "PR review status",
            name: "Review status · Overview",
            make: || review_status(Tab::Overview, MIXED),
        },
        Story {
            folder: INTEGRATION,
            tags: &["review", "status", "page"],
            group: "PR review status",
            name: "Review status · Approval",
            make: || review_status(Tab::Review, &[("leopark", "APPROVED")]),
        },
        Story {
            folder: INTEGRATION,
            tags: &["review", "status", "page"],
            group: "PR review status",
            name: "Review status · Disagreement",
            make: || review_status(Tab::Review, MIXED),
        },
        Story {
            folder: INTEGRATION,
            tags: &["review", "status", "page"],
            group: "PR review status",
            name: "Review status · Unreviewed",
            make: || review_status(Tab::Review, &[]),
        },
        Story {
            folder: INTEGRATION,
            tags: &["review", "status", "page", "layout"],
            group: "PR review status",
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
        Story {
            folder: COMPONENT,
            tags: &["review", "status"],
            group: "PR review status",
            name: "Badge and reviewer decisions",
            make: || {
                Box::new(ReviewStatus(State::review_status_sample(
                    Tab::Review,
                    MIXED,
                )))
            },
        },
    ]
}

struct Checks(State, f32);

impl StoryState for Checks {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::Slider::new(&mut self.1, 188. ..=370.).text("Checks width"));
        ui.vertical(|ui| {
            ui.set_max_width(self.1.min(ui.available_width()));
            self.0.preview_checks(ui);
        });
    }
}

struct ReviewStatus(State);

impl StoryState for ReviewStatus {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(360.);
        self.0.preview_review_status(ui);
    }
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
    let mut marks = crate::ui::marks::Files::default();
    marks.mark("src/nav.rs", 0);
    Box::new(Fixture(state, Layout::Marked(marks)))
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
    Actions(f32),
    Marked(crate::ui::marks::Files),
    List,
    Workspace,
    Page,
    PageWithAction(String),
    Connection,
    Git(Box<dyn StoryState>),
}
struct Fixture(State, Layout);

impl Fixture {
    fn marks(&self) -> crate::ui::marks::View<'_> {
        let Layout::Marked(files) = &self.1 else {
            return crate::ui::marks::View::default();
        };
        self.0.show_marks(Some(files));
        let current = self
            .0
            .mark_diff(std::path::Path::new("."))
            .and_then(|diff| {
                let (file, hunk) = diff.current?;
                Some(files.contains(&diff.changes[file].path, hunk))
            });
        crate::ui::marks::View {
            files: Some(files),
            current,
        }
    }

    fn toggle_good(&mut self) {
        if let Layout::Marked(files) = &mut self.1
            && let Some(diff) = self.0.mark_diff(std::path::Path::new("."))
            && let Some((file, hunk)) = diff.current
        {
            let path = &diff.changes[file].path;
            if files.contains(path, hunk) {
                files.unmark(path, hunk);
            } else {
                files.mark(path, hunk);
            }
        }
    }
}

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
            if let Some(SidebarEvent::PullRequest(action)) =
                pulls::column(ui, &self.0, 0.85, crate::ui::marks::View::default())
            {
                if action == Event::Refresh {
                    self.0 = State::list_sample();
                } else {
                    self.0.preview(action, ui.ctx());
                }
            }
            return;
        }
        if let Layout::Actions(width) = &mut self.1 {
            ui.add(egui::Slider::new(width, 218. ..=400.).text("Card width"));
            ui.vertical(|ui| {
                ui.set_max_width(width.min(ui.available_width()));
                self.0.preview_actions(ui);
            });
            return;
        }
        if matches!(self.1, Layout::Page | Layout::PageWithAction(_)) {
            if let Some(n) = self.0.number() {
                egui::Panel::bottom("review_status")
                    .exact_size(28.)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Layout::PageWithAction(action) = &self.1 {
                                ui.weak(action);
                                ui.separator();
                            }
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
                        event = pulls::column(ui, &self.0, ratio, self.marks());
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
            Some(SidebarEvent::PullRequest(Event::ToggleGood)) => self.toggle_good(),
            Some(SidebarEvent::PullRequest(Event::Connect)) => self.1 = Layout::Connection,
            Some(SidebarEvent::PullRequest(action)) => {
                if let Some(label) = stack_action(&action) {
                    self.1 = Layout::PageWithAction(label);
                } else {
                    self.0.preview(action, ui.ctx());
                }
            }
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
