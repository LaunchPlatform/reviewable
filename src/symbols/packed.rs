//! Line and byte arithmetic on a published [`PackedFile`].

use reviewable_model::NONE;
use reviewable_model::PackedFile;

pub(super) fn string_id(file: &PackedFile, name: &str) -> Option<u32> {
    file.strings
        .iter()
        .position(|item| item == name)
        .map(|index| u32::try_from(index).unwrap_or(NONE))
}

/// Only a parsed name may fall back to a repository-wide spelling match.
pub(super) fn identifier_at(file: &PackedFile, byte: u32) -> bool {
    let spans = &file.identifier_spans;
    let past = spans.partition_point(|&(start, _)| start <= byte);
    past > 0 && byte < spans[past - 1].1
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
    if let Some(column) = column {
        byte_on_line(file, line, column)
    } else {
        let start = line_start(file, line);
        let end = line_limit(file, line);
        if end > start { end - 1 } else { start }
    }
}

pub(super) fn line_of_byte(file: &PackedFile, byte: u32) -> u32 {
    let index = file
        .newlines
        .partition_point(|start| *start <= byte)
        .saturating_sub(1);
    u32::try_from(index).unwrap_or(0).saturating_add(1)
}

/// Temporary lookup for many byte positions in one file. A prefix maximum
/// keeps long overlapping spans visible even after a shorter one ends.
pub(super) struct SpanIndex<T>(Vec<SpanEntry<T>>);

struct SpanEntry<T> {
    start: u32,
    end: u32,
    max_end: u32,
    order: usize,
    value: T,
}

impl<T: Copy> SpanIndex<T> {
    pub(super) fn new(spans: impl Iterator<Item = (u32, u32, T)>) -> Self {
        let mut entries: Vec<_> = spans
            .enumerate()
            .map(|(order, (start, end, value))| SpanEntry {
                start,
                end,
                max_end: end,
                order,
                value,
            })
            .collect();
        entries.sort_unstable_by_key(|entry| entry.start);
        let mut max_end = 0;
        for entry in &mut entries {
            max_end = max_end.max(entry.end);
            entry.max_end = max_end;
        }
        Self(entries)
    }

    fn covering(&self, byte: u32) -> impl Iterator<Item = &SpanEntry<T>> {
        let first = self.0.partition_point(|entry| entry.max_end <= byte);
        self.0[first..]
            .iter()
            .take_while(move |entry| entry.start <= byte)
            .filter(move |entry| byte < entry.end)
    }

    pub(super) fn first(&self, byte: u32) -> Option<T> {
        Some(self.covering(byte).min_by_key(|entry| entry.order)?.value)
    }

    pub(super) fn tightest(&self, byte: u32) -> Option<T> {
        Some(
            self.covering(byte)
                .min_by_key(|entry| (entry.end - entry.start, entry.order))?
                .value,
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn overlapping_spans_retain_source_order_and_exclusive_ends() {
        let spans =
            super::SpanIndex::new([(4, 20, "outer"), (5, 8, "inner"), (3, 6, "tie")].into_iter());
        assert_eq!(spans.first(5), Some("outer"));
        assert_eq!(spans.tightest(5), Some("inner"));
        assert_eq!(spans.tightest(8), Some("outer"));
        assert_eq!(spans.first(20), None);
    }
}
