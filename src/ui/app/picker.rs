//! Where the folder picker starts and what it lists. The window is `ui::folder_picker`.

use std::path::Path;
use std::path::PathBuf;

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

/// The folder the picker shows and its child folders, read once when it changes.
pub(in crate::ui) struct FolderBrowse {
    pub dir: PathBuf,
    pub listing: Result<Vec<PathBuf>, String>,
}

impl FolderBrowse {
    pub(in crate::ui) fn at(dir: PathBuf) -> Self {
        let listing = child_dirs(&dir);
        Self { dir, listing }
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
