//! Production project controls with fixture projects and review content.
use super::{Story, StoryState, annotations};
use crate::git::{ChangedFile, FileStat};
use crate::settings::ThemeChoice;
use crate::ui::inline_annotations::thread::{green, red};
use crate::ui::kit::accent;
use crate::ui::{DiffMode, NavMode, ai::widgets, document_modes, folder_picker, project_menu};
use egui::{RichText, Ui};
use std::path::{Path, PathBuf};

const GROUP: &str = "Project menu";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: "Document modes",
            name: "Fullscreen exit hint",
            make: || Box::new(ModeButtons(Fixture::new(Surface::Fullscreen))),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: GROUP,
            name: "Review toolbar",
            make: || Box::new(Fixture::new(Surface::Review)),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: GROUP,
            name: "Commands and recent projects",
            make: || Box::new(Fixture::new(Surface::Menu)),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: GROUP,
            name: "Edit menu",
            make: || Box::new(Fixture::new(Surface::Edit)),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: GROUP,
            name: "View menu",
            make: || Box::new(Fixture::new(Surface::View)),
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands", "markdown"],
            group: GROUP,
            name: "Markdown view menu",
            make: || {
                let mut fixture = Fixture::new(Surface::View);
                fixture.markdown = Some(true);
                Box::new(fixture)
            },
        },
        Story {
            folder: "Components/Navigation",
            tags: &["commands"],
            group: GROUP,
            name: "Zen toolbar",
            make: || {
                let mut fixture = Fixture::new(Surface::Review);
                fixture.nav = NavMode::Zen;
                fixture.mode = DiffMode::Split;
                Box::new(fixture)
            },
        },
        Story {
            folder: "Integrations/Workspace",
            tags: &["commands"],
            group: GROUP,
            name: "Open project",
            make: || Box::new(Fixture::new(Surface::Picker)),
        },
    ]
}

#[derive(PartialEq)]
enum Surface {
    Review,
    Menu,
    Edit,
    View,
    Picker,
    Fullscreen,
}

struct Fixture {
    surface: Surface,
    fullscreen_since: Option<f64>,
    ai: Option<Box<super::ai::Example>>,
    project: PathBuf,
    mode: DiffMode,
    markdown: Option<bool>,
    preview: crate::ui::pulls::file_preview::Preview,
    wrap: bool,
    sidebar: bool,
    tool_panels: bool,
    nav: NavMode,
    dir: PathBuf,
    input: folder_picker::Input,
}

const WORK: &str = "/home/ada/workspace";
const CURRENT: &str = "/home/ada/workspace/reviewable";
const PROJECTS: &[(&str, &str)] = &[
    ("/home/ada/workspace/atlas", "main"),
    ("/home/ada/workspace/design-system", "next"),
    ("/home/ada/workspace/gateway", "main"),
    (CURRENT, "master"),
    ("/home/ada/workspace/web", "develop"),
    (
        "/home/ada/code/clients/platform/shared/components/reviewable",
        "experiment",
    ),
];
impl Fixture {
    fn new(surface: Surface) -> Self {
        Self {
            surface,
            fullscreen_since: None,
            ai: None,
            project: CURRENT.into(),
            mode: DiffMode::Unified,
            markdown: None,
            preview: crate::ui::pulls::file_preview::Preview::default(),
            wrap: false,
            sidebar: true,
            tool_panels: true,
            nav: NavMode::Off,
            dir: WORK.into(),
            input: folder_picker::Input {
                selected: Some(PROJECTS[0].0.into()),
                ..Default::default()
            },
        }
    }

