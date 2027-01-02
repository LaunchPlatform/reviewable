//! Glue between the command panel and the open repository.
//!
//! File paths come from the worktree already loaded for the Files tab. Diffs
//! come from the comparison already loaded for the Git tab. Neither list touches
//! the disk on the UI thread.

use std::collections::HashSet;

use crate::ui::command_panel::CommandGates;
use crate::ui::command_panel::CommandPanelProps;
use crate::ui::command_panel::FileMark;
use crate::ui::command_panel::PanelDiff;
use crate::ui::command_panel::PanelFile;
use crate::ui::command_panel::PanelMode;
use crate::ui::command_panel::SessionGate;
use crate::ui::command_panel::TreeCap;
use crate::ui::command_panel::tab_gate;
use crate::worktree::TreeNode;

use super::Cmd;
use super::zen_search::Source;

impl crate::ui::ReviewApp {
    pub(super) fn take_command_panel_shortcut(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() {
            return;
        }
        let Some(mode) = ctx.input_mut(consume_palette_shortcut) else {
            return;
        };
        self.toggle_command_panel(ctx, mode);
    }

    pub(super) fn toggle_command_panel(&mut self, ctx: &egui::Context, mode: PanelMode) {
        if self.command_panel.should_close(mode) {
            self.dismiss_command_panel(ctx);
        } else {
            // The panel paints after the draft. Reserve this frame's keys for
            // the panel before a focused editor can publish on Ctrl/Cmd+Enter.
            ctx.memory_mut(egui::Memory::stop_text_input);
            self.open_command_panel(mode);
        }
    }

    pub(super) fn paint_command_panel(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        if self.command_panel.is_open()
            && matches!(self.command_panel.mode(), PanelMode::Zen(_))
            && self.zen_key() != self.ranking.zen_key
        {
            self.dismiss_command_panel(ui.ctx());
        }
        let mut panel = std::mem::take(&mut self.command_panel);
        if panel.is_open() {
            let query = panel.query().to_owned();
            let mode = panel.mode();
            let selected = panel.selected();
            let focus = panel.focus_request();
            let effective = panel.effective_mode();
            if let Some(session) = &self.session
                && effective != PanelMode::Commands
            {
                let input = self.panel_input(session, query.clone(), effective);
                if let Err(err) = self.ranking.update(ui.ctx(), input, &mut panel.queued) {
                    self.ranking.started = None;
                    self.ranking.results = Results::default();
                    self.error = Some(err.to_string());
                }
            } else {
                self.ranking = Ranking::default();
            }
            let files: Vec<_> = self
                .ranking
                .results
                .files
                .iter()
                .map(|(path, mark)| PanelFile { path, mark: *mark })
                .collect();
            let diffs: Vec<_> = self
                .ranking
                .results
                .diffs
                .iter()
                .map(|file| PanelDiff {
                    path: &file.path,
                    status: &file.status,
                    stat: file.stat,
                })
                .collect();
            let commands = crate::ui::command_panel::commands_for(
                command_gates(self),
                crate::ui::shortcut::CommandKey::current(ui.ctx()),
            );
            let tree = if self
                .session
                .as_ref()
                .is_some_and(|session| session.tree_truncated)
            {
                TreeCap::Truncated
            } else {
                TreeCap::Full
            };
            let session = if self.session.is_some() {
                SessionGate::Open
            } else {
                SessionGate::Closed
            };
            let props = CommandPanelProps {
                mode,
                query: &query,
                selected,
                focus,
                files: &files,
                diffs: &diffs,
                commands: &commands,
                recent: &[],
                pending: self.ranking.started,
                queued: panel.queued,
                zen: &self.ranking.results.zen,
                ranked_total: Some(self.ranking.results.total),
                session,
                tree,
            };
            super::events::command_panel(ui, &mut panel, &props, cmds);
        }
        if !panel.is_open() {
            self.ranking = Ranking::default();
        }
        self.command_panel = panel;
    }

