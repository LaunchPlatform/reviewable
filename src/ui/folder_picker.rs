//! The "Open folder" window. It draws a listing the host already read on a background thread.

use std::path::Path;
use std::path::PathBuf;

use super::progress::ProgressEvent;
use super::progress::ProgressProps;

/// Loaded directory and its child folders for [`show`].
pub(in crate::ui) struct FolderPickerFolder<'a> {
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

pub(in crate::ui) fn show(
    ui: &egui::Ui,
    props: &FolderPickerProps<'_>,
) -> Option<FolderPickerEvent> {
    let mut event = None;
    let mut open = true;
    egui::Window::new("Open folder")
        .id(ui.make_persistent_id("folder-picker"))
        .constrain_to(ui.clip_rect().intersect(ui.ctx().content_rect()))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(440.0)
        .show(ui.ctx(), |ui| {
            if let Some(folder) = &props.folder {
                ui.label(folder.current.display().to_string());
            } else if !props.pending_label.is_empty() {
                ui.label(props.pending_label);
            }
            let has_folder = props.folder.is_some();
            let can_go_up = props
                .folder
                .as_ref()
                .is_some_and(|folder| folder.current.parent().is_some());
            ui.horizontal(|ui| {
                let up = ui.add_enabled(can_go_up, egui::Button::new("Up"));
                if can_go_up && up.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    event = Some(FolderPickerEvent::Up);
                }
                let choose = ui.add_enabled(has_folder, egui::Button::new("Open this folder"));
                if has_folder
                    && choose
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                {
                    event = Some(FolderPickerEvent::Choose);
                }
            });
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
            }
            ui.separator();
            if let Some(folder) = &props.folder {
                match folder.listing {
                    Ok(dirs) => {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for dir in dirs {
                                    if ui
                                        .button(folder_name(dir))
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        event = Some(FolderPickerEvent::Enter(dir.clone()));
                                    }
                                }
                            });
                    }
                    Err(err) => {
                        ui.label(err);
                    }
                }
            }
        });
    if !open {
        event = Some(FolderPickerEvent::Close);
    }
    event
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
                    let _ = super::show(ui, &props);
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
                event = super::show(ui, &props);
            },
        );
        output.drop_without_applying_deltas();
        assert_eq!(event, Some(FolderPickerEvent::Cancel));
    }
}
