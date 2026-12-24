//! The "Open project" window. It draws a listing the host already read on a background thread.

use std::path::Path;
use std::path::PathBuf;

use super::progress::ProgressEvent;
use super::progress::ProgressProps;

/// Loaded directory and its child folders for [`show`].
pub(in crate::ui) struct FolderPickerFolder<'a> {
    pub repositories: &'a std::collections::HashMap<PathBuf, String>,
    pub places: &'a [(String, PathBuf)],
    pub current: &'a Path,
    /// Child folders of `current`, or why they could not be read.
    pub listing: &'a Result<Vec<PathBuf>, String>,
}

/// Active background listing status for [`show`].
pub(in crate::ui) struct FolderPickerLoading<'a> {
    pub title: &'a str,
    pub detail: &'a str,
}

/// Borrowed inputs for [`show`].
pub(in crate::ui) struct FolderPickerProps<'a> {
    /// Last loaded folder and its children, if any.
    pub folder: Option<FolderPickerFolder<'a>>,
    /// Fallback header text shown before the initial folder finishes loading.
    pub pending_label: &'a str,
    /// Non-blocking progress indicator while a background listing is running.
    pub loading: Option<FolderPickerLoading<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum FolderPickerEvent {
    Up,
    Enter(PathBuf),
    Choose,
    Cancel,
    Close,
}

#[derive(Default)]
pub(super) struct Input {
    pub selected: Option<PathBuf>,
    pub filter: String,
    pub location: Option<String>,
}

pub(in crate::ui) fn show(
    ui: &egui::Ui,
    props: &FolderPickerProps<'_>,
    input: &mut Input,
) -> Option<FolderPickerEvent> {
    let bounds = ui.clip_rect().intersect(ui.ctx().content_rect());
    let width = (bounds.width() - 42.).clamp(240., 650.);
    let height = (bounds.height() - 175.).clamp(100., 344.);
    let mut event = None;
    let mut open = true;
    egui::Window::new("Open project")
        .id(ui.make_persistent_id("folder-picker"))
        .constrain_to(bounds)
        .default_pos(bounds.center() - egui::vec2(width + 14., height + 116.) * 0.5)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ui.ctx(), |ui| {
            ui.set_width(width);
            ui.style_mut().interaction.selectable_labels = false;
            ui.visuals_mut().interact_cursor = Some(egui::CursorIcon::PointingHand);
            ui.spacing_mut().interact_size.y = 26.;
            if let Some(folder) = &props.folder {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::left_to_right(egui::Align::Min),
                    |ui| {
                        if width > 450. {
                            ui.vertical(|ui| {
                                ui.set_width(146.);
                                ui.label(egui::RichText::new("LOCATIONS").size(11.).strong());
                                for (label, path) in folder.places {
                                    let text = super::kit::action_label(
                                        ui,
                                        if label == "Home" { "house" } else { "folder" },
                                        label,
                                        ui.visuals().strong_text_color(),
                                    );
                                    if super::kit::choice::toggle(
                                        ui,
                                        (path == folder.current).into(),
                                        text,
                                    )
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                    {
                                        event = Some(FolderPickerEvent::Enter(path.clone()));
                                    }
                                }
                            });
                            ui.separator();
                        }
                        ui.vertical(|ui| {
                            ui.set_min_height(height);
                            ui.set_width(ui.available_width());
                            location(ui, folder.current, input, &mut event);
                            let edit = egui::TextEdit::singleline(&mut input.filter)
                                .hint_text("Filter folders")
                                .desired_width(f32::INFINITY);
                            if ui.add(edit).changed() {
                                input.selected = None;
                            }
                            ui.add_space(4.);
                            listing(ui, folder, input, &mut event, height - 76.);
                        });
                    },
                );
            } else if !props.pending_label.is_empty() {
                ui.label(props.pending_label);
            }
            ui.separator();
            if let Some(loading) = &props.loading {
                let progress_props = ProgressProps {
                    title: loading.title,
                    detail: loading.detail,
                    fraction: None,
                    cancel_label: Some("Cancel"),
                };
                if super::progress::show(ui, &progress_props) == Some(ProgressEvent::Cancel) {
                    event = Some(FolderPickerEvent::Cancel);
                }
            } else if let Some(folder) = &props.folder {
                footer(ui, folder, input, &mut event);
            }
        });
    if !open || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        event = Some(FolderPickerEvent::Close);
    }
    event
}

fn footer(
    ui: &mut egui::Ui,
    folder: &FolderPickerFolder<'_>,
    input: &Input,
    event: &mut Option<FolderPickerEvent>,
) {
    let selected = input.selected.as_deref().unwrap_or(folder.current);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            use super::kit::{Readiness, accent, action_label, primary};
            let ready = if folder.listing.is_ok()
                && input.location.is_none()
                && (input.filter.is_empty() || input.selected.is_some())
            {
                Readiness::Ready
            } else {
                Readiness::Empty
            };
            if primary(ui, "folder-open", "Open project", ready) {
                *event = Some(FolderPickerEvent::Choose);
            }
            if ui.add(crate::ui::kit::button("Cancel")).clicked() {
                *event = Some(FolderPickerEvent::Close);
            }
            let repo = folder.repositories.contains_key(selected);
            let text = action_label(
                ui,
                if repo { "git-branch" } else { "folder" },
                &folder_name(selected),
                accent(ui),
            );
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(selected.display().to_string());
                if repo && ui.available_width() > 115. {
                    ui.weak("Git repository");
                }
            });
        });
    });
}

