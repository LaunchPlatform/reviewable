//! Parsers for `git diff -z --name-status` and `--numstat` output.

use std::collections::HashMap;

use super::ChangedFile;
use super::FileStat;

pub(super) fn parse_name_status_z(bytes: &[u8]) -> Vec<ChangedFile> {
    let parts: Vec<&[u8]> = bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect();
    let mut files = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        let code = parts[index].first().map_or('?', |byte| char::from(*byte));
        // `R100` and `C075` carry a similarity score. gitoxide reports the letter alone.
        let status = code.to_string();
        index += 1;
        if code == 'R' || code == 'C' {
            if index + 1 >= parts.len() {
                break;
            }
            let old_path = String::from_utf8_lossy(parts[index]).into_owned();
            let path = String::from_utf8_lossy(parts[index + 1]).into_owned();
            index += 2;
            files.push(ChangedFile {
                hunk_count: 0,
                status,
                path,
                old_path: Some(old_path),
                stat: FileStat::Unknown,
            });
        } else if index < parts.len() {
            let path = String::from_utf8_lossy(parts[index]).into_owned();
            index += 1;
            files.push(ChangedFile {
                hunk_count: 0,
                status,
                path,
                old_path: None,
                stat: FileStat::Unknown,
            });
        }
    }
    files
}

pub(super) struct NumstatRow {
    path: String,
    kind: NumKind,
}

#[derive(Clone, Copy)]
enum NumKind {
    Lines { added: u32, removed: u32 },
    Binary,
}

pub(super) fn with_numstat(mut files: Vec<ChangedFile>, numstat: &[u8]) -> Vec<ChangedFile> {
    let rows = parse_numstat(numstat);
    let by_path: HashMap<&str, &NumstatRow> =
        rows.iter().map(|row| (row.path.as_str(), row)).collect();
    for file in &mut files {
        let row = by_path.get(file.path.as_str()).copied();
        file.stat = file_stat(&file.status, row);
    }
    files
}

pub(super) fn file_stat(status: &str, row: Option<&NumstatRow>) -> FileStat {
    match status.chars().next().unwrap_or('?') {
        'R' => FileStat::Renamed,
        'C' => FileStat::Copied,
        _ => match row.map(|row| row.kind) {
            Some(NumKind::Binary) => FileStat::Binary,
            Some(NumKind::Lines { added, removed }) => FileStat::Lines { added, removed },
            None => FileStat::Unknown,
        },
    }
}

pub(super) fn parse_numstat(bytes: &[u8]) -> Vec<NumstatRow> {
    if bytes.contains(&0) {
        parse_numstat_z(bytes)
    } else {
        parse_numstat_lines(bytes)
    }
}

fn parse_numstat_lines(bytes: &[u8]) -> Vec<NumstatRow> {
    let text = String::from_utf8_lossy(bytes);
    let mut rows = Vec::new();
    for line in text.lines() {
        if let Some(row) = numstat_record(line) {
            rows.push(row);
        }
    }
    rows
}

fn parse_numstat_z(bytes: &[u8]) -> Vec<NumstatRow> {
    let mut rows = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (record, next) = split_nul(rest);
        rest = next;
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record);
        let mut parts = text.splitn(3, '\t');
        let Some(added) = parts.next() else {
            continue;
        };
        let Some(removed) = parts.next() else {
            continue;
        };
        let path = parts.next().unwrap_or("");
        let Some(kind) = num_kind(added, removed) else {
            continue;
        };
        if path.is_empty() {
            let (_old, next) = split_nul(rest);
            rest = next;
            let (new_path, next) = split_nul(rest);
            rest = next;
            if new_path.is_empty() {
                continue;
            }
            rows.push(NumstatRow {
                path: String::from_utf8_lossy(new_path).into_owned(),
                kind,
            });
        } else {
            rows.push(NumstatRow {
                path: path.to_owned(),
                kind,
            });
        }
    }
    rows
}

fn numstat_record(line: &str) -> Option<NumstatRow> {
    if line.is_empty() {
        return None;
    }
    let mut parts = line.splitn(3, '\t');
    let added = parts.next()?;
    let removed = parts.next()?;
    let path = parts.next().unwrap_or("").to_owned();
    if path.is_empty() {
        return None;
    }
    Some(NumstatRow {
        path,
        kind: num_kind(added, removed)?,
    })
}

fn num_kind(added: &str, removed: &str) -> Option<NumKind> {
    if added == "-" || removed == "-" {
        return Some(NumKind::Binary);
    }
    Some(NumKind::Lines {
        added: added.parse().ok()?,
        removed: removed.parse().ok()?,
    })
}

fn split_nul(bytes: &[u8]) -> (&[u8], &[u8]) {
    match bytes.iter().position(|byte| *byte == 0) {
        Some(index) => (&bytes[..index], &bytes[index + 1..]),
        None => (bytes, &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::super::FileListMark;
    use super::file_stat;
    use super::parse_name_status_z;
    use super::parse_numstat;

    #[test]
    fn name_status_keeps_both_paths_of_a_rename() {
        let files = parse_name_status_z(b"M\0src/lib.rs\0R100\0old.rs\0new.rs\0");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(files[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[1].path, "new.rs");
        assert_eq!(files[1].status, "R");
    }

    #[test]
    fn numstat_12_3_becomes_plus_12_and_minus_3() {
        let rows = parse_numstat(b"12\t3\tsrc/git.rs");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "src/git.rs");
        assert_eq!(
            file_stat("M", Some(&rows[0])).list_mark(),
            Some(FileListMark::Counts {
                added: "+12".to_owned(),
                removed: "\u{2212}3".to_owned(),
            })
        );

        let binary = parse_numstat(b"-\t-\tassets/logo.png\n");
        assert_eq!(
            file_stat("M", Some(&binary[0])).list_mark(),
            Some(FileListMark::Marker("binary"))
        );
        let dirty_rename = parse_numstat(b"4\t1\told.rs");
        assert_eq!(
            file_stat("R090", Some(&dirty_rename[0])).list_mark(),
            Some(FileListMark::Marker("renamed"))
        );
        assert_eq!(
            file_stat("C100", None).list_mark(),
            Some(FileListMark::Marker("copied"))
        );
    }

    #[test]
    fn nul_numstat_takes_the_new_path_of_a_rename() {
        let bytes = [b"2\t1\t\0old.rs\0new.rs\0".as_slice(), b"5\t0\tsrc/a.rs\0"].concat();
        let rows = parse_numstat(&bytes);
        let paths: Vec<&str> = rows.iter().map(|row| row.path.as_str()).collect();
        assert_eq!(paths, ["new.rs", "src/a.rs"]);
    }
}
