//! Project switching and window preferences. The host owns the session and history.
use std::path::{Path, PathBuf};

use super::command_panel::{TabPlacement, pointer_placement};
use super::review::thread::{accent, icon_label};
use super::shortcut::CommandKey;
use crate::settings::ThemeChoice;
use crate::shell::InternalPage;
use egui::{Align, AtomExt, Button, Layout, RichText, Ui};

pub(super) struct Header<'a> {
    pub root: Option<&'a Path>,
    pub branch: Option<&'a str>,
    pub recent: &'a [PathBuf],
    pub theme: ThemeChoice,
    pub nav: super::NavMode,
}

pub(super) enum Event {
    Browse,
    Reload,
    Recent(PathBuf),
    GoTo,
    Zen,
    Fullscreen,
    Page(InternalPage, TabPlacement),
    Theme(ThemeChoice),
}

pub(super) fn show(
    ui: &mut Ui,
    props: &Header<'_>,
    initial: Option<egui::SetOpenCommand>,
) -> Option<Event> {
    let mut event = None;
    ui.horizontal(|ui| {
        ui.set_min_height(32.);
        ui.strong("Reviewable");
        ui.separator();
        let trigger = ui
            .button("Project ▾")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let mut popup = egui::Popup::menu(&trigger);
        if let Some(command) = initial {
            popup = popup.open_memory(command);
        }
        popup.show(|ui| {
            event = menu(ui, props);
            if event.is_some() {
                ui.close();
            }
        });
        if let Some(root) = props.root {
            let room = ui.available_width() - 136.;
            if room > 60. {
                ui.separator();
                let name = root
                    .file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy();
                let label = icon_label(ui, "git-branch", &name, accent(ui));
                ui.allocate_ui(egui::vec2(room, 24.), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(label).truncate())
                            .on_hover_text(root.display().to_string());
                        if let Some(branch) = props.branch
                            && ui.available_width() > 40.
                        {
                            ui.add(egui::Label::new(RichText::new(branch).weak()).truncate())
                                .on_hover_text(branch);
                        }
                    });
                });
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
            if let Some(choice) = theme_menu(ui, props.theme) {
                event = Some(Event::Theme(choice));
            }
            let zen = props.nav == super::NavMode::Zen;
            if ui
                .add_enabled_ui(zen, |ui| {
                    super::kit::icon_button(ui, "corners-out", "Zen full screen (F)")
                        .on_disabled_hover_text("Enter Zen mode first")
                })
                .inner
                .clicked()
            {
                event = Some(Event::Fullscreen);
            }
            let key = CommandKey::current(ui.ctx()).zen_toggle();
            let color = if zen {
                accent(ui)
            } else {
                ui.visuals().strong_text_color()
            };
            if ui
                .add(Button::new(icon_label(ui, "frame-corners", "", color)).selected(zen))
                .on_hover_text(format!("Zen mode ({key})"))
                .clicked()
            {
                event = Some(Event::Zen);
            }
        });
    });
    event
}