    fn panel_input(
        &self,
        session: &crate::ui::RepositorySession,
        query: String,
        effective: PanelMode,
    ) -> Input {
        if matches!(effective, PanelMode::Zen(_)) {
            return Input {
                paths: Arc::clone(&session.catalog),
                changes: Arc::clone(&session.changes),
                recent: vec![],
                query,
                mode: effective,
            };
        }
        let active = self.tabs.active_index();
        let recent = std::iter::once(self.tabs.active())
            .chain(
                self.tabs
                    .tabs()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| (i != active).then_some(t)),
            )
            .filter(|t| {
                if self.in_review() {
                    t.view.pull.is_some()
                        && t.view.requested_head == self.tabs.active().view.requested_head
                        && self
                            .pulls
                            .snapshot_tree()
                            .is_some_and(|tree| tree.sources.contains_key(&t.view.path))
                } else {
                    t.view.pull.is_none()
                }
            })
            .map(|t| &t.view.path)
            .filter(|p| !p.is_empty())
            .cloned()
            .collect();
        Input {
            paths: if self.in_review() {
                self.pulls
                    .snapshot_tree()
                    .map(|t| Arc::clone(&t.paths))
                    .unwrap_or_default()
            } else {
                Arc::clone(&session.catalog)
            },
            changes: if self.in_review() {
                self.pulls.review_catalog()
            } else {
                Arc::clone(&session.changes)
            },
            query,
            mode: effective,
            recent,
        }
    }
    fn open_command_panel(&mut self, mode: PanelMode) {
        self.search
            .find
            .on_event(&crate::ui::find::FindEvent::Close, 0);
        self.ranking = Ranking::default();
        if let PanelMode::Zen(list) = mode {
            self.ranking.zen_key = self.zen_key();
            self.ranking.zen = self.zen_source(list).map(Arc::new);
        }
        self.command_panel.open(mode);
    }

    fn dismiss_command_panel(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.command_panel.take_edit_id() {
            ctx.memory_mut(|mem| mem.surrender_focus(id));
        }
        self.command_panel.close();
    }
}

fn command_gates(app: &crate::ui::ReviewApp) -> CommandGates {
    let session = if app.session.is_some() {
        SessionGate::Open
    } else {
        SessionGate::Closed
    };
    let wrap = if app.line_wrap == crate::ui::text_view::LineWrap::Wrap {
        crate::ui::command_panel::WrapGate::Wrap
    } else {
        crate::ui::command_panel::WrapGate::Scroll
    };
    CommandGates {
        session,
        nav: app.nav_mode,
        zen_hud: app.preferences.zen_hud(),
        fullscreen: app.fullscreen,
        wrap,
        tabs: tab_gate(app.tabs.tabs().len(), app.tabs.active_index()),
    }
}

use crate::ui::command_panel::{LIST_CAP, filter_text, rank_label};
use crate::ui::worker::Worker;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn catalog(tree: &TreeNode, cancel: &AtomicBool) -> Arc<[String]> {
    let mut stack = vec![tree];
    let mut paths = Vec::new();
    while let Some(node) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if !node.is_dir && !node.rel.is_empty() {
            paths.push(node.rel.clone());
        }
        stack.extend(node.children.iter().rev());
    }
    paths.into()
}

#[derive(Clone)]
struct Input {
    paths: Arc<[String]>,
    changes: Arc<[crate::git::ChangedFile]>,
    recent: Vec<String>,
    query: String,
    mode: PanelMode,
}

impl Input {
    fn same_source(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.paths, &other.paths)
            && Arc::ptr_eq(&self.changes, &other.changes)
            && self.recent == other.recent
            && self.mode == other.mode
    }

    fn rank(&self, cancel: &AtomicBool) -> Results {
        let mut changed = std::collections::HashMap::new();
        for file in self.changes.iter() {
            if cancel.load(Ordering::Relaxed) {
                return Results::default();
            }
            changed.insert(file.path.as_str(), file.status.as_str());
        }
        let mut seen = HashSet::new();
        let files = self
            .recent
            .iter()
            .filter(|p| changed.get(p.as_str()) != Some(&"D"))
            .chain(self.paths.iter());
        let diffs = self.changes.iter().map(|file| &file.path);
        let mut best = std::collections::BinaryHeap::new();
        let filter = filter_text(&self.query);
        let mut result = Results::default();
        let paths: Box<dyn Iterator<Item = &String> + '_> = if self.mode == PanelMode::Diffs {
            Box::new(diffs)
        } else {
            Box::new(files)
        };
        for (i, path) in paths.enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Results::default();
            }
            if self.mode == PanelMode::Files && !seen.insert(path) {
                continue;
            }
            let score = if filter.is_empty() {
                0
            } else if let Some(score) = rank_label(path, filter) {
                score
            } else {
                continue;
            };
            result.total += 1;
            best.push((score, i, path));
            if best.len() > LIST_CAP {
                best.pop();
            }
        }
        for (_, i, path) in best.into_sorted_vec() {
            if self.mode == PanelMode::Diffs {
                result.diffs.push(self.changes[i].clone());
            } else {
                result.files.push((
                    path.clone(),
                    if changed.contains_key(path.as_str()) {
                        FileMark::Changed
                    } else {
                        FileMark::Plain
                    },
                ));
            }
        }
        result
    }
}

