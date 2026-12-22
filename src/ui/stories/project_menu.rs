//! Design studies only. All paths, projects and review content are local fixtures.
use super::{Story, StoryState, annotations};
use crate::ui::review::thread::{Readiness, accent, green, icon_label, primary, red};
use crate::ui::shortcut::CommandKey;
use crate::ui::{DiffMode, kit};
use egui::{
    Align, Button, Color32, Frame, Key, Layout, Rect, RichText, Sense, Ui, UiBuilder, vec2,
};

const GROUP: &str = "Project menu";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Review toolbar",
            make: || Box::new(Fixture::new(Surface::Review)),
        },
        Story {
            group: GROUP,
            name: "Commands and recent projects",
            make: || Box::new(Fixture::new(Surface::Menu)),
        },
        Story {
            group: GROUP,
            name: "Zen toolbar",
            make: || {
                let mut fixture = Fixture::new(Surface::Review);
                fixture.zen = true;
                fixture.split = true;
                Box::new(fixture)
            },
        },
        Story {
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
    Picker,
}

struct Fixture {
    surface: Surface,
    project: &'static str,
    split: bool,
    zen: bool,
    directory: &'static str,
    selected: Option<&'static str>,
    filter: String,
}

const WORK: &str = "/home/ada/workspace";
const CURRENT: &str = "/home/ada/workspace/reviewable";
const PROJECTS: &[(&str, &str)] = &[
    ("/home/ada/workspace/atlas", "main"),
    ("/home/ada/workspace/design-system", "next"),
    ("/home/ada/workspace/gateway", "main"),
    (CURRENT, "master"),
    ("/home/ada/workspace/web", "develop"),
    ("/home/ada/code/reviewable", "experiment"),
];
const PLACES: &[(&str, &str, &str)] = &[
    ("house", "Home", "/home/ada"),
    ("folder", "Workspace", WORK),
    ("code", "Code", "/home/ada/code"),
    ("desktop", "Desktop", "/home/ada/Desktop"),
];

fn parts(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn branch(path: &str) -> Option<&'static str> {
    PROJECTS.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

fn control(ui: &mut Ui, icon: &str, label: &str, highlight: Option<Color32>) -> egui::Response {
    let ink = highlight.unwrap_or_else(|| ui.visuals().strong_text_color());
    ui.add(
        Button::new(icon_label(ui, icon, label, ink))
            .frame_when_inactive(highlight.is_some())
            .selected(highlight.is_some()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn right(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), draw);
}

impl Fixture {
    fn new(surface: Surface) -> Self {
        Self {
            surface,
            project: CURRENT,
            split: false,
            zen: false,
            directory: WORK,
            selected: Some(PROJECTS[0].0),
            filter: String::new(),
        }
    }

    fn open(&mut self, project: &'static str) {
        self.project = project;
        self.surface = Surface::Review;
    }

    fn browse(&mut self, directory: &'static str) {
        self.directory = directory;
        self.selected = None;
        self.filter.clear();
    }

    fn header(&mut self, ui: &mut Ui) -> egui::Response {
        let key = CommandKey::current(ui.ctx());
        ui.horizontal_centered(|ui| {
            ui.add_space(6.);
            ui.strong("Reviewable");
            ui.separator();
            let trigger = control(
                ui,
                "caret-down",
                "Project",
                (self.surface == Surface::Menu).then(|| accent(ui)),
            );
            if trigger.clicked() {
                self.surface = if self.surface == Surface::Menu {
                    Surface::Review
                } else {
                    Surface::Menu
                };
            }
            ui.separator();
            ui.label(icon_label(
                ui,
                "git-branch",
                parts(self.project).1,
                accent(ui),
            ))
            .on_hover_text(self.project);
            ui.weak(branch(self.project).unwrap_or_default());
            right(ui, |ui| {
                ui.add_space(6.);
                control(
                    ui,
                    "magnifying-glass",
                    &format!("Go to    {}", key.palette()),
                    None,
                );
            });
            trigger
        })
        .inner
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(6.);
            ui.label(icon_label(
                ui,
                "file-rs",
                "src/cache.rs",
                ui.visuals().strong_text_color(),
            ));
            ui.colored_label(green(ui), "+6");
            ui.colored_label(red(ui), "−1");
            right(ui, |ui| {
                ui.add_space(6.);
                ui.add_enabled_ui(self.zen, |ui| {
                    control(ui, "corners-out", "Full screen", None)
                        .on_disabled_hover_text("Enter Zen mode first")
                        .on_hover_text("Zen full screen  ·  F");
                });
                if control(ui, "frame-corners", "Zen", self.zen.then(|| accent(ui)))
                    .on_hover_text(CommandKey::current(ui.ctx()).zen_toggle())
                    .clicked()
                {
                    self.zen = !self.zen;
                }
                ui.separator();
                ui.selectable_value(&mut self.split, true, DiffMode::Split.button_label(ui));
                ui.selectable_value(&mut self.split, false, DiffMode::Unified.button_label(ui));
            });
        });
    }

    fn menu(&mut self, ui: &mut Ui) {
        let key = CommandKey::current(ui.ctx());
        ui.set_width(280.);
        ui.spacing_mut().item_spacing.y = 2.;
        if command(
            ui,
            "folder-open",
            "Open project…",
            &format!("{}+O", key.name()),
        ) {
            self.surface = Surface::Picker;
        }
        if command(
            ui,
            "arrows-clockwise",
            "Reload project",
            &format!("{}+R", key.name()),
        ) {
            self.surface = Surface::Review;
        }
        ui.separator();
        ui.add_space(5.);
        ui.horizontal(|ui| {
            ui.add_space(8.);
            ui.label(
                RichText::new("RECENT PROJECTS")
                    .size(11.)
                    .strong()
                    .color(ui.visuals().text_color()),
            );
        });
        let current = self.project;
        for &(path, _) in [PROJECTS[0], PROJECTS[1], PROJECTS[5], PROJECTS[3]]
            .iter()
            .filter(|(path, _)| *path != current)
            .take(3)
        {
            let (parent, name) = parts(path);
            let row = ui
                .horizontal(|ui| {
                    ui.set_min_size(vec2(ui.available_width(), 46.));
                    ui.add_space(6.);
                    ui.label(icon_label(ui, "git-branch", "", accent(ui)));
                    ui.vertical(|ui| {
                        ui.strong(name);
                        ui.label(RichText::new(parent).size(12.));
                    });
                })
                .response;
            if clickable(ui, &row) {
                self.open(path);
            }
        }
        ui.separator();
        command(ui, "terminal", "Manage CLI", "");
        command(ui, "gear", "Settings", key.settings());
    }
}

