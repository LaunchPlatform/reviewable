//! Offline GitHub states. Story interactions never send requests.
use super::{Story, StoryState};
mod markdown;
mod view;

use crate::diff::{DiffLine, LineKind};
use crate::git::ChangedFile;
use crate::ui::nav::NavKey;
use markdown::Markdown;
use std::collections::HashSet;

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "Pull requests",
            name: "Connect GitHub",
            make: || Box::new(Fixture(State::signed_out(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Select repository",
            make: || {
                Box::new(Fixture(
                    State {
                        error: Some(Failure::Access("acme/reviewable".into())),
                        ..State::default()
                    },
                    Layout::Workspace,
                ))
            },
        },
        Story {
            group: "Pull requests",
            name: "Overview and changed files",
            make: || Box::new(Fixture(State::sample(), Layout::Workspace)),
        },
        Story {
            group: "Pull requests",
            name: "Pull request page",
            make: || Box::new(Fixture(State::sample(), Layout::Page)),
        },
    ]
}

enum Layout {
    Workspace,
    Page,
    Connection,
    Git(Box<dyn StoryState>),
}
struct Fixture(State, Layout);

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut event = None;
        if let Layout::Git(git) = &mut self.1 {
            git.ui(ui);
            return;
        }
        if matches!(self.1, Layout::Connection) {
            let mut account = crate::ui::github::View::default();
            if matches!(self.0.error, Some(Failure::Access(_))) {
                account.login = Some("octocat".into());
                account.access = Some(Vec::new());
            }
            let _ = crate::ui::github::show(ui, &account);
            return;
        }
        if matches!(self.1, Layout::Page) {
            event = view::page(ui, &self.0);
        } else {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(
                        if self.0.unavailable() { 332. } else { 285. },
                        ui.available_height(),
                    ),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        event = view::column(ui, &self.0, self.0.ratio.unwrap_or(0.5));
                    },
                );
                ui.separator();
                ui.vertical(|ui| {
                    if let Some(action) = view::page(ui, &self.0) {
                        event = Some(action);
                    }
                });
            });
        }
        match event {
            Some(Event::Connect) => self.1 = Layout::Connection,
            Some(Event::Git) => self.1 = Layout::Git(super::commits::default_branch()),
            Some(action) => self.0.handle(action),
            None => {}
        }
    }
}

#[derive(Default)]
struct Details {
    body: Markdown,
    comments: Vec<(String, String, Markdown)>,
    created: String,
    labels: Vec<String>,
    merge_state: String,
    mergeable: bool,
    checks: Vec<(String, String)>,
    reviews: Vec<(String, String)>,
    changes: Changes,
    conflict: bool,
}

#[derive(Debug)]
enum Failure {
    SignIn,
    Access(String),
}

#[derive(Default)]
struct Pull {
    number: u64,
    title: String,
    author: String,
    base: String,
    branch: String,
    draft: bool,
    commits: Vec<(String, String)>,
}

#[derive(Default)]
struct Changes {
    files: Vec<ChangedFile>,
    patches: Vec<Vec<DiffLine>>,
    hunks: Vec<(usize, usize)>,
}

impl Changes {
    fn add_patch(&mut self, patch: &str) {
        let lines = crate::diff::parse_unified(patch).lines;
        let start = self.hunks.len();
        let mut editing = false;
        for (row, line) in lines.iter().enumerate() {
            let edit = matches!(line.kind, LineKind::Added | LineKind::Removed);
            if edit && (!editing || line.hunk_break) {
                self.hunks.push((self.patches.len(), row));
            }
            editing = edit;
        }
        if let Some(file) = self.files.last_mut() {
            file.hunk_count = self.hunks.len() - start;
        }
        self.patches.push(lines);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    Commits,
}

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Refresh,
    Connect,
    Expand(u64),
    Open(usize),
    OpenTab(usize),
    Commit(usize, usize),
    File(usize),
    Step(NavKey),
    Tab(Tab),
    Confirm,
    Cancel,
    Merge,
    Edit(String),
    Comment,
    Git,
    Split(f32),
}

#[derive(Default)]
struct State {
    repo: String,
    list: Vec<Pull>,
    expanded: HashSet<u64>,
    selected: Option<usize>,
    details: Option<Box<Details>>,
    commit: Option<usize>,
    file: Option<usize>,
    hunk: Option<usize>,
    scroll: std::cell::Cell<Option<usize>>,
    tab: Tab,
    error: Option<Failure>,
    ratio: Option<f32>,
    confirm: bool,
    draft: String,
    generation: u64,
    notice: Option<&'static str>,
}

impl State {
    fn unavailable(&self) -> bool {
        self.repo.is_empty()
    }
    fn current(&self) -> Option<&Pull> {
        self.list.get(self.selected?)
    }
    fn changes(&self) -> Option<&Changes> {
        Some(&self.details.as_ref()?.changes)
    }

    fn step(&mut self, key: NavKey) {
        let Some(changes) = self.changes() else {
            return;
        };
        let next = match (key, self.hunk) {
            (NavKey::J, Some(i)) => Some(i + 1),
            (NavKey::K, Some(i)) => i.checked_sub(1),
            (NavKey::J, None) => changes
                .hunks
                .iter()
                .position(|&(f, _)| self.file.is_none_or(|file| f >= file)),
            (NavKey::K, None) => changes
                .hunks
                .iter()
                .rposition(|&(f, _)| self.file.is_some_and(|file| f < file)),
            _ => None,
        };
        if let Some(i) = next
            && let Some(&(file, row)) = changes.hunks.get(i)
        {
            self.file = Some(file);
            self.hunk = Some(i);
            self.scroll.set(Some(row));
        }
    }