    fn picker(&mut self, ui: &Ui) {
        use folder_picker::FolderPickerEvent;
        let places = vec![
            ("Home".into(), PathBuf::from("/home/ada")),
            ("Workspace".into(), WORK.into()),
            ("Code".into(), "/home/ada/code".into()),
            ("Desktop".into(), "/home/ada/Desktop".into()),
        ];
        let repositories = PROJECTS
            .iter()
            .map(|&(path, branch)| (PathBuf::from(path), branch.to_owned()))
            .collect();
        let listing = Ok(places
            .iter()
            .map(|(_, path)| path.clone())
            .chain(["/home/ada/workspace/archive".into()])
            .chain(PROJECTS.iter().map(|p| p.0.into()))
            .filter(|p| p.parent() == Some(&self.dir))
            .collect());
        let props = folder_picker::FolderPickerProps {
            folder: Some(folder_picker::FolderPickerFolder {
                current: &self.dir,
                listing: &listing,
                places: &places,
                repositories: &repositories,
            }),
            pending_label: "",
            loading: None,
        };
        let Some(event) = folder_picker::show(ui, &props, &mut self.input) else {
            return;
        };
        match event {
            FolderPickerEvent::Enter(dir) => self.dir = dir,
            FolderPickerEvent::Up => {
                self.dir.pop();
            }
            FolderPickerEvent::Choose => {
                self.ai = None;
                self.project = self
                    .input
                    .selected
                    .take()
                    .unwrap_or_else(|| self.dir.clone());
                self.surface = Surface::Review;
            }
            FolderPickerEvent::Cancel | FolderPickerEvent::Close => self.surface = Surface::Review,
        }
        self.input = folder_picker::Input::default();
    }
}

fn code(ui: &mut Ui, side: Side) {
    ui.spacing_mut().item_spacing.y = 1.;
    ui.label(
        RichText::new("@@ -41,3 +41,8 @@   impl TreeCache")
            .monospace()
            .color(accent(ui)),
    );
    for (n, line) in annotations::SOURCE {
        if n == 42 && !matches!(side, Side::New) {
            annotations::code_line(ui, n, "    parse(id)", Some(red(ui)));
        }
        if matches!(side, Side::Old) && (42..=47).contains(&n) {
            continue;
        }
        let number = if matches!(side, Side::Old) && n == 48 {
            43
        } else {
            n
        };
        annotations::code_line(ui, number, line, (42..=47).contains(&n).then(|| green(ui)));
    }
}

#[derive(Clone, Copy)]
enum Side {
    Unified,
    Old,
    New,
}

impl StoryState for Fixture {
    fn logic(&mut self, ctx: &egui::Context) {
        if self.markdown.is_some() {
            use crate::ui::pulls::file_preview::Preview;
            self.preview
                .sample_diff(ctx, Preview::SAMPLE_BEFORE, Preview::SAMPLE_AFTER);
        }
    }
    fn ui(&mut self, ui: &mut Ui) {
        use egui::ThemePreference;
        use project_menu::{Menu, View};
        self.fullscreen_key(ui);
        if self.surface == Surface::Fullscreen {
            self.destination(ui);
            return;
        }
        let theme = match ui.ctx().options(|o| o.theme_preference) {
            ThemePreference::System => ThemeChoice::System,
            ThemePreference::Light => ThemeChoice::Light,
            ThemePreference::Dark => ThemeChoice::Dark,
        };
        let recent =
            [PROJECTS[0], PROJECTS[1], PROJECTS[5], PROJECTS[3]].map(|p| PathBuf::from(p.0));
        let props = project_menu::Header {
            root: Some(&self.project),
            branch: PROJECTS
                .iter()
                .find(|p| Path::new(p.0) == self.project)
                .map(|p| p.1),
            recent: &recent,
            theme,
            document: self.ai.is_none().then_some(project_menu::Document {
                mode: Some(self.mode),
                preview: self.markdown.map(|active| {
                    if !active {
                        project_menu::MarkdownView::Source
                    } else if self.preview.linked {
                        project_menu::MarkdownView::Linked
                    } else {
                        project_menu::MarkdownView::Rendered
                    }
                }),
                compose: self.nav == NavMode::Zen,
                selection: self.markdown != Some(true),
                matches: false,
            }),
            wrap: self.wrap,
            sidebar: self.sidebar,
            tool_panels: Some(self.tool_panels),
            review: false,
            nav: self.nav,
        };

        let initial = match self.surface {
            Surface::Menu => Some(Menu::Project),
            Surface::Edit => Some(Menu::Edit),
            Surface::View => Some(Menu::View),
            _ => None,
        };
        if initial.is_some() {
            self.surface = Surface::Review;
        }
        match project_menu::show(ui, &props, initial) {
            Some(project_menu::Event::View(view)) => match view {
                View::Layout(mode) => {
                    self.mode = mode;
                    self.markdown = self.markdown.map(|_| false);
                    self.preview.linked = false;
                }
                View::Linked => {
                    self.mode = DiffMode::Unified;
                    self.markdown = Some(true);
                    self.preview.linked = true;
                }
                View::Preview => {
                    self.preview.linked = false;
                    self.markdown = self.markdown.map(|_| true);
                }
                View::Wrap => self.wrap = !self.wrap,
                View::Sidebar => self.sidebar = !self.sidebar,
                View::ToolPanels => self.tool_panels = !self.tool_panels,
            },
            Some(project_menu::Event::Fullscreen) => self.surface = Surface::Fullscreen,
            Some(project_menu::Event::Zen) => self.toggle_zen(),
            Some(project_menu::Event::Page(crate::shell::InternalPage::AiModels, _)) => {
                self.ai = Some(Box::default());
            }
            Some(project_menu::Event::Browse) => self.surface = Surface::Picker,
            Some(project_menu::Event::Recent(root)) => {
                self.ai = None;
                self.project = root;
            }
            Some(project_menu::Event::Theme(choice)) => ui.ctx().set_theme(match choice {
                ThemeChoice::System => ThemePreference::System,
                ThemeChoice::Light => ThemePreference::Light,
                ThemeChoice::Dark => ThemePreference::Dark,
            }),
            _ => {}
        }
        self.destination(ui);
        if self.surface == Surface::Picker {
            self.picker(ui);
        }
    }
}

