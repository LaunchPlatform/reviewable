//! Windows paths from [`std::fs::canonicalize`].
//!
//! On Windows that call returns a verbatim path (`\\?\C:\...` or
//! `\\?\UNC\...`). Win32 needs the prefix for paths that do not fit in a
//! legacy path. Everywhere else it is noise, and it is what the repository
//! field was showing.

use std::path::Path;
use std::path::PathBuf;

/// Legacy Win32 `MAX_PATH`, including the trailing NUL the API reserves.
const MAX_PATH: usize = 260;

const RESERVED_NAMES: [&str; 22] = [
    "AUX", "NUL", "PRN", "CON", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// `path` with a Windows verbatim prefix removed when the plain path is safe.
///
/// `\\?\C:\repo` becomes `C:\repo`, and `\\?\UNC\server\share` becomes
/// `\\server\share`. The prefix stays for device paths (`\\?\GLOBALROOT\...`),
/// paths that do not fit in the legacy `MAX_PATH` (260, counting the NUL),
/// reserved DOS names, and components such as `..` that a verbatim path
/// would treat literally.
pub(crate) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let stripped = if let Some(unc_rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc_rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        if !is_verbatim_disk(rest) {
            return path.to_path_buf();
        }
        rest.to_owned()
    } else {
        return path.to_path_buf();
    };
    if needs_verbatim(&stripped) {
        path.to_path_buf()
    } else {
        PathBuf::from(stripped)
    }
}

/// `C:\...` or `C:/...` after the `\\?\` prefix.
fn is_verbatim_disk(rest: &str) -> bool {
    let mut chars = rest.chars();
    let Some(drive) = chars.next() else {
        return false;
    };
    drive.is_ascii_alphabetic()
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('\\' | '/'))
}

fn needs_verbatim(stripped: &str) -> bool {
    if windows_units(stripped) >= MAX_PATH {
        return true;
    }
    let mut parts = stripped.split(['\\', '/']).filter(|part| !part.is_empty());
    if let Some(first) = parts.next()
        && !is_drive(first)
        && component_needs_verbatim(first)
    {
        return true;
    }
    parts.any(component_needs_verbatim)
}

fn is_drive(part: &str) -> bool {
    let mut chars = part.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(drive), Some(':'), None) if drive.is_ascii_alphabetic()
    )
}

fn component_needs_verbatim(component: &str) -> bool {
    !is_valid_filename(component) || is_reserved(component)
}

fn is_valid_filename(file_name: &str) -> bool {
    if file_name.len() > 255 && windows_units(file_name) > 255 {
        return false;
    }
    let bytes = file_name.as_bytes();
    if bytes.is_empty()
        || bytes
            .last()
            .is_some_and(|byte| *byte == b' ' || *byte == b'.')
        || bytes.iter().any(|byte| {
            matches!(
                byte,
                0..=31 | b'<' | b'>' | b':' | b'"' | b'/' | b'\\' | b'|' | b'?' | b'*'
            )
        })
    {
        return false;
    }
    true
}

fn is_reserved(file_name: &str) -> bool {
    let Some(stem) = Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
    else {
        return false;
    };
    let trimmed = stem.trim_end_matches([' ', '.']);
    trimmed.len() <= 4
        && RESERVED_NAMES
            .iter()
            .any(|name| trimmed.eq_ignore_ascii_case(name))
}

/// UTF-16 code units, which is how Win32 counts [`MAX_PATH`].
fn windows_units(text: &str) -> usize {
    text.chars()
        .map(|ch| if u32::from(ch) <= 0xFFFF { 1 } else { 2 })
        .sum()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::path::PathBuf;

    use super::strip_verbatim_prefix;

    #[test]
    fn strips_a_normal_verbatim_disk_path() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(
                r"\\?\C:\Users\Fang-Pen\workspace\amendable\reviewable"
            )),
            PathBuf::from(r"C:\Users\Fang-Pen\workspace\amendable\reviewable"),
            "the repository field should show a normal Windows path"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\c:\repo")),
            PathBuf::from(r"c:\repo"),
            "a lowercase drive letter is still a disk path"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\reviewable")),
            PathBuf::from(r"\\server\share\reviewable"),
            "a verbatim UNC path should become a normal UNC path"
        );
    }

    #[test]
    fn leaves_paths_that_are_already_plain() {
        assert_eq!(
            strip_verbatim_prefix(Path::new("/usr/bin/reviewable")),
            PathBuf::from("/usr/bin/reviewable"),
            "posix paths have no verbatim prefix"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Users\ada\repo")),
            PathBuf::from(r"C:\Users\ada\repo"),
            "a path without the prefix stays as written"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\.\C:\notdisk")),
            PathBuf::from(r"\\.\C:\notdisk"),
            "the device namespace is not the verbatim prefix"
        );
    }

    #[test]
    fn keeps_the_prefix_when_stripping_would_change_the_path() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\GLOBALROOT\Device\ImDisk0\file.txt")),
            PathBuf::from(r"\\?\GLOBALROOT\Device\ImDisk0\file.txt"),
            "only a drive or UNC verbatim path has a legacy spelling"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\repo\CON")),
            PathBuf::from(r"\\?\C:\repo\CON"),
            "CON is a reserved DOS device name"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\repo\con.txt")),
            PathBuf::from(r"\\?\C:\repo\con.txt"),
            "a reserved name keeps its extension"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\repo\..\other")),
            PathBuf::from(r"\\?\C:\repo\..\other"),
            "verbatim paths do not resolve .."
        );
        // `C:\` plus two components, each under the 255-character name limit.
        // 259 units fit in MAX_PATH with the trailing NUL. 260 do not.
        let fits = format!(r"C:\{}\{}", "a".repeat(128), "b".repeat(127));
        let fits_verbatim = format!(r"\\?\{fits}");
        assert_eq!(
            strip_verbatim_prefix(Path::new(&fits_verbatim)),
            PathBuf::from(&fits),
            "a path of 259 characters still fits in MAX_PATH"
        );
        let too_long = format!(r"C:\{}\{}", "a".repeat(128), "b".repeat(128));
        let too_long_verbatim = format!(r"\\?\{too_long}");
        assert_eq!(
            strip_verbatim_prefix(Path::new(&too_long_verbatim)),
            PathBuf::from(&too_long_verbatim),
            "a path of 260 characters does not fit in MAX_PATH once the NUL is counted"
        );
    }
}