fn theme_menu(ui: &mut Ui, current: ThemeChoice) -> Option<ThemeChoice> {
    use ThemeChoice::{Dark, Light, System};
    let appearance = |choice| match choice {
        System => ("monitor", "Match system"),
        Light => ("sun", "Light"),
        Dark => ("moon", "Dark"),
    };
    let (icon, title) = appearance(current);
    let trigger = super::kit::icon_button(ui, icon, &format!("Theme · {title}"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut change = None;
    egui::Popup::menu(&trigger)
        .align(egui::RectAlign::BOTTOM_END)
        .show(|ui| {
            ui.set_min_width(162.);
            ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
            ui.spacing_mut().interact_size.y = 30.;
            for choice in [System, Light, Dark] {
                let (icon, title) = appearance(choice);
                let active = current == choice;
                let label = icon_label(ui, icon, title, ui.visuals().strong_text_color());
                let mut button = Button::new(label).selected(active);
                if active {
                    button = button.shortcut_text("✓");
                }
                if ui.add(button).clicked() {
                    change = (!active).then_some(choice);
                    ui.close();
                }
            }
        });
    change
}

fn menu(ui: &mut Ui, props: &Header<'_>) -> Option<Event> {
    let key = CommandKey::current(ui.ctx());
    ui.set_width(282.);
    ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
    ui.spacing_mut().interact_size.y = 30.;
    let item = |icon, title, shortcut: &'static str| {
        Button::new(icon_label(
            ui,
            icon,
            title,
            ui.visuals().strong_text_color(),
        ))
        .shortcut_text(shortcut)
    };
    let open = item("folder-open", "Open project…", key.open_project());
    let reload = item("arrows-clockwise", "Reload project", key.reload_project());
    let goto = item("magnifying-glass", "Go to…", key.palette());
    let cli = item("terminal", "Manage CLI", "");
    let settings = item("gear", "Settings", key.settings());
    if ui.add(open).clicked() {
        return Some(Event::Browse);
    }
    if ui.add_enabled(props.root.is_some(), reload).clicked() {
        return Some(Event::Reload);
    }
    if ui.add(goto).clicked() {
        return Some(Event::GoTo);
    }
    let mut recent = props
        .recent
        .iter()
        .filter(|p| Some(p.as_path()) != props.root)
        .take(6)
        .peekable();
    if recent.peek().is_some() {
        ui.separator();
        ui.label(RichText::new("RECENT PROJECTS").size(11.).strong());
        for path in recent {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let parent = path.parent().unwrap_or(Path::new(""));
            // Reserve the icon first, then truncate each line independently.
            let line = |text: &str, size, color| {
                RichText::new(text)
                    .size(size)
                    .color(color)
                    .atom_max_width(ui.available_width())
                    .atom_align(egui::Align2::LEFT_CENTER)
            };
            let lines = egui::ContainerAtom::new((
                line(&name, 14., ui.visuals().strong_text_color()),
                line(&parent.to_string_lossy(), 12., ui.visuals().text_color()),
            ))
            .direction(egui::Direction::TopDown)
            .gap(0.);
            let icon = icon_label(ui, "git-branch", "", accent(ui));
            let button = Button::new((icon, lines.atom_shrink(true))).min_size(egui::vec2(0., 44.));
            let response = ui.add(button);
            // Nested text atoms aren't included in egui's automatic button label.
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_label(name.as_ref());
                node.set_description(path.to_string_lossy().as_ref());
            });
            let width = response.rect.width();
            if response
                .on_hover_ui(|ui| {
                    ui.set_max_width(width);
                    ui.add(egui::Label::new(path.display().to_string()).wrap());
                })
                .clicked()
            {
                return Some(Event::Recent(path.clone()));
            }
        }
    }
    ui.separator();
    for (page, button) in [(InternalPage::Cli, cli), (InternalPage::Settings, settings)] {
        let response = ui.add(button);
        if response.middle_clicked() {
            return Some(Event::Page(page, TabPlacement::NewTab));
        }
        if response.clicked() {
            return Some(Event::Page(page, pointer_placement(ui)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_recent_paths_keep_the_same_menu_size() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let measure = |path: PathBuf, long_name, long_parent| {
            let mut size = egui::Vec2::ZERO;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    menu(
                        ui,
                        &Header {
                            root: None,
                            branch: None,
                            recent: std::slice::from_ref(&path),
                            theme: ThemeChoice::System,
                            nav: crate::ui::NavMode::Off,
                        },
                    );
                    size = ui.min_size();
                });
            });
            let check_line = |label: &str, elided: bool| {
                assert!(
                    output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Text(text)
                        if text.galley.text() == label && text.galley.rows.len() == 1
                            && text.galley.elided == elided
                    )),
                    "expected one line for {label} (elided={elided})"
                );
            };
            check_line(
                &path.file_name().expect("project").to_string_lossy(),
                long_name,
            );
            check_line(
                &path.parent().expect("parent").to_string_lossy(),
                long_parent,
            );
            output.drop_without_applying_deltas();
            size
        };
        let expected = measure("work/cli".into(), false, false);
        let parent = Path::new(r"\\wsl.localhost\NixOS\home\ada\workspace\projects\beanhub");
        assert_eq!(measure(parent.join("beanhub-cli"), false, true), expected);
        assert_eq!(
            measure(Path::new("work").join("project".repeat(12)), true, false),
            expected
        );
    }
}