fn location(
    ui: &mut egui::Ui,
    current: &Path,
    input: &mut Input,
    event: &mut Option<FolderPickerEvent>,
) {
    ui.horizontal(|ui| {
        if let Some(path) = &mut input.location {
            let response = ui.add(
                egui::TextEdit::singleline(path)
                    .desired_width((ui.available_width() - 54.).max(60.)),
            );
            if ui.add(crate::ui::kit::button("Go")).clicked()
                || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                if !path.trim().is_empty() {
                    *event = Some(FolderPickerEvent::Enter(PathBuf::from(path.trim())));
                }
                input.location = None;
            }
            return;
        }
        ui.add_enabled_ui(current.parent().is_some(), |ui| {
            if super::kit::icon_button(ui, "arrow-up", "Parent folder").clicked() {
                *event = Some(FolderPickerEvent::Up);
            }
        });
        if super::kit::icon_button(ui, "pencil-simple", "Enter a folder path").clicked() {
            input.location = Some(current.display().to_string());
        }
        let mut crumbs = current.ancestors().take(3).collect::<Vec<_>>();
        crumbs.reverse();
        for (i, path) in crumbs.iter().enumerate() {
            if i > 0 {
                ui.weak("/");
            }
            let name = folder_name(path);
            let width = (ui.available_width()
                / f32::from(u8::try_from(crumbs.len() - i).unwrap_or(3))
                - 20.)
                .max(24.);
            if ui
                .add_sized(
                    [width.min(140.), 24.],
                    egui::Button::new(name).frame(false).truncate(),
                )
                .on_hover_text(path.display().to_string())
                .clicked()
            {
                *event = Some(FolderPickerEvent::Enter(path.to_path_buf()));
            }
        }
    });
}

fn listing(
    ui: &mut egui::Ui,
    folder: &FolderPickerFolder<'_>,
    input: &mut Input,
    event: &mut Option<FolderPickerEvent>,
    height: f32,
) {
    use super::kit::{accent, action_label};
    let dirs = match folder.listing {
        Ok(dirs) => dirs,
        Err(err) => {
            ui.label(err);
            return;
        }
    };
    let query = input.filter.to_lowercase();
    let visible = dirs
        .iter()
        .filter(|dir| query.is_empty() || folder_name(dir).to_lowercase().contains(&query))
        .collect::<Vec<_>>();
    if visible.is_empty() {
        ui.weak(if query.is_empty() {
            "No folders here"
        } else {
            "No matching folders"
        });
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(folder.current)
        .max_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, 32., visible.len(), |ui, range| {
            for &path in &visible[range] {
                let repo = folder.repositories.get(path);
                let label = action_label(
                    ui,
                    if repo.is_some() {
                        "folder-simple-star"
                    } else {
                        "folder"
                    },
                    &folder_name(path),
                    ui.visuals().strong_text_color(),
                );
                let detail = repo.map_or_else(
                    || action_label(ui, "caret-right", "", ui.visuals().text_color()),
                    |branch| action_label(ui, "git-branch", branch, accent(ui)),
                );
                let selected = input.selected.as_ref() == Some(path);
                let button = super::kit::choice::button(ui, selected.into(), label)
                    .right_text(detail)
                    .min_size(egui::vec2(ui.available_width(), 32.))
                    .truncate();
                let response = ui
                    .add(button)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(path.display().to_string());
                if response.double_clicked() || (response.clicked() && repo.is_none()) {
                    *event = Some(FolderPickerEvent::Enter(path.clone()));
                } else if response.clicked() {
                    input.selected = Some(path.clone());
                }
            }
        });
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || dir.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::FolderPickerEvent;
    use super::FolderPickerLoading;
    use super::FolderPickerProps;

    fn collect_texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                out.push((text.galley.text().to_owned(), rect));
            }
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_texts(child, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn loading_picker_shows_progress_and_emits_cancel_when_clicked() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        let props = FolderPickerProps {
            folder: None,
            pending_label: "/tmp/repo",
            loading: Some(FolderPickerLoading {
                title: "Opening folder",
                detail: "Reading folders…",
            }),
        };

        // Paint two frames so the window lays out its controls.
        let mut texts = Vec::new();
        for time in [0.1, 0.2] {
            texts.clear();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    let _ = super::show(ui, &props, &mut super::Input::default());
                },
            );
            for clipped in &output.shapes {
                collect_texts(&clipped.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
        }

        assert!(texts.iter().any(|(text, _)| text == "/tmp/repo"));
        assert!(texts.iter().any(|(text, _)| text == "Opening folder"));
        assert!(texts.iter().any(|(text, _)| text == "Reading folders…"));
        let cancel_rect = texts
            .iter()
            .find(|(text, _)| text == "Cancel")
            .map(|(_, rect)| *rect)
            .expect("Cancel button should be painted while loading");

        let click = vec![
            egui::Event::PointerMoved(cancel_rect.center()),
            egui::Event::PointerButton {
                pos: cancel_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: cancel_rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let mut event = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(0.3),
                events: click,
                ..Default::default()
            },
            |ui| {
                event = super::show(ui, &props, &mut super::Input::default());
            },
        );
        output.drop_without_applying_deltas();
        assert_eq!(event, Some(FolderPickerEvent::Cancel));
    }
}