#[derive(Default)]
struct Results {
    zen: Vec<crate::ui::command_panel::ZenRow>,
    files: Vec<(String, FileMark)>,
    diffs: Vec<crate::git::ChangedFile>,
    total: usize,
}

#[derive(Default)]
pub(in crate::ui) struct Ranking {
    zen: Option<Arc<Source>>,
    zen_key: Option<(u64, crate::ui::command_panel::ZenList, u64)>,
    started: Option<std::time::Instant>,
    generation: u64,
    input: Option<Input>,
    worker: Option<Worker<(u64, Results)>>,
    results: Results,
    due: Option<std::time::Instant>,
}

impl Ranking {
    pub(super) fn poll(&mut self) -> Result<(), std::sync::mpsc::TryRecvError> {
        if let Some(result) = Worker::poll(&mut self.worker) {
            self.started = None;
            self.results = Results::default();
            let (generation, results) = result?;
            if generation == self.generation {
                self.results = results;
            }
        }
        Ok(())
    }

    fn update(
        &mut self,
        ctx: &egui::Context,
        input: Input,
        queued: &mut Option<crate::ui::command_panel::TabPlacement>,
    ) -> std::io::Result<()> {
        let previous = self.input.as_ref().filter(|old| old.same_source(&input));
        if previous.is_none_or(|old| old.query != input.query) {
            // Keep the last complete list and its progress timer across edits only.
            if previous.is_none() {
                if self.input.is_some() {
                    *queued = None;
                }
                self.results = Results::default();
                self.started = None;
            }
            if self.started.is_none() {
                self.started = Some(std::time::Instant::now());
                ctx.request_repaint_after(super::PROGRESS_SHOW_DELAY);
            }
            self.worker = None;
            self.generation = self.generation.saturating_add(1);
            self.due = Some(
                std::time::Instant::now()
                    + std::time::Duration::from_millis(if input.query.is_empty() { 0 } else { 60 }),
            );
            self.input = Some(input.clone());
        }
        if let Some(due) = self.due {
            let remaining = due.saturating_duration_since(std::time::Instant::now());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return Ok(());
            }
            self.due = None;
            let generation = self.generation;
            let source = self.zen.clone();
            self.worker = Some(Worker::start(
                "reviewable-panel",
                ctx.clone(),
                move |cancel| {
                    let results = if let Some(source) = source {
                        let (zen, total) = source.search(&input.query, cancel);
                        Results {
                            zen,
                            total,
                            ..Results::default()
                        }
                    } else {
                        input.rank(cancel)
                    };
                    (generation, results)
                },
            )?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod ranking_tests {
    use super::*;
    #[test]
    fn edits_preserve_rows_and_progress_until_the_source_changes() {
        let ctx = egui::Context::default();
        let mut input = Input {
            paths: vec!["main.rs".to_owned()].into(),
            changes: Arc::default(),
            recent: vec![],
            query: String::new(),
            mode: PanelMode::Files,
        };
        let mut ranking = Ranking {
            input: Some(input.clone()),
            results: input.rank(&AtomicBool::new(false)),
            ..Ranking::default()
        };
        let mut queued = None;
        input.query = "m".into();
        ranking.update(&ctx, input.clone(), &mut queued).unwrap();
        let started = ranking.started.unwrap();
        input.query = "ma".into();
        ranking.update(&ctx, input.clone(), &mut queued).unwrap();
        assert_eq!(ranking.started, Some(started));
        assert_eq!(ranking.results.files[0].0, "main.rs");
        queued = Some(crate::ui::command_panel::TabPlacement::Current);
        input.paths = vec!["math.rs".to_owned()].into();
        ranking.update(&ctx, input, &mut queued).unwrap();
        assert_eq!(ranking.results.files, []);
        assert!(queued.is_none());
    }

    #[test]
    #[ignore = "manual performance baseline"]
    fn perf_palette_50k() {
        let input = Input {
            paths: (0..50_000)
                .map(|i| format!("src/module_{i}/widget.rs"))
                .collect(),
            changes: Arc::default(),
            recent: vec![],
            query: "widget".into(),
            mode: PanelMode::Files,
        };
        let cancel = AtomicBool::new(false);
        crate::test_support::measure(
            "palette_50k",
            || input.rank(&cancel),
            |result| {
                assert_eq!(result.total, 50_000);
                assert_eq!(result.files.len(), LIST_CAP);
            },
        );
    }

    #[test]
    fn ranking_caps_rows_preserves_recent_order_and_ignores_cancelled_work() {
        let input = Input {
            paths: (0..100).map(|i| format!("{i}.rs")).collect(),
            changes: Arc::default(),
            recent: vec!["99.rs".into()],
            query: String::new(),
            mode: PanelMode::Files,
        };
        let rows = input.rank(&AtomicBool::new(false));
        assert_eq!(rows.files[0].0, "99.rs");
        assert_eq!(rows.total, 100);
        assert_eq!(rows.files.len(), LIST_CAP);
        assert_eq!(input.rank(&AtomicBool::new(true)).total, 0);
    }
}

fn consume_palette_shortcut(input: &mut egui::InputState) -> Option<PanelMode> {
    let mut found = None;
    input.events.retain(|event| {
        let egui::Event::Key {
            key: egui::Key::P,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = event
        else {
            return true;
        };
        if modifiers.alt || found.is_some() {
            return true;
        }
        let command = modifiers.command || modifiers.ctrl || modifiers.mac_cmd;
        if !command {
            return true;
        }
        found = Some(if modifiers.shift {
            PanelMode::Commands
        } else {
            PanelMode::Files
        });
        false
    });
    found
}

#[cfg(test)]
mod tests {
    use crate::ui::ReviewApp;
    use crate::ui::command_panel::PanelMode;

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn release(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn run_frame(ctx: &egui::Context, app: &mut ReviewApp, events: Vec<egui::Event>, time: f64) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 700.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn opening_the_panel_keeps_command_enter_out_of_the_inline_draft() {
        use crate::diff::SourceSide;
        use crate::shell::{Delivery, InlineDraft};
        use crate::ui::inline_annotations::{self, RangeStatus};

        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let mut draft = InlineDraft::from_lines("f", 1, 1, SourceSide::After);
        draft.delivery = Delivery::Ready;
        draft.body = "Unfinished".into();
        let mut focus = true;
        let mut submitted = false;
        let command = egui::Modifiers::COMMAND;
        for events in [
            vec![],
            vec![key(egui::Key::P, command), key(egui::Key::Enter, command)],
        ] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                app.take_command_panel_shortcut(ui.ctx());
                submitted |= inline_annotations::composer(
                    ui,
                    &mut draft,
                    &mut focus,
                    &mut None,
                    RangeStatus::Inline,
                    crate::ui::inline_annotations::Posting::PendingOrImmediate,
                    &[],
                )
                .is_some();
            });
            output.textures_delta.clear();
        }
        assert!(app.command_panel.is_open());
        assert!(!submitted, "the draft took the panel's new-tab shortcut");
    }

    #[test]
    fn zen_pr_number_stays_in_pull_search_and_a_filter_change_dismisses_results() {
        use crate::ui::command_panel::{ZenList, ZenTarget};
        use crate::ui::{Cmd, NavMode, fixtures, pulls};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = ReviewApp::new(None);
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::PullRequest(159),
            crate::ui::tabs::TabTarget::Current,
        ));
        app.pulls = pulls::State::list_sample();
        app.nav_mode = NavMode::Zen;
        run_frame(
            &ctx,
            &mut app,
            vec![
                key(egui::Key::Slash, egui::Modifiers::NONE),
                egui::Event::Text("/".into()),
            ],
            0.1,
        );
        run_frame(&ctx, &mut app, vec![egui::Event::Text("#158".into())], 0.2);
        assert_eq!(
            app.command_panel.effective_mode(),
            PanelMode::Zen(ZenList::Pulls)
        );
        let source = app.ranking.zen.as_ref().unwrap();
        let (rows, total) = source.search(
            app.command_panel.query(),
            &std::sync::atomic::AtomicBool::new(false),
        );
        assert_eq!(total, 1);
        assert_eq!(rows[0].target, ZenTarget::Pull(158));
        app.pulls.set_filter("#160".into());
        run_frame(&ctx, &mut app, vec![], 0.3);
        assert!(!app.command_panel.is_open());
    }

