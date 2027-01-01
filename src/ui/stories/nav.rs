//! Floating navigation map stories: levels, views, visual selection, and animations.

use super::Story;
use super::StoryState;
use crate::git::FileStat;
use crate::shell::ComposerMode;
use crate::ui::nav::BranchItem;
use crate::ui::nav::CommitItem;
use crate::ui::nav::DEFAULT_PAGE_LINES;
use crate::ui::nav::FileItem;
use crate::ui::nav::FileLanding;
use crate::ui::nav::HunkItem;
use crate::ui::nav::NavContext;
use crate::ui::nav::NavEffect;
use crate::ui::nav::NavHover;
use crate::ui::nav::NavKey;
use crate::ui::nav::NavLevel;
use crate::ui::nav::NavMapEvent;
use crate::ui::nav::NavState;
use crate::ui::nav::TargetView;
use crate::ui::nav::ZenDiffView;
use crate::ui::nav::show;

const STORY_BRANCHES: [BranchItem<'static>; 3] = [
    BranchItem {
        name: "add-vim-like-nav",
        stat: FileStat::Lines {
            added: 312,
            removed: 64,
        },
    },
    BranchItem {
        name: "feat/floating-map",
        stat: FileStat::Lines {
            added: 88,
            removed: 19,
        },
    },
    BranchItem {
        name: "master",
        stat: FileStat::Lines {
            added: 0,
            removed: 0,
        },
    },
];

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

const SAMPLE: [&str; 4] = [
    "fn summary(name: &str) -> String {",
    "    let label = name.trim();",
    "    format!(\"Hello, {label} · 東京\")",
    "}",
];

fn cursor_story(keys: &[NavKey]) -> Box<dyn StoryState> {
    let mut fixture = Fixture::new(
        NavLevel::Hunk,
        TargetView::Branches,
        ZenDiffView::Unified,
        ComposerMode::Idle,
    );
    for &key in keys {
        fixture.apply_key(key, -1.);
    }
    Box::new(fixture)
}

const GROUP: &str = "Navigation map";

fn visual_text_story() -> Box<dyn StoryState> {
    cursor_story(&[
        NavKey::L,
        NavKey::Tab,
        NavKey::Word,
        NavKey::V,
        NavKey::J,
        NavKey::Word,
    ])
}

pub(super) fn stories() -> Vec<Story> {
    [cursor_stories(), diff_and_history()].concat()
}

fn cursor_stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Workspace",
            tags: &["keyboard", "diff"],
            group: GROUP,
            name: "Horizontal scrolling",
            make: || Box::<LongLines>::default(),
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["keyboard"],
            group: GROUP,
            name: "Interactive sandbox",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::File,
                    TargetView::Branches,
                    ZenDiffView::Unified,
                    ComposerMode::ReviewComment,
                ))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "selection"],
            group: GROUP,
            name: "Line cursor",
            make: || cursor_story(&[NavKey::L]),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "selection"],
            group: GROUP,
            name: "Free-form cursor",
            make: || cursor_story(&[NavKey::L, NavKey::Tab, NavKey::Word]),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "selection"],
            group: GROUP,
            name: "Visual text selection",
            make: visual_text_story,
        },
    ]
}

fn diff_and_history() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard"],
            group: GROUP,
            name: "Unified hunks",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Hunk,
                    TargetView::Branches,
                    ZenDiffView::Unified,
                    ComposerMode::ReviewComment,
                ))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "layout"],
            group: GROUP,
            name: "Split right & left",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Hunk,
                    TargetView::Branches,
                    ZenDiffView::SplitAfter,
                    ComposerMode::ReviewComment,
                ))
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "selection"],
            group: GROUP,
            name: "Visual line selection",
            make: || {
                let mut fixture = Fixture::new(
                    NavLevel::Line,
                    TargetView::Branches,
                    ZenDiffView::SplitBefore,
                    ComposerMode::Idle,
                );
                fixture.nav.set_visual_range_for_story(12, 18);
                Box::new(fixture)
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard", "selection", "annotations"],
            group: GROUP,
            name: "Selection actions",
            make: || {
                let mut fixture = Fixture::new(
                    NavLevel::Selection,
                    TargetView::Branches,
                    ZenDiffView::SplitAfter,
                    ComposerMode::AskAi,
                );
                fixture.nav.set_visual_range_for_story(12, 18);
                Box::new(fixture)
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["keyboard"],
            group: GROUP,
            name: "Branches and commits",
            make: || {
                Box::new(Fixture::new(
                    NavLevel::Target,
                    TargetView::Commits,
                    ZenDiffView::Unified,
                    ComposerMode::ReviewComment,
                ))
            },
        },
    ]
}