fn clickable(ui: &Ui, row: &egui::Response) -> bool {
    let r = row
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() {
        ui.painter()
            .rect_filled(r.rect, 4, accent(ui).gamma_multiply(0.13));
    }
    r.clicked()
}

fn command(ui: &mut Ui, icon: &str, title: &str, key: &str) -> bool {
    let row = ui
        .horizontal(|ui| {
            ui.set_min_height(32.);
            ui.add_space(6.);
            ui.label(icon_label(
                ui,
                icon,
                title,
                ui.visuals().strong_text_color(),
            ));
            right(ui, |ui| {
                ui.add_space(6.);
                ui.label(RichText::new(key).monospace().size(12.));
            });
        })
        .response;
    clickable(ui, &row)
}

impl Fixture {
    fn picker(&mut self, ui: &mut Ui) {
        ui.set_width(610.);
        ui.horizontal(|ui| {
            ui.heading("Open project");
            right(ui, |ui| {
                if kit::icon_button(ui, "x", "Close (Esc)").clicked() {
                    self.surface = Surface::Review;
                }
            });
        });
        ui.add_space(6.);
        ui.separator();
        ui.allocate_ui_with_layout(vec2(610., 330.), Layout::left_to_right(Align::Min), |ui| {
            ui.vertical(|ui| {
                ui.set_width(134.);
                ui.add_space(10.);
                ui.label(RichText::new("LOCATIONS").size(11.).strong());
                ui.add_space(4.);
                for &(icon, label, path) in PLACES {
                    if control(
                        ui,
                        icon,
                        label,
                        (self.directory == path).then(|| accent(ui)),
                    )
                    .clicked()
                    {
                        self.browse(path);
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_min_height(330.);
                ui.set_width(454.);
                ui.horizontal(|ui| {
                    let dir = self.directory;
                    let home = "/home/ada";
                    ui.add_enabled_ui(dir != home, |ui| {
                        if kit::icon_button(ui, "arrow-up", "Parent folder").clicked() {
                            self.browse(parts(dir).0);
                        }
                    });
                    if ui.selectable_label(false, "ada").clicked() {
                        self.browse(home);
                    }
                    if dir != home {
                        let parent = parts(dir).0;
                        if parent != home {
                            ui.weak("/");
                            if ui.selectable_label(false, parts(parent).1).clicked() {
                                self.browse(parent);
                            }
                        }
                        ui.weak("/");
                        ui.strong(parts(dir).1);
                    }
                });
                ui.add_space(4.);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter folders")
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    self.selected = None;
                }
                ui.add_space(6.);
                self.listing(ui);
            });
        });
        ui.separator();
        ui.add_space(6.);
        ui.horizontal(|ui| {
            if let Some(path) = self.selected {
                ui.label(icon_label(ui, "git-branch", parts(path).1, accent(ui)));
                ui.label("Git repository");
            } else {
                ui.label("Select a repository folder");
            }
            right(ui, |ui| {
                let ready = if self.selected.is_some() {
                    Readiness::Ready
                } else {
                    Readiness::Empty
                };
                if primary(ui, "folder-open", "Open project", ready)
                    && let Some(path) = self.selected
                {
                    self.open(path);
                }
                if ui.button("Cancel").clicked() {
                    self.surface = Surface::Review;
                }
            });
        });
    }

    fn listing(&mut self, ui: &mut Ui) {
        let dir = self.directory;
        let query = self.filter.to_lowercase();
        let folders = PLACES
            .iter()
            .map(|p| p.2)
            .chain(["/home/ada/workspace/archive"])
            .chain(PROJECTS.iter().map(|p| p.0));
        let mut found = false;
        for path in folders {
            let (parent, name) = parts(path);
            if parent != dir || !name.to_lowercase().contains(&query) {
                continue;
            }
            found = true;
            let repo = branch(path);
            let row = ui
                .horizontal(|ui| {
                    ui.set_min_height(34.);
                    ui.add_space(4.);
                    let color = if repo.is_some() {
                        accent(ui)
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.label(icon_label(
                        ui,
                        if repo.is_some() {
                            "folder-simple-star"
                        } else {
                            "folder"
                        },
                        "",
                        color,
                    ));
                    ui.strong(name);
                    right(ui, |ui| {
                        ui.add_space(6.);
                        if let Some(b) = repo {
                            ui.label(icon_label(ui, "git-branch", b, ui.visuals().text_color()));
                        } else {
                            ui.label(icon_label(ui, "caret-right", "", color));
                        }
                    });
                })
                .response;
            if Some(path) == self.selected {
                ui.painter()
                    .rect_filled(row.rect, 4, accent(ui).gamma_multiply(0.18));
                ui.painter()
                    .vline(row.rect.left(), row.rect.y_range(), (3., accent(ui)));
            }
            if clickable(ui, &row) {
                if repo.is_some() {
                    self.selected = Some(path);
                } else {
                    self.browse(path);
                }
            }
        }
        if !found {
            ui.weak(if query.is_empty() {
                "No folders here"
            } else {
                "No matching folders"
            });
        }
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
    fn ui(&mut self, ui: &mut Ui) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.surface = Surface::Review;
        }
        let bounds = ui.available_rect_before_wrap();
        ui.style_mut().interaction.selectable_labels = false;
        ui.spacing_mut().interact_size.y = 26.;
        let bar = Rect::from_min_size(bounds.min, vec2(bounds.width(), 42.));
        let toolbar = bar.translate(vec2(0., 43.));
        let bg = ui.visuals().extreme_bg_color;
        ui.painter().rect_filled(bounds, 6, bg);
        for rect in [bar, toolbar] {
            ui.painter().rect_filled(rect, 3, ui.visuals().panel_fill);
        }
        let mut top = ui.new_child(UiBuilder::new().max_rect(bar));
        if self.surface == Surface::Picker {
            top.disable();
        }
        let trigger = self.header(&mut top);
        let mut tools = ui.new_child(UiBuilder::new().max_rect(toolbar));
        if self.surface == Surface::Picker {
            tools.disable();
        }
        self.toolbar(&mut tools);
        let mut body = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
            toolbar.left_bottom() + vec2(12., 12.),
            bounds.max - vec2(12., 0.),
        )));
        if self.split {
            body.columns(2, |cols| {
                code(&mut cols[0], Side::Old);
                code(&mut cols[1], Side::New);
            });
        } else {
            code(&mut body, Side::Unified);
        }
        if self.surface == Surface::Review {
            return;
        }
        let pos = if self.surface == Surface::Menu {
            trigger.rect.left_bottom() + vec2(0., 4.)
        } else {
            ui.painter()
                .rect_filled(bounds, 6, Color32::from_black_alpha(125));
            bounds.center() - vec2(322., 235.)
        };
        let mut popup =
            ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos, bounds.max)));
        let picker = self.surface == Surface::Picker;
        let panel = Frame::popup(ui.style())
            .corner_radius(8)
            .inner_margin(if picker { 16 } else { 6 })
            .show(&mut popup, |ui| {
                if picker {
                    self.picker(ui);
                } else {
                    self.menu(ui);
                }
            });
        if !picker
            && ui.rect_contains_pointer(bounds)
            && panel.response.clicked_elsewhere()
            && !trigger.clicked()
        {
            self.surface = Surface::Review;
        }
    }
}