    #[test]
    fn command_panel_keeps_focus_over_pr_find() {
        use crate::ui::{Cmd, fixtures, pulls};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = ReviewApp::new(None);
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::PullRequest(248),
            crate::ui::tabs::TabTarget::Current,
        ));
        app.pulls = pulls::State::sample();
        app.pulls
            .handle(pulls::Event::File(0), &ctx, std::path::Path::new("."));
        run_frame(&ctx, &mut app, vec![], 0.1);
        assert!(app.pulls.review_document().is_some());
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::P, egui::Modifiers::COMMAND)],
            0.2,
        );
        run_frame(&ctx, &mut app, vec![release(egui::Key::P)], 0.3);
        let panel = ctx.memory(egui::Memory::focused).expect("command field");
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::F, egui::Modifiers::CTRL)],
            0.4,
        );
        assert_eq!(ctx.memory(egui::Memory::focused), Some(panel));
    }

    #[test]
    fn ctrl_p_toggles_files_and_shift_opens_commands() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::P, egui::Modifiers::COMMAND)],
            0.1,
        );
        assert!(app.command_panel.is_open(), "Ctrl+P opens the panel");
        assert_eq!(app.command_panel.mode(), PanelMode::Files);
        run_frame(&ctx, &mut app, vec![release(egui::Key::P)], 0.15);

        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            0.2,
        );
        assert!(!app.command_panel.is_open(), "Escape closes the panel");

        let command = egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT);
        run_frame(&ctx, &mut app, vec![key(egui::Key::P, command)], 0.3);
        assert!(app.command_panel.is_open(), "Ctrl+Shift+P opens the panel");
        assert_eq!(app.command_panel.mode(), PanelMode::Commands);
        run_frame(&ctx, &mut app, vec![release(egui::Key::P)], 0.35);

        run_frame(&ctx, &mut app, vec![key(egui::Key::P, command)], 0.4);
        assert!(
            !app.command_panel.is_open(),
            "the same shortcut closes the command list"
        );
    }

    #[test]
    fn cli_command_opens_in_a_new_tab_with_modified_enter() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let command = egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT);
        run_frame(&ctx, &mut app, vec![key(egui::Key::P, command)], 0.1);
        run_frame(&ctx, &mut app, vec![release(egui::Key::P)], 0.2);
        run_frame(&ctx, &mut app, vec![egui::Event::Text("revw".into())], 0.3);
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::Enter, egui::Modifiers::COMMAND)],
            0.4,
        );
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.tabs.active().view.address, "reviewable://shell-command");
        assert_eq!(
            crate::shell::tab_label(&app.tabs.active().view),
            "Shell command (revw)"
        );
        assert!(!app.tabs.can_back());
    }

    #[test]
    fn github_command_opens_in_a_new_tab_with_modified_enter() {
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let command = egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT);
        run_frame(&ctx, &mut app, vec![key(egui::Key::P, command)], 0.1);
        run_frame(&ctx, &mut app, vec![release(egui::Key::P)], 0.2);
        run_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Text("github".into())],
            0.3,
        );
        run_frame(
            &ctx,
            &mut app,
            vec![key(egui::Key::Enter, egui::Modifiers::COMMAND)],
            0.4,
        );
        assert_eq!(
            app.internal_page(),
            Some(crate::shell::InternalPage::GitHub)
        );
        assert_eq!(app.tabs.tabs().len(), 2);
        assert!(!app.tabs.can_back());
    }

    #[test]
    fn tab_menu_preserves_review_history_and_ignores_closed_targets() {
        use crate::shell::{InternalPage, ViewKind};
        use crate::ui::{Cmd, tab_bar::TabAction};
        let mut app = ReviewApp::new(None);
        set_tabs(&mut app, &["a.rs", "view.rs", "b.rs"], 1);
        let mut review = crate::ui::pulls::State::sample();
        review.handle(
            crate::ui::pulls::Event::Browse(
                crate::shell::PullFile {
                    path: "view.rs".into(),
                    line: 10,
                    span: None,
                },
                false,
            ),
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        app.tabs.active_mut().view = review.snapshot().unwrap();
        let id = app.tabs.active().id;
        let _ = app.tabs.select(0);
        app.apply(Cmd::TabMenu(id, TabAction::OpenPull));
        assert_eq!(app.tabs.active().id, id);
        assert_eq!(app.internal_page(), Some(InternalPage::PullRequest(248)));
        let overview = app.tabs.active().view.pull.as_ref().unwrap();
        assert_eq!(overview.repository, "acme/reviewable");
        assert!(overview.file.is_none());
        app.apply(Cmd::Back);
        assert_eq!(app.tabs.active().view.path, "view.rs");
        app.apply(Cmd::TabMenu(id, TabAction::Duplicate));
        assert_ne!(app.tabs.active().id, id);
        assert!(!app.tabs.can_back());
        assert_eq!(app.tabs.active().view.kind, ViewKind::PullDiff(248));
        app.apply(Cmd::TabMenu(id, TabAction::OpenPullNewTab));
        assert_eq!(app.internal_page(), Some(InternalPage::PullRequest(248)));
        assert_eq!(app.tabs.tabs()[1].view.line, 10);
        assert!(!app.tabs.can_back());
        app.apply(Cmd::TabMenu(id, TabAction::CloseRight));
        assert_eq!(tab_paths(&app), ["a.rs", "view.rs"]);
        let old = app.tabs.tabs()[0].id;
        app.apply(Cmd::TabMenu(id, TabAction::CloseOthers));
        app.apply(Cmd::TabMenu(old, TabAction::Duplicate));
        app.apply(Cmd::TabMenu(id, TabAction::Close));
        assert_eq!(tab_paths(&app), ["view.rs"]);
        assert_eq!(app.selections.len(), 1);
    }

    #[test]
    fn ctrl_p_toggles_the_hud_without_leaving_zen() {
        use crate::settings::ZenHud;
        use crate::ui::NavMode;

        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.nav_mode = NavMode::Zen;
        for (time, expected) in [(1.0, ZenHud::Hidden), (6.0, ZenHud::Shown)] {
            run_frame(
                &ctx,
                &mut app,
                vec![key(egui::Key::P, egui::Modifiers::COMMAND)],
                time,
            );
            run_frame(&ctx, &mut app, vec![release(egui::Key::P)], time + 0.1);
            run_frame(
                &ctx,
                &mut app,
                vec![egui::Event::Text(">hud".into())],
                time + 0.2,
            );
            run_frame(
                &ctx,
                &mut app,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                time + 0.3,
            );
            run_frame(&ctx, &mut app, vec![release(egui::Key::Enter)], time + 0.4);
            assert_eq!(app.preferences.zen_hud(), expected);
            if expected == ZenHud::Shown {
                assert!(
                    app.nav.opacity(app.frame_time) > 0.0,
                    "show wakes the idle HUD"
                );
            }
            assert_eq!(app.nav_mode, NavMode::Zen);
            assert!(!app.command_panel.is_open());
        }
    }

    #[test]
    fn palette_offers_fullscreen_independently_of_zen() {
        use crate::ui::command_panel::CommandId;
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        assert!(listed(&app).contains(&CommandId::EnterFullscreen));
        app.apply_palette(CommandId::EnterFullscreen);
        let full = listed(&app);
        assert!(full.contains(&CommandId::EnterZen));
        assert!(full.contains(&CommandId::ExitFullscreen));
        assert!(!full.contains(&CommandId::EnterFullscreen));
        app.apply_palette(CommandId::ExitFullscreen);
        assert!(!app.is_fullscreen());
    }

    #[test]
    fn palette_close_commands_drop_the_tabs_they_name() {
        use crate::ui::Cmd;
        use crate::ui::command_panel::CommandId;

        let mut app = ReviewApp::new(None);
        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 0);
        assert!(listed(&app).contains(&CommandId::CloseTabsToTheRight));

        app.apply(Cmd::Palette(CommandId::CloseTabsToTheRight));
        assert_eq!(tab_paths(&app), ["a.rs"]);
        assert_eq!(app.selections.len(), 1);
        assert!(
            !listed(&app).contains(&CommandId::CloseTab),
            "the last tab stays, so close commands leave the list"
        );

        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 1);
        app.apply(Cmd::Palette(CommandId::CloseOtherTabs));
        assert_eq!(tab_paths(&app), ["b.rs"]);
        assert_eq!(app.tabs.active_index(), 0);

        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 0);
        app.apply(Cmd::Palette(CommandId::CloseTab));
        assert_eq!(tab_paths(&app), ["b.rs", "c.rs"]);
        assert_eq!(app.tabs.active().view.path, "b.rs");

        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 2);
        assert!(!listed(&app).contains(&CommandId::CloseTabsToTheRight));
        app.apply(Cmd::Palette(CommandId::CloseTab));
        assert_eq!(tab_paths(&app), ["a.rs", "b.rs"]);
        assert_eq!(app.tabs.active().view.path, "b.rs");

        app.apply(Cmd::Palette(CommandId::CloseTab));
        app.apply(Cmd::Palette(CommandId::CloseOtherTabs));
        app.apply(Cmd::Palette(CommandId::CloseTabsToTheRight));
        assert_eq!(tab_paths(&app), ["a.rs"]);
    }

    #[test]
    fn tab_menu_close_survives_pending_load_rollback() {
        let mut app = ReviewApp::new(None);
        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 0);
        hold_rollback(&mut app);
        let id = app.tabs.tabs()[1].id;
        app.apply(crate::ui::Cmd::TabMenu(
            id,
            crate::ui::tab_bar::TabAction::Close,
        ));
        app.rollback_pending_tabs();
        assert_eq!(tab_paths(&app), ["a.rs", "c.rs"]);
        assert_eq!(app.selections.len(), 2);
    }

    #[test]
    fn closing_tabs_sticks_when_an_in_flight_navigation_rolls_back() {
        use crate::ui::Cmd;
        use crate::ui::command_panel::CommandId;

        let mut app = ReviewApp::new(None);
        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 0);
        hold_rollback(&mut app);
        app.apply(Cmd::Palette(CommandId::CloseOtherTabs));
        assert_eq!(tab_paths(&app), ["a.rs"]);
        app.rollback_pending_tabs();
        assert_eq!(tab_paths(&app), ["a.rs"]);
        assert_eq!(app.selections.len(), app.tabs.tabs().len());

        set_tabs(&mut app, &["a.rs", "b.rs", "c.rs"], 2);
        let before_switch = app.tabs.clone();
        let selections = app.selections.clone();
        assert!(app.tabs.select(0).is_some());
        app.pending_tabs_rollback = Some(crate::ui::TabsRollback {
            tabs: before_switch,
            selections,
        });
        app.apply(Cmd::Palette(CommandId::CloseTabsToTheRight));
        assert_eq!(
            tab_paths(&app),
            ["a.rs"],
            "the live strip drops every tab to the right"
        );
        app.rollback_pending_tabs();
        assert_eq!(
            tab_paths(&app),
            ["a.rs", "c.rs"],
            "cancel returns the on-screen tab and leaves the other closed tab closed"
        );
        assert_eq!(app.tabs.active().view.path, "c.rs");
        assert_eq!(app.selections.len(), app.tabs.tabs().len());
    }

    fn hold_rollback(app: &mut ReviewApp) {
        app.pending_tabs_rollback = Some(crate::ui::TabsRollback {
            tabs: app.tabs.clone(),
            selections: app.selections.clone(),
        });
    }

    fn set_tabs(app: &mut ReviewApp, paths: &[&str], active: usize) {
        let mut strip = crate::shell::TabStrip::new(file_view(paths[0]));
        for path in &paths[1..] {
            strip.open_new(file_view(path));
        }
        assert!(strip.select(active).is_some(), "active index {active}");
        app.tabs = strip;
        app.selections = vec![None; paths.len()];
    }

    fn file_view(path: &str) -> crate::shell::ViewSnapshot {
        let mut view = crate::shell::ViewSnapshot::blank();
        view.path = path.to_owned();
        view.kind = crate::shell::ViewKind::File;
        view
    }

    fn tab_paths(app: &ReviewApp) -> Vec<&str> {
        app.tabs
            .tabs()
            .iter()
            .map(|tab| tab.view.path.as_str())
            .collect()
    }

    fn listed(app: &ReviewApp) -> Vec<crate::ui::command_panel::CommandId> {
        crate::ui::command_panel::commands_for(
            super::command_gates(app),
            crate::ui::shortcut::CommandKey::Ctrl,
        )
        .into_iter()
        .map(|command| command.id)
        .collect()
    }
}
