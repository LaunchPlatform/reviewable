//! Floating navigation map stories: levels, views, visual selection, and animations.

use super::Story;
use super::StoryState;
use crate::git::FileStat;
use crate::ui::nav::CommitItem;
use crate::ui::nav::FileItem;
use crate::ui::nav::FileLanding;
use crate::ui::nav::FileView;
use crate::ui::nav::HunkItem;
use crate::ui::nav::NavContext;
use crate::ui::nav::NavEffect;
use crate::ui::nav::NavHover;
use crate::ui::nav::NavKey;
use crate::ui::nav::NavLevel;
use crate::ui::nav::NavMapEvent;
use crate::ui::nav::NavState;
use crate::ui::nav::SelectionAction;
use crate::ui::nav::TargetView;
use crate::ui::nav::show;

const STORY_HUNKS: [HunkItem<'static>; 3] = [
    HunkItem {
        line: 31,
        summary: "fn paint_hud()",
    },
    HunkItem {
        line: 74,
        summary: "fn paint_center_z_stack()",
    },
    HunkItem {
        line: 118,
        summary: "fn paint_edge_fades()",
    },
];

const GROUP: &str = "Navigation map";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Interactive sandbox",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::File,
                    TargetView::Branches,
                    FileView::Unified,
                    SelectionAction::Comment,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Unified hunks",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Hunk,
                    TargetView::Branches,
                    FileView::Unified,
                    SelectionAction::Comment,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Split right & left",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Hunk,
                    TargetView::Branches,
                    FileView::SplitRight,
                    SelectionAction::Comment,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Visual line selection",
            make: || {
                let mut fixture = Fixture::new(
                    NavLevel::Line,
                    TargetView::Branches,
                    FileView::SplitLeft,
                    SelectionAction::Comment,
                );
                fixture.nav.set_visual_range_for_story(12, 18);
                Box::new(fixture)
            },
        },
        Story {
            group: GROUP,
            name: "Selection actions",
            make: || {
                let mut fixture = Fixture::new(
                    NavLevel::Selection,
                    TargetView::Branches,
                    FileView::SplitRight,
                    SelectionAction::WaitWhat,
                );
                fixture.nav.set_visual_range_for_story(12, 18);
                Box::new(fixture)
            },
        },
        Story {
            group: GROUP,
            name: "Branches and commits",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Target,
                    TargetView::Commits,
                    FileView::Unified,
                    SelectionAction::Comment,
                ))
            },
        },
    ]
}

struct Fixture {
    nav: NavState,
    branches: Vec<String>,
    active_branch: usize,
    commits: Vec<(String, String, String)>,
    active_commit: usize,
    files: Vec<FileItem<'static>>,
    active_file: usize,
    active_hunk: usize,
    active_line: u32,
    notice: Option<String>,
    initialized: bool,
}

impl Fixture {
    fn new(
        level: NavLevel,
        target_view: TargetView,
        file_view: FileView,
        selection_action: SelectionAction,
    ) -> Self {
        let mut nav = NavState::new();
        nav.configure_for_story(level, target_view, file_view, selection_action);
        Self {
            nav,
            branches: vec![
                "add-vim-like-nav".to_owned(),
                "feat/floating-map".to_owned(),
                "master".to_owned(),
            ],
            active_branch: 0,
            commits: vec![
                (
                    "a1b2c3d4e5f60".to_owned(),
                    "a1b2c3d".to_owned(),
                    "Add floating navigation map".to_owned(),
                ),
                (
                    "b2c3d4e5f6071".to_owned(),
                    "b2c3d4e".to_owned(),
                    "Wire Tab view carousel".to_owned(),
                ),
                (
                    "c3d4e5f607182".to_owned(),
                    "c3d4e5f".to_owned(),
                    "Support visual line selection".to_owned(),
                ),
                (
                    "d4e5f60718293".to_owned(),
                    "d4e5f60".to_owned(),
                    "Initial commit".to_owned(),
                ),
            ],
            active_commit: 0,
            files: vec![
                FileItem {
                    path: "src/lib.rs",
                    stat: FileStat::Lines {
                        added: 18,
                        removed: 4,
                    },
                },
                FileItem {
                    path: "src/main.rs",
                    stat: FileStat::Lines {
                        added: 123,
                        removed: 45,
                    },
                },
                FileItem {
                    path: "src/ui/nav/state.rs",
                    stat: FileStat::Lines {
                        added: 342,
                        removed: 67,
                    },
                },
                FileItem {
                    path: "src/ui/nav/map.rs",
                    stat: FileStat::Lines {
                        added: 289,
                        removed: 19,
                    },
                },
                FileItem {
                    path: "src/ui/app/nav.rs",
                    stat: FileStat::Lines {
                        added: 96,
                        removed: 12,
                    },
                },
                FileItem {
                    path: "docs/navigation.md",
                    stat: FileStat::Lines {
                        added: 214,
                        removed: 0,
                    },
                },
            ],
            active_file: 1,
            active_hunk: 0,
            active_line: 12,
            notice: None,
            initialized: false,
        }
    }