    fn select_file(&mut self, i: usize) {
        self.hunk = self
            .changes()
            .and_then(|c| c.hunks.iter().position(|&(f, _)| f == i));
        self.file = Some(i);
        self.scroll.set(Some(0));
    }

    fn reset_page(&mut self) {
        self.commit = None;
        self.file = None;
        self.hunk = None;
        self.confirm = false;
        self.scroll.set(None);
    }

    fn handle(&mut self, event: Event) {
        self.notice = None;
        match event {
            Event::Refresh => *self = Self::sample(),
            Event::Split(ratio) => self.ratio = Some(ratio),
            Event::Connect | Event::Git => {}
            Event::Expand(n) => {
                if !self.expanded.insert(n) {
                    self.expanded.remove(&n);
                }
            }
            Event::Open(i) | Event::OpenTab(i) => {
                self.reset_page();
                self.selected = Some(i);
                self.tab = Tab::Overview;
                self.generation += 1;
            }
            Event::Commit(index, i) => {
                self.reset_page();
                self.selected = Some(index);
                self.commit = Some(i);
                self.generation += 1;
                self.select_file(0);
            }
            Event::File(i) => self.select_file(i),
            Event::Step(key) => self.step(key),
            Event::Tab(tab) => {
                self.reset_page();
                self.tab = tab;
            }
            Event::Confirm => self.confirm = true,
            Event::Cancel => self.confirm = false,
            Event::Merge => {
                self.confirm = false;
                self.notice = Some("Preview only. No merge was sent to GitHub.");
            }
            Event::Edit(body) => self.draft = body,
            Event::Comment => self.notice = Some("Preview only. No comment was sent to GitHub."),
        }
    }

    fn sample() -> Self {
        let mut changes = Changes::default();
        for path in ["src/nav.rs", "src/diff.rs"] {
            changes.files.push(ChangedFile {
                hunk_count: 0,
                path: path.into(),
                status: "M".into(),
                old_path: None,
                stat: crate::git::FileStat::Lines {
                    added: 2,
                    removed: 1,
                },
            });
            changes.add_patch("@@ -1,2 +1,3 @@\n-old\n+new\n context\n+next");
        }
        Self {
            repo: "acme/reviewable".into(),
            list: vec![Pull {
                number: 248,
                title: "Add keyboard shortcuts for diff navigation".into(),
                author: "Maya Chen".into(),
                base: "main".into(),
                branch: "diff-shortcuts".into(),
                commits: vec![
                    ("f0f0abc".into(), "Bind navigation keys".into()),
                    ("2a042aa".into(), "Continue across files".into()),
                    ("807a981".into(), "Highlight the active hunk".into()),
                ],
                ..Pull::default()
            }],
            selected: Some(0),
            details: Some(Box::new(Details {
                body: Markdown::parse(
                    "## Summary\nMove between changes without leaving the keyboard. The new shortcuts follow the same file order as the changed files pane.\n\n### What changed\n- Use `J` and `K` to move between hunks.\n- Continue into the next file at the last hunk.\n- Keep the active hunk visible in the minimap.\n\n### Testing\n- [x] Unit tests pass locally\n- [x] Checked unified and split diffs",
                ),
                created: "2h ago".into(),
                labels: vec!["enhancement".into(), "navigation".into()],
                mergeable: true,
                merge_state: "CLEAN".into(),
                checks: ["Unit tests", "Formatting", "Clippy", "Documentation"]
                    .into_iter()
                    .map(|name| (name.into(), "SUCCESS".into()))
                    .collect(),
                reviews: vec![("Leo Park".into(), "APPROVED".into())],
                comments: vec![(
                    "Leo Park".into(),
                    "1h ago".into(),
                    Markdown::parse(
                        "The new highlight makes it much easier to follow the jump. Tested both directions across files.",
                    ),
                )],
                changes,
                ..Details::default()
            })),
            ..Self::default()
        }
    }
    fn signed_out() -> Self {
        Self {
            error: Some(Failure::SignIn),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, NavKey, State, Tab};

    #[test]
    fn steps_over_file_boundaries_and_stops_at_edges() {
        let mut state = State::sample();
        for expected in [0, 0, 1, 1, 1] {
            state.step(NavKey::J);
            assert_eq!(state.file, Some(expected));
        }
        for expected in [1, 0, 0, 0] {
            state.step(NavKey::K);
            assert_eq!(state.file, Some(expected));
        }
        assert_eq!(state.hunk, Some(0));
    }

    #[test]
    fn preview_actions_keep_the_review_and_draft_local() {
        let mut state = State::sample();
        state.handle(Event::Edit("preview".into()));
        state.handle(Event::Comment);
        assert_eq!(state.draft, "preview");
        assert_eq!(state.details.as_ref().unwrap().comments.len(), 1);
        assert!(state.notice.is_some());
        state.handle(Event::Confirm);
        state.handle(Event::Merge);
        assert!(!state.confirm);
        assert!(state.notice.is_some());
        assert_eq!(state.current().unwrap().number, 248);
    }

    #[test]
    fn expanding_keeps_selection_and_switching_tabs_cancels_confirmation() {
        let mut state = State::sample();
        assert!(state.expanded.is_empty());
        state.handle(Event::Expand(248));
        assert!(state.expanded.contains(&248));

        state.handle(Event::Confirm);
        state.handle(Event::Tab(Tab::Commits));
        assert!(!state.confirm);
        assert_eq!(state.selected, Some(0));
    }
}
