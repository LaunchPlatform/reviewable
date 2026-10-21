//! The folder picker window for choosing a repository.

use std::path::Path;
use std::path::PathBuf;

use crate::ui::Cmd;

pub(super) fn browse_start(text: &str) -> PathBuf {
    let entered = PathBuf::from(text.trim());
    if entered.is_dir() {
        entered
    } else if let Some(parent) = entered.parent().filter(|path| path.is_dir()) {
        parent.to_path_buf()
    } else {
        home_dir()
    }
}

pub(super) fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(super) fn child_dirs(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    let entries = std::fs::read_dir(path).map_err(|err| err.to_string())?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        dirs.push(path);
        if dirs.len() >= 400 {
            break;
        }
    }
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    Ok(dirs)
}

impl crate::ui::ReviewApp {
    pub(super) fn picker_window(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        let Some(current) = self.picker.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new("Open folder")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(current.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        cmds.push(Cmd::PickerUp);
                    }
                    if ui.button("Open this folder").clicked() {
                        cmds.push(Cmd::PickerChoose);
                    }
                });
                ui.separator();
                match child_dirs(&current) {
                    Ok(dirs) => {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for dir in dirs {
                                    let name = dir
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| dir.display().to_string());
                                    if ui.button(name).clicked() {
                                        cmds.push(Cmd::PickerEnter(dir));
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
            self.picker = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::TempDir;

    use super::browse_start;
    use super::child_dirs;

    #[test]
    fn child_dirs_lists_only_directories_by_name() {
        let temp = TempDir::with_files(
            "picker",
            &[("zeta/keep", ""), ("alpha/keep", ""), ("file.txt", "")],
        );
        let names: Vec<String> = child_dirs(&temp)
            .unwrap()
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["alpha", "zeta"]);
        assert!(child_dirs(&temp.join("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn child_dirs_skips_a_symlinked_directory() {
        let temp = TempDir::with_files("picker", &[("real/keep", "")]);
        std::os::unix::fs::symlink(temp.join("real"), temp.join("link")).unwrap();
        let dirs = child_dirs(&temp).unwrap();
        assert_eq!(dirs, [temp.join("real")]);
    }

    #[test]
    fn browse_starts_at_the_typed_folder_or_its_parent() {
        let temp = TempDir::with_files("picker", &[("repo/file.txt", "")]);
        let repo = temp.join("repo");
        assert_eq!(browse_start(&format!("  {}  ", repo.display())), repo);
        assert_eq!(browse_start(&repo.join("file.txt").to_string_lossy()), repo);
        assert_eq!(browse_start(&repo.join("not-yet").to_string_lossy()), repo);
        let nowhere = temp.join("a/b/c");
        assert_eq!(browse_start(&nowhere.to_string_lossy()), super::home_dir());
    }
}
