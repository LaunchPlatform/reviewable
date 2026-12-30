//! Command panel stories. The lists are fixed. Nothing reads a repository.

use super::Story;
use super::StoryState;
use crate::git::FileStat;
use crate::settings::ZenHud;
use crate::ui::command_panel::CommandGates;
use crate::ui::command_panel::CommandId;
use crate::ui::command_panel::CommandPanelEvent;
use crate::ui::command_panel::CommandPanelProps;
use crate::ui::command_panel::CommandPanelReport;
use crate::ui::command_panel::CommandPanelState;
use crate::ui::command_panel::FileMark;
use crate::ui::command_panel::PanelChoice;
use crate::ui::command_panel::PanelDiff;
use crate::ui::command_panel::PanelFile;
use crate::ui::command_panel::PanelMode;
use crate::ui::command_panel::SessionGate;
use crate::ui::command_panel::TabGate;
use crate::ui::command_panel::TreeCap;
use crate::ui::command_panel::WrapGate;
use crate::ui::command_panel::commands_for;
use crate::ui::command_panel::show_in;
use crate::ui::command_panel::{ZenList, ZenRow, ZenTarget};
use crate::ui::shortcut::CommandKey;
use crate::ui::{Fullscreen, NavMode};

const GROUP: &str = "Command panel";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Zen branch search",
            make: || {
                Box::new(Fixture {
                    mode: PanelMode::Zen(ZenList::Branches),
                    ..Fixture::files()
                })
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Files",
            make: || Box::new(Fixture::files()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Diffs",
            make: || Box::new(Fixture::diffs()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard"],
            group: GROUP,
            name: "Commands",
            make: || Box::new(Fixture::commands()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands", "zen", "visibility"],
            group: GROUP,
            name: "Zen mode HUD",
            make: || {
                Box::new(Fixture {
                    seed: "hud".to_owned(),
                    ..Fixture::commands()
                })
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands", "fullscreen"],
            group: GROUP,
            name: "Fullscreen without Zen",
            make: || {
                Box::new(Fixture {
                    seed: "fullscreen".to_owned(),
                    ..Fixture::commands()
                })
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard", "empty"],
            group: GROUP,
            name: "No workspace",
            make: || Box::new(Fixture::closed()),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["search", "keyboard", "empty"],
            group: GROUP,
            name: "No matches",
            make: || Box::new(Fixture::no_matches()),
        },
    ]
}

struct Fixture {
    state: CommandPanelState,
    mode: PanelMode,
    seed: String,
    zen_hud: ZenHud,
    session: SessionGate,
    tabs: TabGate,
    files: Vec<(&'static str, FileMark)>,
    diffs: Vec<DiffRow>,
    last: String,
}

struct DiffRow {
    path: &'static str,
    status: &'static str,
    stat: FileStat,
}

impl Fixture {
    fn files() -> Self {
        Self {
            state: CommandPanelState::default(),
            mode: PanelMode::Files,
            seed: String::new(),
            zen_hud: ZenHud::Shown,
            session: SessionGate::Open,
            tabs: TabGate::Lone,
            files: vec![
                ("README.md", FileMark::Plain),
                ("src/main.rs", FileMark::Changed),
                ("src/ui/app/mod.rs", FileMark::Plain),
            ],
            diffs: sample_diffs(),
            last: "none".to_owned(),
        }
    }

    fn diffs() -> Self {
        let mut fixture = Self::files();
        fixture.mode = PanelMode::Diffs;
        fixture
    }

    fn commands() -> Self {
        let mut fixture = Self::files();
        fixture.mode = PanelMode::Commands;
        fixture.tabs = TabGate::Right;
        fixture
    }

    fn closed() -> Self {
        let mut fixture = Self::files();
        fixture.session = SessionGate::Closed;
        fixture.files.clear();
        fixture.diffs.clear();
        fixture
    }

    fn no_matches() -> Self {
        Self {
            seed: "zzzz-no-such-file".to_owned(),
            ..Self::files()
        }
    }

    fn ensure_open(&mut self) {
        if self.state.is_open() {
            return;
        }
        self.state.open(self.mode);
        if !self.seed.is_empty() {
            self.state.on_report(&CommandPanelReport {
                events: vec![CommandPanelEvent::Query(self.seed.clone())],
                ..CommandPanelReport::default()
            });
        }
    }
}

fn sample_diffs() -> Vec<DiffRow> {
    vec![
        DiffRow {
            path: "src/main.rs",
            status: "M",
            stat: FileStat::Lines {
                added: 12,
                removed: 3,
            },
        },
        DiffRow {
            path: "old/removed.rs",
            status: "D",
            stat: FileStat::Lines {
                added: 0,
                removed: 40,
            },
        },
    ]
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.ensure_open();
        let query = self.state.query().to_owned();
        let files: Vec<PanelFile<'_>> = self
            .files
            .iter()
            .map(|(path, mark)| PanelFile { path, mark: *mark })
            .collect();
        let diffs: Vec<PanelDiff<'_>> = self
            .diffs
            .iter()
            .map(|diff| PanelDiff {
                path: diff.path,
                status: diff.status,
                stat: diff.stat,
            })
            .collect();
        let gates = CommandGates {
            session: self.session,
            nav: NavMode::Off,
            zen_hud: self.zen_hud,
            fullscreen: Fullscreen::Off,
            wrap: WrapGate::Scroll,
            tabs: self.tabs,
        };
        let commands = commands_for(gates, CommandKey::current(ui.ctx()));
        let zen: Vec<_> = [
            "main",
            "fix/navigation",
            "feature/search",
            "feature/shortcuts",
        ]
        .into_iter()
        .filter(|name| name.contains(&query.to_lowercase()))
        .map(|name| ZenRow {
            label: name.into(),
            target: ZenTarget::Branch(name.into()),
        })
        .collect();
        let props = CommandPanelProps {
            zen: &zen,
            ranked_total: None,
            pending: None,
            queued: None,
            mode: self.state.mode(),
            query: &query,
            selected: self.state.selected(),
            focus: self.state.focus_request(),
            files: &files,
            diffs: &diffs,
            commands: &commands,
            recent: &[],
            session: self.session,
            tree: TreeCap::Full,
        };
        let report = show_in(ui, &props, ui.available_rect_before_wrap());
        if let Some(event) = report.events.last() {
            if let CommandPanelEvent::Accept(PanelChoice::Command(CommandId::SetZenHud(hud), _)) =
                event
            {
                self.zen_hud = *hud;
            }
            self.last = format!("{event:?}");
        }
        self.state.on_report(&report);
        ui.add_space(280.0);
        ui.label(format!("Last event: {}", self.last));
    }
}
