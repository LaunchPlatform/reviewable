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

/// `path` with a Windows verbatim prefix removed when the plain path is safe.
///
/// `\\?\C:\repo` becomes `C:\repo`, and `\\?\UNC\server\share` becomes
/// `\\server\share`. The prefix stays for device paths (`\\?\GLOBALROOT\...`),
/// paths that do not fit in the legacy `MAX_PATH` (260, counting the NUL),
/// a final path component that Win32 would open as a DOS device, and
/// components such as `..` that a verbatim path would treat literally.
/// A directory named `aux` in the middle of a path is an ordinary directory.
pub(crate) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(stripped) = plain_verbatim(path) else {
        return path.to_path_buf();
    };
    if needs_verbatim(&stripped) {
        path.to_path_buf()
    } else {
        PathBuf::from(stripped)
    }
}

/// Drops a drive or UNC verbatim prefix even when Win32 would rather keep it.
///
/// `cmd` and rust-analyzer both reject `\\?\`. Callers that hand the path to
/// one of those still strip it. Filesystem reads use [`strip_verbatim_prefix`].
pub(crate) fn strip_verbatim_prefix_always(path: &Path) -> PathBuf {
    plain_verbatim(path).map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// The legacy spelling of a `\\?\` drive or UNC path, when it has one.
fn plain_verbatim(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if let Some(unc_rest) = text.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{unc_rest}"));
    }
    let rest = text.strip_prefix(r"\\?\")?;
    is_verbatim_disk(rest).then(|| rest.to_owned())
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
    let Some(first) = parts.next() else {
        return false;
    };
    let (drive, mut last) = if is_drive(first) {
        match parts.next() {
            Some(second) => (true, second),
            None => return false,
        }
    } else {
        (false, first)
    };
    for part in parts {
        if component_needs_verbatim(last) {
            return true;
        }
        last = part;
    }
    (drive && is_reserved_device(last)) || component_needs_verbatim(last)
}

fn is_drive(part: &str) -> bool {
    let mut chars = part.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(drive), Some(':'), None) if drive.is_ascii_alphabetic()
    )
}

fn component_needs_verbatim(component: &str) -> bool {
    !is_valid_filename(component)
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

/// Win32 redirects the final component of a drive path to a DOS device.
///
/// The name is the text before the first `.` or `:`, with trailing spaces
/// removed. `NUL.tar.gz` and `NUL .tar.gz` are both `NUL`. `CONIN$` and
/// `CONOUT$` are devices, and so are `COM`/`LPT` plus `1`–`9` or `¹` `²` `³`.
fn is_reserved_device(file_name: &str) -> bool {
    let head = file_name.split(['.', ':']).next().unwrap_or(file_name);
    let trimmed = head.trim_end_matches(' ');
    if trimmed.eq_ignore_ascii_case("AUX")
        || trimmed.eq_ignore_ascii_case("CON")
        || trimmed.eq_ignore_ascii_case("NUL")
        || trimmed.eq_ignore_ascii_case("PRN")
        || trimmed.eq_ignore_ascii_case("CONIN$")
        || trimmed.eq_ignore_ascii_case("CONOUT$")
    {
        return true;
    }
    let Some(prefix) = trimmed.get(..3) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("COM") && !prefix.eq_ignore_ascii_case("LPT") {
        return false;
    }
    let mut rest = trimmed[3..].chars();
    matches!(rest.next(), Some(ch) if is_dos_device_digit(ch)) && rest.next().is_none()
}

fn is_dos_device_digit(ch: char) -> bool {
    matches!(ch, '1'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}')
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
    use super::strip_verbatim_prefix_always;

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

    #[test]
    fn reserved_devices_are_only_the_final_component_of_a_drive_path() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\work\NUL.tar.gz")),
            PathBuf::from(r"\\?\D:\work\NUL.tar.gz"),
            "NUL.tar.gz is the NUL device on Windows 10"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\work\NUL .tar.gz")),
            PathBuf::from(r"\\?\D:\work\NUL .tar.gz"),
            "spaces before the first dot still leave the device name"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\work\CONIN$")),
            PathBuf::from(r"\\?\D:\work\CONIN$"),
            "CONIN$ is a console device"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\D:\work\COM¹")),
            PathBuf::from(r"\\?\D:\work\COM¹"),
            "a superscript digit is COM1"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\dev\aux\reviewable")),
            PathBuf::from(r"C:\dev\aux\reviewable"),
            "aux in the middle of a path is a directory"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\dev\aux")),
            PathBuf::from(r"\\?\C:\dev\aux"),
            "a final aux component is the AUX device"
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\fileserver\projects\aux\reviewable")),
            PathBuf::from(r"\\fileserver\projects\aux\reviewable"),
            "UNC paths do not redirect DOS device names"
        );
        assert_eq!(
            strip_verbatim_prefix_always(Path::new(r"\\?\D:\work\NUL.tar.gz")),
            PathBuf::from(r"D:\work\NUL.tar.gz"),
            "cmd and rust-analyzer still need the prefix removed"
        );
    }
}
