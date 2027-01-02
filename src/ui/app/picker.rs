//! Where the folder picker starts, what it lists and the state behind its window.
//! The window is `ui::folder_picker`.

mod host;

use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

pub(in crate::ui) use host::FolderPicker;

/// Maximum number of child folders collected per directory listing.
const MAX_CHILD_DIRS: usize = 400;

/// Emit a progress detail update every this many discovered subdirectories.
const PROGRESS_STEP: usize = 50;

fn browse_start(text: &str) -> PathBuf {
    let entered = PathBuf::from(text.trim());
    if entered.is_dir() {
        entered
    } else if let Some(parent) = entered.parent().filter(|path| path.is_dir()) {
        parent.to_path_buf()
    } else {
        home_dir()
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

enum ChildDirsOutcome {
    Ready(Result<Vec<PathBuf>, String>),
    Cancelled,
}

fn child_dirs_cancellable<F>(path: &Path, cancel: &AtomicBool, mut report: F) -> ChildDirsOutcome
where
    F: FnMut(String),
{
    if cancel.load(Ordering::Relaxed) {
        return ChildDirsOutcome::Cancelled;
    }
    let mut dirs = Vec::new();
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(err) => return ChildDirsOutcome::Ready(Err(err.to_string())),
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return ChildDirsOutcome::Cancelled;
        }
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
        if dirs.len().is_multiple_of(PROGRESS_STEP) {
            report(format!("Found {} folders…", dirs.len()));
        }
        if dirs.len() >= MAX_CHILD_DIRS {
            break;
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return ChildDirsOutcome::Cancelled;
    }
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    ChildDirsOutcome::Ready(Ok(dirs))
}

#[cfg(test)]
fn child_dirs(path: &Path) -> Result<Vec<PathBuf>, String> {
    let cancel = AtomicBool::new(false);
    match child_dirs_cancellable(path, &cancel, |_| {}) {
        ChildDirsOutcome::Ready(result) => result,
        ChildDirsOutcome::Cancelled => Err("Folder listing cancelled.".to_owned()),
    }
}

/// What the background folder-picker worker should resolve and list.
enum PickerTarget {
    /// Resolve the starting directory from user input off-thread via [`browse_start`].
    FromInput(String),
    /// List a specific directory path.
    Directory(PathBuf),
}

/// Result of a background folder-picker listing job.
pub(in crate::ui) enum PickerOutcome {
    Ready(FolderBrowse),
    Cancelled,
}

/// Resolves `target` and lists its child folders while checking `cancel` cooperatively.
fn load_folder_listing_with_progress<F>(
    target: &PickerTarget,
    cancel: &AtomicBool,
    mut report: F,
) -> PickerOutcome
where
    F: FnMut(String),
{
    if cancel.load(Ordering::Relaxed) {
        return PickerOutcome::Cancelled;
    }
    let dir = match target {
        PickerTarget::FromInput(text) => {
            report("Finding folder…".to_owned());
            browse_start(text)
        }
        PickerTarget::Directory(path) => path.clone(),
    };
    if cancel.load(Ordering::Relaxed) {
        return PickerOutcome::Cancelled;
    }
    report("Reading folders…".to_owned());
    match child_dirs_cancellable(&dir, cancel, report) {
        ChildDirsOutcome::Ready(listing) => {
            let mut repositories = std::collections::HashMap::new();
            for path in std::iter::once(&dir).chain(listing.iter().flatten()) {
                if cancel.load(Ordering::Relaxed) {
                    return PickerOutcome::Cancelled;
                }
                if path.join(".git").exists()
                    && let Ok(repo) = gix::open(path)
                {
                    let branch = repo.head_name().ok().flatten().map_or_else(
                        || "Detached HEAD".to_owned(),
                        |name| name.shorten().to_string(),
                    );
                    repositories.insert(path.clone(), branch);
                }
            }
            let home = home_dir();
            let mut places = vec![("Home".to_owned(), home.clone())];
            for name in ["workspace", "code", "Desktop", "Documents", "Downloads"] {
                let path = home.join(name);
                if path.is_dir() {
                    let label = match name {
                        "workspace" => "Workspace",
                        "code" => "Code",
                        other => other,
                    };
                    places.push((label.to_owned(), path));
                }
            }
            PickerOutcome::Ready(FolderBrowse {
                dir,
                listing,
                repositories,
                places,
            })
        }
        ChildDirsOutcome::Cancelled => PickerOutcome::Cancelled,
    }
}

/// The folder the picker shows and its child folders, read on a background thread when it changes.
pub(in crate::ui) struct FolderBrowse {
    pub dir: PathBuf,
    pub listing: Result<Vec<PathBuf>, String>,
    pub repositories: std::collections::HashMap<PathBuf, String>,
    pub places: Vec<(String, PathBuf)>,
}

#[cfg(test)]
impl FolderBrowse {
    pub(in crate::ui) fn at(dir: PathBuf) -> Self {
        let listing = child_dirs(&dir);
        Self {
            dir,
            listing,
            repositories: std::collections::HashMap::new(),
            places: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use crate::test_support::TempDir;

    use super::ChildDirsOutcome;
    use super::PickerOutcome;
    use super::PickerTarget;
    use super::browse_start;
    use super::child_dirs;
    use super::child_dirs_cancellable;
    use super::load_folder_listing_with_progress;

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

    #[test]
    fn child_dirs_cancellable_stops_when_cancelled() {
        let temp = TempDir::with_files("picker-cancel", &[("alpha/keep", ""), ("beta/keep", "")]);
        let cancelled = AtomicBool::new(true);
        assert!(matches!(
            child_dirs_cancellable(&temp, &cancelled, |_| {}),
            ChildDirsOutcome::Cancelled
        ));
        assert!(matches!(
            load_folder_listing_with_progress(
                &PickerTarget::Directory(temp.to_path_buf()),
                &cancelled,
                |_| {},
            ),
            PickerOutcome::Cancelled
        ));
    }
}