struct ModeButtons(Fixture);

impl StoryState for ModeButtons {
    fn ui(&mut self, ui: &mut Ui) {
        self.0.fullscreen_key(ui);
        self.0.buttons(ui);
    }
}

impl Fixture {
    fn toggle_zen(&mut self) {
        self.nav = if self.nav == NavMode::Zen {
            NavMode::Off
        } else {
            NavMode::Zen
        };
    }

    fn fullscreen_key(&mut self, ui: &Ui) {
        if !ui.ctx().egui_wants_keyboard_input()
            && project_menu::take_key(ui.ctx(), egui::Modifiers::NONE, egui::Key::F)
        {
            self.handle_mode(Some(&document_modes::Event::Fullscreen));
        }
    }

    fn modes(&mut self, ui: &Ui) -> document_modes::Props<'static> {
        if self.surface == Surface::Fullscreen {
            self.fullscreen_since
                .get_or_insert_with(|| ui.input(|i| i.time));
        } else {
            self.fullscreen_since = None;
        }
        document_modes::Props {
            nav: self.nav,
            fullscreen_since: self.fullscreen_since,
            has_repository: true,
            preview: None,
        }
    }

    fn handle_mode(&mut self, event: Option<&document_modes::Event>) {
        match event {
            Some(document_modes::Event::Zen) => self.toggle_zen(),
            Some(document_modes::Event::Fullscreen) => {
                self.surface = if self.surface == Surface::Fullscreen {
                    Surface::Review
                } else {
                    Surface::Fullscreen
                };
            }
            _ => {}
        }
    }

    fn buttons(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let event = document_modes::show(ui, &self.modes(ui));
                self.handle_mode(event.as_ref());
            });
        });
    }

    fn destination(&mut self, ui: &mut Ui) {
        use crate::ui::tab_bar::{TabBarEvent, TabBarLabels};
        let view = if self.ai.is_some() {
            crate::shell::InternalPage::AiModels.snapshot()
        } else {
            let path = if self.markdown.is_some() {
                "docs/review.md"
            } else {
                "src/cache.rs"
            };
            crate::ui::fixtures::view(path, crate::shell::ViewKind::Diff, 0, "")
        };
        let strip = crate::shell::TabStrip::new(view);
        let labels = TabBarLabels::of(&strip);
        if let Some(TabBarEvent::Mode(event)) =
            crate::ui::tab_bar::show(ui, &labels.props(&strip), &self.modes(ui))
        {
            self.handle_mode(Some(&event));
        }
        if let Some(ai) = &mut self.ai {
            ai.ui(ui);
        } else {
            self.document(ui);
        }
    }

    fn document(&mut self, ui: &mut Ui) {
        ui.scope(|ui| {
            widgets::style(ui);
            let mut change = ChangedFile {
                path: if self.markdown.is_some() {
                    "docs/review.md"
                } else {
                    "src/cache.rs"
                }
                .into(),
                status: "M".into(),
                old_path: None,
                hunk_count: 1,
                stat: FileStat::Lines {
                    added: 6,
                    removed: 1,
                },
            };
            if self.markdown.is_none() {
                change.status = "R".into();
                change.old_path = Some("src/legacy/cache.rs".into());
            }
            let props = widgets::Title {
                path: &change.path,
                notice: "",
                change: Some(&change),
            };
            let mut controls = crate::ui::tab_bar::HistoryControls::default();
            widgets::document_toolbar(
                ui,
                &props,
                &mut controls,
                Some(&mut self.mode),
                self.markdown
                    .as_mut()
                    .map(|v| (v, &mut self.preview.linked)),
            );
        });
        ui.separator();
        self.content(ui);
    }

    fn content(&mut self, ui: &mut Ui) {
        if self.markdown == Some(true) {
            self.preview.show(ui, self.preview.layout(), None);
        } else if self.markdown.is_some() {
            self.preview.sample_source(ui, self.mode);
        } else if self.mode == DiffMode::Split {
            ui.columns(2, |cols| {
                code(&mut cols[0], Side::Old);
                code(&mut cols[1], Side::New);
            });
        } else {
            code(ui, Side::Unified);
        }
    }
}