struct Fixture {
    nav: NavState,
    branches: Vec<BranchItem<'static>>,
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
    fn composer_target(&self) -> Option<(ZenDiffView, u32, u32)> {
        if self.nav.level() != NavLevel::Hunk {
            return self.nav.line_target();
        }
        let start = STORY_HUNKS.get(self.active_hunk)?.line;
        Some((self.nav.file_view(), start, start + 3))
    }

    fn new(
        level: NavLevel,
        target_view: TargetView,
        file_view: ZenDiffView,
        selection_action: ComposerMode,
    ) -> Self {
        let mut nav = NavState::new();
        nav.configure_for_story(level, target_view, file_view, selection_action);
        Self {
            nav,
            branches: STORY_BRANCHES.to_vec(),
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
        self.notice = None;
        let effect = self.with_ctx(|nav, ctx| nav.on_key(key, ctx, now));
        if let Some(effect) = effect {
            self.apply_effect(effect);
        }
    }

    fn apply_g(&mut self, now: f64) {
        let effect = self.with_ctx(|nav, ctx| nav.on_g_press(ctx, now));
        if let Some(effect) = effect {
            self.apply_effect(effect);
        }
    }

    fn with_ctx<R>(&mut self, f: impl FnOnce(&mut NavState, &NavContext<'_>) -> R) -> R {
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
            active_branch: self.branches[self.active_branch].name,
            commits: &commits,
            active_commit_oid: self.commits.get(self.active_commit).map(|c| c.0.as_str()),
            files: &self.files,
            active_file: self.files.get(self.active_file).map(|f| f.path),
            hunks: &STORY_HUNKS,
            active_hunk: Some(self.active_hunk),
            composer_target: self.composer_target(),
            line_count: 140,
            active_line: self.active_line,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: sample_line(self.nav.line_cursor()),
            line_window: None,
            split_left_oid: "d4e5f60718293",
            split_right_oid: "a1b2c3d4e5f60",
        };
        f(&mut self.nav, &ctx)
    }

    fn apply_effect(&mut self, effect: NavEffect) {
        match effect {
            NavEffect::SelectBranch(branch) => {
                if let Some(idx) = self.branches.iter().position(|b| b.name == branch) {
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
            NavEffect::SetZenDiffView {
                anchor_line,
                focus_hunk,
                ..
            } => {
                if let Some(idx) = focus_hunk {
                    self.active_hunk = idx;
                }
                self.active_line = anchor_line;
            }
            NavEffect::RevealHunk(idx) => {
                self.active_hunk = idx;
            }
            NavEffect::FocusLine(line) => self.active_line = line,
            NavEffect::FocusComposer => {
                let range = self.nav.visual_line_range();
                let mode = self.nav.selection_action().label();
                self.nav.finish_composing();
                self.notice = Some(match range {
                    Some((start_line, end_line)) => {
                        format!("{mode} finished on L{start_line}-L{end_line}")
                    }
                    None => format!("{mode} finished"),
                });
            }
        }
    }
}

fn sample_line(line: u32) -> &'static str {
    SAMPLE[usize::try_from((line + 1) % 4).unwrap_or_default()]
}

fn paint_sample(ui: &egui::Ui, rect: egui::Rect, nav: &NavState, hunk: usize) {
    use crate::ui::text_view::cursor;
    let painter = ui.painter_at(rect);
    let cursor = nav.cursor();
    let first = cursor.map_or(STORY_HUNKS[hunk].line, |c| c.line.saturating_sub(2).max(1));
    for i in 0..5_u16 {
        let line = first + u32::from(i);
        let row = egui::Rect::from_min_size(
            rect.min + egui::vec2(16., 12. + f32::from(i) * 23.),
            egui::vec2(rect.width() - 32., 23.),
        );
        let origin = row.min + egui::vec2(58., 2.);
        let font = egui::FontId::monospace(15.);
        let galley = painter.layout_no_wrap(
            sample_line(line).into(),
            font.clone(),
            ui.visuals().text_color(),
        );
        if i < 4 {
            painter.rect_filled(
                row,
                0.,
                egui::Color32::from_rgba_unmultiplied(50, 180, 100, 24),
            );
        }
        if let Some(c) = cursor {
            if c.mode == crate::ui::nav::LineMode::Lines
                && nav
                    .visual_line_range()
                    .is_some_and(|(a, b)| (a..=b).contains(&line))
            {
                painter.rect_filled(row, 0., ui.visuals().selection.bg_fill.gamma_multiply(0.4));
            }
            cursor::Row {
                line,
                rect: row,
                origin,
                galley: &galley,
            }
            .paint(ui, &painter, c, ui.make_persistent_id("sample"));
        } else if nav.level() == NavLevel::Hunk && i == 0 {
            cursor::hunk(
                &painter,
                egui::Rect::from_min_size(row.min, egui::vec2(row.width(), 92.)),
                0.,
            );
        }
        painter.text(
            row.left_center() + egui::vec2(12., 0.),
            egui::Align2::LEFT_CENTER,
            line.to_string(),
            font,
            ui.visuals().weak_text_color(),
        );
        painter.galley(origin, galley, ui.visuals().text_color());
    }
}

impl Fixture {
    fn controls(&mut self, ui: &mut egui::Ui, now: f64) {
        ui.label("Use the keys below or click a button. Tab changes the layout at a hunk and switches between Lines and Free-form on a line. V selects text, C comments, and A asks AI.");
        ui.horizontal_wrapped(|ui| {
            for key in [
                NavKey::H,
                NavKey::Top,
                NavKey::PageUp,
                NavKey::HalfPageUp,
                NavKey::K,
                NavKey::J,
                NavKey::HalfPageDown,
                NavKey::PageDown,
                NavKey::Bottom,
                NavKey::L,
                NavKey::ShiftTab,
                NavKey::Tab,
                NavKey::Word,
                NavKey::BackWord,
                NavKey::LineStart,
                NavKey::LineEnd,
                NavKey::V,
                NavKey::Comment,
                NavKey::Ask,
                NavKey::Enter,
                NavKey::Escape,
            ] {
                if ui.button(key.badge()).clicked() {
                    self.apply_key(key, now);
                }
            }
        });
        match read_story_input(ui.ctx()) {
            Some(StoryNavInput::Key(key)) => self.apply_key(key, now),
            Some(StoryNavInput::G) => self.apply_g(now),
            None => {}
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
        self.controls(ui, now);
        let width = ui.available_width().max(320.0);
        let (stage_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, 480.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(stage_rect, 6.0, ui.visuals().extreme_bg_color);
        ui.painter().rect_stroke(
            stage_rect,
            6.0,
            ui.visuals().widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );

        paint_sample(ui, stage_rect, &self.nav, self.active_hunk);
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
            active_branch: self.branches[self.active_branch].name,
            commits: &commits,
            active_commit_oid: self.commits.get(self.active_commit).map(|c| c.0.as_str()),
            files: &self.files,
            active_file: self.files.get(self.active_file).map(|f| f.path),
            hunks: &STORY_HUNKS,
            active_hunk: Some(self.active_hunk),
            composer_target: self.composer_target(),
            line_count: 140,
            active_line: self.active_line,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: sample_line(self.nav.line_cursor()),
            line_window: None,
            split_left_oid: "d4e5f60718293",
            split_right_oid: "a1b2c3d4e5f60",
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

enum StoryNavInput {
    Key(NavKey),
    G,
}

fn read_story_input(ctx: &egui::Context) -> Option<StoryNavInput> {
    let captured = ctx.input(|input| {
        if input.key_pressed(egui::Key::W) {
            Some(StoryNavInput::Key(NavKey::Word))
        } else if input.modifiers.is_none() && input.key_pressed(egui::Key::B) {
            Some(StoryNavInput::Key(NavKey::BackWord))
        } else if input.key_pressed(egui::Key::Num0) {
            Some(StoryNavInput::Key(NavKey::LineStart))
        } else if input.modifiers.shift && input.key_pressed(egui::Key::Num4) {
            Some(StoryNavInput::Key(NavKey::LineEnd))
        } else if input.key_pressed(egui::Key::H) {
            Some(StoryNavInput::Key(NavKey::H))
        } else if input.key_pressed(egui::Key::J) {
            Some(StoryNavInput::Key(NavKey::J))
        } else if input.key_pressed(egui::Key::K) {
            Some(StoryNavInput::Key(NavKey::K))
        } else if input.key_pressed(egui::Key::L) {
            Some(StoryNavInput::Key(NavKey::L))
        } else if input.key_pressed(egui::Key::Tab) {
            Some(StoryNavInput::Key(if input.modifiers.shift {
                NavKey::ShiftTab
            } else {
                NavKey::Tab
            }))
        } else if input.modifiers.is_none() && input.key_pressed(egui::Key::C) {
            Some(StoryNavInput::Key(NavKey::Comment))
        } else if input.modifiers.is_none() && input.key_pressed(egui::Key::A) {
            Some(StoryNavInput::Key(NavKey::Ask))
        } else if input.key_pressed(egui::Key::V) {
            Some(StoryNavInput::Key(NavKey::V))
        } else if input.key_pressed(egui::Key::G) {
            Some(if input.modifiers.shift {
                StoryNavInput::Key(NavKey::Bottom)
            } else {
                StoryNavInput::G
            })
        } else if input.key_pressed(egui::Key::Home) {
            Some(StoryNavInput::Key(NavKey::Top))
        } else if input.key_pressed(egui::Key::End) {
            Some(StoryNavInput::Key(NavKey::Bottom))
        } else if input.modifiers.ctrl && input.key_pressed(egui::Key::F)
            || input.key_pressed(egui::Key::PageDown)
        {
            Some(StoryNavInput::Key(NavKey::PageDown))
        } else if input.modifiers.ctrl && input.key_pressed(egui::Key::B)
            || input.key_pressed(egui::Key::PageUp)
        {
            Some(StoryNavInput::Key(NavKey::PageUp))
        } else if input.modifiers.ctrl && input.key_pressed(egui::Key::D) {
            Some(StoryNavInput::Key(NavKey::HalfPageDown))
        } else if input.modifiers.ctrl && input.key_pressed(egui::Key::U) {
            Some(StoryNavInput::Key(NavKey::HalfPageUp))
        } else if input.key_pressed(egui::Key::Enter) {
            Some(StoryNavInput::Key(NavKey::Enter))
        } else if input.key_pressed(egui::Key::Escape) {
            Some(StoryNavInput::Key(NavKey::Escape))
        } else {
            None
        }
    });
    if matches!(
        captured,
        Some(StoryNavInput::Key(NavKey::Tab | NavKey::ShiftTab))
    ) {
        ctx.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    }
    captured
}

#[derive(Default)]
struct LongLines {
    viewer: crate::ui::text_view::PatchState,
    keys: crate::ui::text_view::PanKeys,
    center: Option<crate::ui::SourceDocument>,
}

impl StoryState for LongLines {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Scroll with ← / →, zh / zl (one column) or zH / zL (half a pane).");
        self.viewer.zen = crate::ui::NavMode::Zen;
        self.viewer.sync_navigation();
        ui.input_mut(|input| {
            let now = input.time;
            input.events.retain(|event| {
                !matches!(event, egui::Event::Key { key, modifiers, pressed: true, .. }
                    if self.keys.press(*key, *modifiers, now))
            });
        });
        self.viewer.pan_code(std::mem::take(&mut self.keys.delta));
        let center = self.center.get_or_insert_with(|| {
            let columns = (1..=36).map(|i| format!("field_{i}")).collect::<Vec<_>>().join(", ");
            crate::ui::SourceDocument::diff(
                "src/report.rs".into(),
                crate::diff::parse_unified(&format!("@@ -1,3 +1,3 @@\n fn report() {{\n-    write({columns});\n+    write_csv({columns});\n }}\n")),
                crate::ui::DiffOrigin::GitHub,
            )
        });
        self.viewer.poll(ui.ctx());
        self.viewer
            .show(ui, center, Some(0), None, ("base", "head"), &|_| None);
    }
}