    fn apply_key(&mut self, key: NavKey, now: f64) {
        let commits: Vec<CommitItem<'_>> = self
            .commits
            .iter()
            .map(|(oid, short_oid, subject)| CommitItem {
                oid: oid.as_str(),
                short_oid: short_oid.as_str(),
                subject: subject.as_str(),
            })
            .collect();
        let ctx = NavContext {
            project_name: "Reviewable",
            branches: &self.branches,
            active_branch: &self.branches[self.active_branch],
            commits: &commits,
            active_commit_oid: self.commits.get(self.active_commit).map(|c| c.0.as_str()),
            files: &self.files,
            active_file: self.files.get(self.active_file).map(|f| f.path),
            hunks: &STORY_HUNKS,
            active_hunk: Some(self.active_hunk),
            line_count: 140,
            active_line: self.active_line,
        };
        if let Some(effect) = self.nav.on_key(key, &ctx, now) {
            match effect {
                NavEffect::SelectBranch(branch) => {
                    if let Some(idx) = self.branches.iter().position(|b| b == &branch) {
                        self.active_branch = idx;
                    }
                }
                NavEffect::SelectCommit(oid) => {
                    if let Some(idx) = self.commits.iter().position(|c| c.0 == oid) {
                        self.active_commit = idx;
                    }
                }
                NavEffect::SelectCommitRange { target_oid, .. } => {
                    if let Some(idx) = self.commits.iter().position(|c| c.0 == target_oid) {
                        self.active_commit = idx;
                    }
                }
                NavEffect::RestoreBranchCompare => {}
                NavEffect::OpenFile { path, landing } => {
                    if let Some(idx) = self.files.iter().position(|f| f.path == path) {
                        self.active_file = idx;
                    }
                    match landing {
                        FileLanding::FirstHunk => self.active_hunk = 0,
                        FileLanding::LastHunk => self.active_hunk = 2,
                        FileLanding::Keep => {}
                    }
                }
                NavEffect::SetFileView {
                    anchor_line,
                    focus_hunk,
                    ..
                } => {
                    if let Some(idx) = focus_hunk {
                        self.active_hunk = idx;
                    }
                    self.active_line = anchor_line;
                }
                NavEffect::RevealHunk(idx) => self.active_hunk = idx,
                NavEffect::FocusLine(line) => self.active_line = line,
                NavEffect::OpenComment {
                    start_line,
                    end_line,
                } => {
                    self.notice =
                        Some(format!("Comment draft opened on L{start_line}-L{end_line}"));
                }
                NavEffect::InvokeSkill {
                    action,
                    start_line,
                    end_line,
                } => {
                    self.notice = Some(format!(
                        "{} triggered on L{start_line}-L{end_line}",
                        action.label()
                    ));
                }
            }
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let now = ui.ctx().input(|input| input.time);
        if !self.initialized {
            self.nav.reveal_at(now);
            self.initialized = true;
        }
        ui.label("Press H / J / K / L / Tab / V / Enter / Esc or click buttons below.");
        ui.horizontal_wrapped(|ui| {
            for key in [
                NavKey::H,
                NavKey::K,
                NavKey::J,
                NavKey::L,
                NavKey::ShiftTab,
                NavKey::Tab,
                NavKey::V,
                NavKey::Enter,
                NavKey::Escape,
            ] {
                if ui.button(key.badge()).clicked() {
                    self.apply_key(key, now);
                }
            }
        });
        if let Some(key) = read_story_key(ui.ctx()) {
            self.apply_key(key, now);
        }

        let width = ui.available_width().max(620.0);
        let (stage_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, 420.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(stage_rect, 6.0, ui.visuals().extreme_bg_color);
        ui.painter().rect_stroke(
            stage_rect,
            6.0,
            ui.visuals().widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );

        let commits: Vec<CommitItem<'_>> = self
            .commits
            .iter()
            .map(|(oid, short_oid, subject)| CommitItem {
                oid: oid.as_str(),
                short_oid: short_oid.as_str(),
                subject: subject.as_str(),
            })
            .collect();
        let ctx = NavContext {
            project_name: "Reviewable",
            branches: &self.branches,
            active_branch: &self.branches[self.active_branch],
            commits: &commits,
            active_commit_oid: self.commits.get(self.active_commit).map(|c| c.0.as_str()),
            files: &self.files,
            active_file: self.files.get(self.active_file).map(|f| f.path),
            hunks: &STORY_HUNKS,
            active_hunk: Some(self.active_hunk),
            line_count: 140,
            active_line: self.active_line,
        };
        let mut clicked_keys = Vec::new();
        let mut hovered = NavHover::Away;
        if let Some(model) = self
            .nav
            .model(&ctx, now, stage_rect, self.notice.as_deref())
        {
            let report = show(ui, &model);
            if report.hovered {
                hovered = NavHover::Hovered;
            }
            for event in report.events {
                match event {
                    NavMapEvent::Key(key) => clicked_keys.push(key),
                }
            }
        }
        self.nav.set_hover(hovered, now);
        for key in clicked_keys {
            self.apply_key(key, now);
        }
        if self.nav.needs_repaint(now) {
            ui.ctx().request_repaint();
        }
    }
}

fn read_story_key(ctx: &egui::Context) -> Option<NavKey> {
    let key = ctx.input(|input| {
        if input.key_pressed(egui::Key::H) {
            Some(NavKey::H)
        } else if input.key_pressed(egui::Key::J) {
            Some(NavKey::J)
        } else if input.key_pressed(egui::Key::K) {
            Some(NavKey::K)
        } else if input.key_pressed(egui::Key::L) {
            Some(NavKey::L)
        } else if input.key_pressed(egui::Key::Tab) {
            Some(if input.modifiers.shift {
                NavKey::ShiftTab
            } else {
                NavKey::Tab
            })
        } else if input.key_pressed(egui::Key::V) {
            Some(NavKey::V)
        } else if input.key_pressed(egui::Key::Enter) {
            Some(NavKey::Enter)
        } else if input.key_pressed(egui::Key::Escape) {
            Some(NavKey::Escape)
        } else {
            None
        }
    });
    if matches!(key, Some(NavKey::Tab | NavKey::ShiftTab)) {
        ctx.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    }
    key
}
