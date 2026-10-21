//! Line and byte arithmetic on a published [`PackedFile`].

use reviewable_model::NONE;
use reviewable_model::PackedFile;

pub(super) fn string_id(file: &PackedFile, name: &str) -> Option<u32> {
    file.strings
        .iter()
        .position(|item| item == name)
        .map(|index| u32::try_from(index).unwrap_or(NONE))
}

pub(super) fn span_hit(spans: &[(u32, u32)], byte: u32) -> bool {
    spans
        .iter()
        .any(|(start, end)| *start <= byte && byte < *end)
}

pub(super) fn line_start(file: &PackedFile, line: u32) -> u32 {
    let index = usize::try_from(line.saturating_sub(1)).unwrap_or(0);
    file.newlines.get(index).copied().unwrap_or(0)
}

pub(super) fn line_limit(file: &PackedFile, line: u32) -> u32 {
    let index = usize::try_from(line.saturating_sub(1)).unwrap_or(0);
    file.newlines
        .get(index + 1)
        .copied()
        .unwrap_or(file.src_len)
}

pub(super) fn byte_on_line(file: &PackedFile, line: u32, column: u32) -> u32 {
    let start = line_start(file, line);
    let end = line_limit(file, line);
    start
        .saturating_add(column)
        .min(end.saturating_sub(1).max(start))
}

pub(super) fn byte_for(file: &PackedFile, line: Option<u32>, column: Option<u32>) -> u32 {
    let Some(line) = line else {
        return 0;
    };
    match column {
        Some(column) => byte_on_line(file, line, column),
        None => {
            let start = line_start(file, line);
            let end = line_limit(file, line);
            if end > start { end - 1 } else { start }
        }
    }
}

pub(super) fn line_of_byte(file: &PackedFile, byte: u32) -> u32 {
    let index = file
        .newlines
        .partition_point(|start| *start <= byte)
        .saturating_sub(1);
    u32::try_from(index).unwrap_or(0).saturating_add(1)
}