#[test]
fn review_toolbar_starts_with_project_and_keeps_the_repository_name() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut fixture = Fixture::new(Surface::Review);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| fixture.ui(ui));
    out.textures_delta.clear();
    let mut labels = out.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Text(text) => Some(text.galley.text()),
        _ => None,
    });
    assert_eq!(labels.next(), Some("Project"));
    assert_eq!(labels.next(), Some("Edit"));
    assert_eq!(labels.next(), Some("View"));
    assert!(labels.any(|label| label.ends_with("reviewable")));
}

#[test]
fn fullscreen_story_keeps_settings_and_the_selected_markdown_view() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut fixture = Fixture::new(Surface::Fullscreen);
    for (active, expected) in [
        (true, "Review checklist"),
        (false, "# Review checklist"),
        (false, "Add model"),
    ] {
        fixture.markdown = Some(active);
        let start = std::time::Instant::now();
        loop {
            fixture.logic(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| fixture.ui(ui));
            out.textures_delta.clear();
            if out.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Text(text) if active => text.galley.text().trim() == expected,
                egui::Shape::Text(text) => text.galley.text().contains(expected),
                _ => false,
            }) {
                break;
            }
            assert!(start.elapsed().as_secs() < 10, "missing {expected}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !active {
            fixture.ai = Some(Box::default());
        }
    }
}

#[test]
fn fullscreen_story_leaves_f_to_focused_inputs() {
    let ctx = egui::Context::default();
    let mut fixture = Fixture::new(Surface::Fullscreen);
    let mut text = String::new();
    for events in [
        vec![],
        vec![
            egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("f".into()),
        ],
    ] {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.text_edit_singleline(&mut text).request_focus();
                fixture.ui(ui);
            },
        )
        .drop_without_applying_deltas();
    }
    assert_eq!(text, "f");
    assert!(fixture.surface == Surface::Fullscreen);
}

#[test]
fn fullscreen_hint_story_accepts_the_advertised_shortcut() {
    let ctx = egui::Context::default();
    let mut story = ModeButtons(Fixture::new(Surface::Fullscreen));
    ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| story.ui(ui),
    )
    .drop_without_applying_deltas();
    assert!(story.0.surface == Surface::Review);
}
