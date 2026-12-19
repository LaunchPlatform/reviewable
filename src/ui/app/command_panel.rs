//! Glue between the command panel and the open repository.
//!
//! File paths come from the worktree already loaded for the Files tab. Diffs
//! come from the comparison already loaded for the Git tab. Neither list touches
//! the disk on the UI thread.

use std::collections::HashSet;

use crate::ui::command_panel::CommandGates;
use crate::ui::command_panel::CommandPanelProps;
use crate::ui::command_panel::FileMark;
use crate::ui::command_panel::NotesGate;
use crate::ui::command_panel::PanelDiff;
use crate::ui::command_panel::PanelFile;
use crate::ui::command_panel::PanelMode;
use crate::ui::command_panel::SessionGate;
use crate::ui::command_panel::TreeCap;
use crate::ui::command_panel::ZenGate;
use crate::ui::command_panel::tab_gate;
use crate::worktree::TreeNode;

use super::Cmd;

impl crate::ui::ReviewApp {
    pub(super) fn take_command_panel_shortcut(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() || self.cli_dialog.is_some() || self.github_dialog.is_some() {
            return;
        }
        let Some(mode) = ctx.input_mut(consume_palette_shortcut) else {
            return;
        };
        if self.command_panel.should_close(mode) {
            self.dismiss_command_panel(ctx);
        } else {
            self.open_command_panel(mode);
        }
    }

    pub(super) fn toggle_command_panel(&mut self, ctx: &egui::Context, mode: PanelMode) {
        if self.command_panel.should_close(mode) {
            self.dismiss_command_panel(ctx);
        } else {
            self.open_command_panel(mode);
        }
    }

    pub(super) fn paint_command_panel(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let mut panel = std::mem::take(&mut self.command_panel);
        if panel.is_open() {
            let query = panel.query().to_owned();
            let mode = panel.mode();
            let selected = panel.selected();
            let focus = panel.focus_request();
            let recent = recent_paths(&self.tabs, self.session.as_ref());
            let files = file_entries(self.session.as_ref());
            let diffs = diff_entries(self.session.as_ref());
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
                recent: &recent,
                session,
                tree,
            };
            super::events::command_panel(ui, &mut panel, &props, cmds);
        }
        self.command_panel = panel;
    }

    fn open_command_panel(&mut self, mode: PanelMode) {
        self.find.on_event(&crate::ui::find::FindEvent::Close, 0);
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
    let zen = if app.is_zen_fullscreen() {
        ZenGate::Fullscreen
    } else if app.nav_mode == crate::ui::NavMode::Zen {
        ZenGate::On
    } else {
        ZenGate::Off
    };
    let notes = if app.note_flags.open {
        NotesGate::Open
    } else {
        NotesGate::Closed
    };
    let wrap = if app.line_wrap == crate::ui::text_view::LineWrap::Wrap {
        crate::ui::command_panel::WrapGate::Wrap
    } else {
        crate::ui::command_panel::WrapGate::Scroll
    };
    CommandGates {
        session,
        zen,
        notes,
        wrap,
        tabs: tab_gate(app.tabs.tabs().len(), app.tabs.active_index()),
    }
}

fn recent_paths<'a>(
    tabs: &'a crate::shell::TabStrip,
    session: Option<&'a crate::ui::Session>,
) -> Vec<&'a str> {
    let deleted = deleted_paths(session);
    let open = tabs.tabs();
    let active = tabs.active_index();
    let mut paths = Vec::new();
    if let Some(tab) = open.get(active)
        && !tab.view.path.is_empty()
        && !deleted.contains(tab.view.path.as_str())
    {
        paths.push(tab.view.path.as_str());
    }
    for (index, tab) in open.iter().enumerate() {
        if index == active || tab.view.path.is_empty() || deleted.contains(tab.view.path.as_str()) {
            continue;
        }
        paths.push(tab.view.path.as_str());
    }
    paths
}

fn deleted_paths(session: Option<&crate::ui::Session>) -> HashSet<&str> {
    let Some(session) = session else {
        return HashSet::new();
    };
    session
        .changes
        .iter()
        .filter(|file| file.status == "D")
        .map(|file| file.path.as_str())
        .collect()
}

fn file_entries(session: Option<&crate::ui::Session>) -> Vec<PanelFile<'_>> {
    let Some(session) = session else {
        return Vec::new();
    };
    let changed: HashSet<&str> = session
        .changes
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    let mut paths = Vec::new();
    collect_paths(&session.tree, &mut paths);
    paths
        .into_iter()
        .map(|path| PanelFile {
            path,
            mark: if changed.contains(path) {
                FileMark::Changed
            } else {
                FileMark::Plain
            },
        })
        .collect()
}

fn collect_paths<'a>(node: &'a TreeNode, out: &mut Vec<&'a str>) {
    if !node.is_dir && !node.rel.is_empty() {
        out.push(node.rel.as_str());
    }
    for child in &node.children {
        collect_paths(child, out);
    }
}

fn diff_entries(session: Option<&crate::ui::Session>) -> Vec<PanelDiff<'_>> {
    let Some(session) = session else {
        return Vec::new();
    };
    session
        .changes
        .iter()
        .map(|file| PanelDiff {
            path: file.path.as_str(),
            status: file.status.as_str(),
            stat: file.stat,
        })
        .collect()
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
