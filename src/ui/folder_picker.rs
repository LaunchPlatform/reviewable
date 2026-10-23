//! The "Open folder" window. It draws a listing the host already read.

use std::path::Path;
use std::path::PathBuf;

pub(in crate::ui) struct FolderPickerProps<'a> {
    pub current: &'a Path,
    /// Child folders of `current`, or why they could not be read.
    pub listing: &'a Result<Vec<PathBuf>, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum FolderPickerEvent {
    Up,
    Enter(PathBuf),
    Choose,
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
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .show(ui.ctx(), |ui| {
            ui.label(props.current.display().to_string());
            ui.horizontal(|ui| {
                if ui.button("Up").clicked() {
                    event = Some(FolderPickerEvent::Up);
                }
                if ui.button("Open this folder").clicked() {
                    event = Some(FolderPickerEvent::Choose);
                }
            });
            ui.separator();
            match props.listing {
                Ok(dirs) => {
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for dir in dirs {
                                if ui.button(folder_name(dir)).clicked() {
                                    event = Some(FolderPickerEvent::Enter(dir.clone()));
                                }
                            }
                        });
                }
                Err(err) => {
                    ui.label(err);
                }
            }
        });
    if !open {
        event = Some(FolderPickerEvent::Close);
    }
    event
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}
