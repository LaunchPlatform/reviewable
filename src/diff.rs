//! Unified diff text from `git diff`, split into rows for both views.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

mod intraline;
pub(crate) use intraline::{Intraline, changes as word_changes, word_pairs};

const CANCEL_STRIDE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Context,
    Added,
    Removed,
    /// Git's `@@` function context. Not a changed line.
    HunkHeader,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffLine {
    pub(crate) kind: LineKind,
    pub(crate) old_no: Option<u32>,
    pub(crate) new_no: Option<u32>,
    pub(crate) text: String,
    /// True on the first line following a label-less `@@` hunk header so split-row
    /// pairing and hunk region extraction stay synchronized with `parse_unified`.
    pub(crate) hunk_break: bool,
}

/// Source ownership is independent of layout, including deletions in Unified.
#[derive(Hash, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceSide {
    Before,
    After,
}

impl SourceSide {
    pub(crate) const fn is_before(self) -> bool {
        matches!(self, Self::Before)
    }
}

/// Direction hint when snapping a line number onto the closest line present on one diff side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineStepDir {
    Forward,
    Backward,
    Nearest,
}

/// How far [`split_row_line_for_side`] may scan when `row_index` lacks a line on `side`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanScope {
    /// Stop outward scanning at `@@` hunk headers so a hunk never borrows a line from another section.
    HunkSection,
    /// Scan across the whole split table.
    WholeFile,
}

/// Up to three present neighbor lines above and below a cursor on one diff side, plus the side's
/// first present line (`min_line`). Lets the Line-mode HUD skip `@@` gaps accurately without
/// allocating a full line list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DiffLineWindow {
    /// Zero-based position and total among present lines, excluding gaps between hunks.
    pub(crate) index: Option<usize>,
    pub(crate) count: usize,
    pub(crate) min_line: u32,
    pub(crate) above: [u32; 3],
    pub(crate) above_len: usize,
    pub(crate) more_above: bool,
    pub(crate) below: [u32; 3],
    pub(crate) below_len: usize,
    pub(crate) more_below: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SplitRow {
    pub(crate) left_kind: Option<LineKind>,
    pub(crate) left_no: Option<u32>,
    pub(crate) left_text: Option<String>,
    pub(crate) right_kind: Option<LineKind>,
    pub(crate) right_no: Option<u32>,
    pub(crate) right_text: Option<String>,
}

impl SplitRow {
    pub(crate) const fn line_no(&self, side: SourceSide) -> Option<u32> {
        match side {
            SourceSide::Before => self.left_no,
            SourceSide::After => self.right_no,
        }
    }
}

/// Line number on `side` at `row_index`, or on the closest neighboring split row that has one
/// within `scope`. Returns `None` when `side` has no lines within `scope` (for example, the left
/// side of a newly added file or a deletion-only `@@` section).
pub(crate) fn split_row_line_for_side(
    rows: &[SplitRow],
    row_index: usize,
    side: SourceSide,
    scope: ScanScope,
) -> Option<u32> {
    if rows.is_empty() {
        return None;
    }
    let start = row_index.min(rows.len() - 1);
    if let Some(exact) = rows[start].line_no(side) {
        return Some(exact);
    }
    let stop_at_hunk = scope == ScanScope::HunkSection;
    let is_hunk = |row: &SplitRow| row.left_kind == Some(LineKind::HunkHeader);
    let mut forward_open = true;
    let mut backward_open = !(stop_at_hunk && is_hunk(&rows[start]));
    let max_dist = start.max((rows.len() - 1).saturating_sub(start));
    for dist in 1..=max_dist {
        if forward_open {
            if let Some(row) = rows.get(start + dist) {
                if stop_at_hunk && is_hunk(row) {
                    forward_open = false;
                } else if let Some(no) = row.line_no(side) {
                    return Some(no);
                }
            } else {
                forward_open = false;
            }
        }
        if backward_open {
            if let Some(prev) = start.checked_sub(dist) {
                let row = &rows[prev];
                if stop_at_hunk && is_hunk(row) {
                    backward_open = false;
                } else if let Some(no) = row.line_no(side) {
                    return Some(no);
                }
            } else {
                backward_open = false;
            }
        }
        if !forward_open && !backward_open {
            break;
        }
    }
    None
}

/// Present neighbor window around `target` on `side` of `parsed`, or `None` when `side` is empty.
pub(crate) fn diff_side_line_window(
    parsed: &ParsedDiff,
    target: u32,
    side: SourceSide,
) -> Option<DiffLineWindow> {
    let mut index = None;
    let mut count = 0;
    let mut min_line: Option<u32> = None;
    let mut above = [0u32; 3];
    let mut above_len = 0usize;
    let mut more_above = false;
    let mut below = [0u32; 3];
    let mut below_len = 0usize;
    let mut more_below = false;
    for no in parsed.rows.iter().filter_map(|row| row.line_no(side)) {
        min_line = Some(min_line.map_or(no, |m| m.min(no)));
        if no == target {
            index = Some(count);
        }
        count += 1;
        if no < target {
            if above_len < 3 {
                above[above_len] = no;
                above_len += 1;
            } else {
                more_above = true;
                above[0] = above[1];
                above[1] = above[2];
                above[2] = no;
            }
        } else if no > target {
            if below_len < 3 {
                below[below_len] = no;
                below_len += 1;
            } else {
                more_below = true;
            }
        }
    }
    let min_line = min_line?;
    Some(DiffLineWindow {
        index,
        count,
        min_line,
        above,
        above_len,
        more_above,
        below,
        below_len,
        more_below,
    })
}

/// Highest source line number present on `side` of `parsed`, or `None` when `side` is empty.
pub(crate) fn diff_side_max_line(parsed: &ParsedDiff, side: SourceSide) -> Option<u32> {
    parsed
        .lines
        .iter()
        .filter_map(|line| match side {
            SourceSide::Before => line.old_no,
            SourceSide::After => line.new_no,
        })
        .max()
}

/// True when `parsed` contains a painted split row carrying `line` on `side`.
pub(crate) fn diff_side_has_line(parsed: &ParsedDiff, line: u32, side: SourceSide) -> bool {
    parsed
        .rows
        .iter()
        .any(|row| row.line_no(side) == Some(line))
}

/// Nearest source line number present on `side` of `parsed` to `target`.
pub(crate) fn diff_side_nearest_line(
    parsed: &ParsedDiff,
    target: u32,
    side: SourceSide,
) -> Option<u32> {
    parsed
        .rows
        .iter()
        .filter_map(|row| row.line_no(side))
        .min_by_key(|no| no.abs_diff(target))
}

/// Resolves `target` to a line present on `side` of `parsed`, stepping across `@@` gaps in
/// `dir` when the diff is not contiguous.
pub(crate) fn diff_side_snap_line(
    parsed: &ParsedDiff,
    target: u32,
    side: SourceSide,
    dir: LineStepDir,
) -> Option<u32> {
    if diff_side_has_line(parsed, target, side) {
        return Some(target);
    }
    match dir {
        LineStepDir::Forward => parsed
            .rows
            .iter()
            .filter_map(|row| row.line_no(side))
            .filter(|no| *no >= target)
            .min()
            .or_else(|| diff_side_nearest_line(parsed, target, side)),
        LineStepDir::Backward => parsed
            .rows
            .iter()
            .filter_map(|row| row.line_no(side))
            .filter(|no| *no <= target)
            .max()
            .or_else(|| diff_side_nearest_line(parsed, target, side)),
        LineStepDir::Nearest => diff_side_nearest_line(parsed, target, side),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RevisionText {
    pub old: Option<std::sync::Arc<crate::highlight::Blob>>,
    pub new: Option<std::sync::Arc<crate::highlight::Blob>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedDiff {
    pub(crate) intraline: std::sync::Arc<Intraline>,
    pub(crate) sources: Option<RevisionText>,
    pub(crate) lines: Vec<DiffLine>,
    pub(crate) rows: Vec<SplitRow>,
    pub(crate) binary: bool,
    pub(crate) note: Option<&'static str>,
}

/// Sentence shown when the center has nothing to draw. `None` when text lines exist.
pub(crate) fn empty_diff_message(parsed: &ParsedDiff) -> Option<String> {
    if parsed.binary || (parsed.lines.is_empty() && parsed.rows.is_empty()) {
        Some(
            parsed
                .note
                .unwrap_or("No text changes in this file.")
                .to_owned(),
        )
    } else {
        None
    }
}

/// Git's own binary notice, not a source line that happens to mention one.
///
/// A full-file diff keeps every line, so a Rust file that contains
/// `Binary files … differ` or `GIT binary patch` is still text. Those notices
/// are whole lines. A changed line is prefixed with `+`, `-`, or a space.
fn git_binary_marker(line: &str) -> bool {
    let line = line.trim_end_matches('\r');
    line == "GIT binary patch" || (line.starts_with("Binary files ") && line.ends_with(" differ"))
}

/// Parse `git diff` unified output. Non-hunk headers are ignored.
pub(crate) fn parse_unified(diff: &str) -> ParsedDiff {
    parse_unified_cancellable(diff, &AtomicBool::new(false))
}

pub(crate) fn parse_unified_cancellable(diff: &str, cancel: &AtomicBool) -> ParsedDiff {
    let mut parsed = parse_rows(diff);
    parsed.intraline = Intraline::new(&parsed.rows, cancel).into();
    parsed
}

/// Review range indexing needs only source coordinates, without text comparisons.
pub(crate) fn parse_rows(diff: &str) -> ParsedDiff {
    let binary = diff.lines().any(git_binary_marker);
    let truncated = diff.contains("[diff truncated]");
    let mut note = None;
    if binary {
        note = Some("Binary file. No text diff.");
    } else if truncated {
        note = Some("This diff was shortened.");
    }

    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut pending_del = Vec::new();
    let mut pending_add = Vec::new();
    let mut in_hunk = false;
    let mut starts_hunk = false;
    let mut old_no = 1u32;
    let mut new_no = 1u32;

    for raw in diff.split('\n') {
        let line = raw.trim_end_matches('\r');
        if let Some((old_start, new_start, label)) = hunk_header(line) {
            flush(&mut pending_del, &mut pending_add, &mut rows);
            old_no = old_start;
            new_no = new_start;
            in_hunk = true;
            if label.is_empty() {
                starts_hunk = true;
            } else {
                starts_hunk = false;
                push_hunk(&mut lines, &mut rows, label);
            }
            continue;
        }
        if line.starts_with("diff --git ") {
            flush(&mut pending_del, &mut pending_add, &mut rows);
            in_hunk = false;
            starts_hunk = false;
            continue;
        }
        if !in_hunk || line.is_empty() || line.starts_with('\\') {
            continue;
        }
        let (prefix, text) = split_prefix(line);
        match prefix {
            '+' => {
                let added = DiffLine {
                    kind: LineKind::Added,
                    old_no: None,
                    new_no: Some(new_no),
                    text: text.to_owned(),
                    hunk_break: std::mem::take(&mut starts_hunk),
                };
                lines.push(added.clone());
                pending_add.push(added);
                new_no = new_no.saturating_add(1);
            }
            '-' => {
                if !pending_add.is_empty() {
                    flush(&mut pending_del, &mut pending_add, &mut rows);
                }
                let removed = DiffLine {
                    kind: LineKind::Removed,
                    old_no: Some(old_no),
                    new_no: None,
                    text: text.to_owned(),
                    hunk_break: std::mem::take(&mut starts_hunk),
                };
                lines.push(removed.clone());
                pending_del.push(removed);
                old_no = old_no.saturating_add(1);
            }
            ' ' => {
                flush(&mut pending_del, &mut pending_add, &mut rows);
                lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    text: text.to_owned(),
                    hunk_break: std::mem::take(&mut starts_hunk),
                });
                push_context_row(&mut rows, old_no, new_no, text);
                old_no = old_no.saturating_add(1);
                new_no = new_no.saturating_add(1);
            }
            _ => {
                flush(&mut pending_del, &mut pending_add, &mut rows);
                in_hunk = false;
                starts_hunk = false;
            }
        }
    }
    flush(&mut pending_del, &mut pending_add, &mut rows);

    ParsedDiff {
        intraline: std::sync::Arc::default(),
        sources: None,
        lines,
        rows,
        binary,
        note,
    }
}

fn push_context_row(rows: &mut Vec<SplitRow>, old_no: u32, new_no: u32, text: &str) {
    rows.push(SplitRow {
        left_kind: Some(LineKind::Context),
        left_no: Some(old_no),
        left_text: Some(text.to_owned()),
        right_kind: Some(LineKind::Context),
        right_no: Some(new_no),
        right_text: Some(text.to_owned()),
    });
}

fn push_hunk(lines: &mut Vec<DiffLine>, rows: &mut Vec<SplitRow>, label: &str) {
    lines.push(DiffLine {
        kind: LineKind::HunkHeader,
        old_no: None,
        new_no: None,
        text: label.to_owned(),
        hunk_break: false,
    });
    rows.push(SplitRow {
        left_kind: Some(LineKind::HunkHeader),
        left_no: None,
        left_text: Some(label.to_owned()),
        right_kind: Some(LineKind::HunkHeader),
        right_no: None,
        right_text: Some(label.to_owned()),
    });
}

fn flush(dels: &mut Vec<DiffLine>, adds: &mut Vec<DiffLine>, rows: &mut Vec<SplitRow>) {
    let count = dels.len().max(adds.len());
    for index in 0..count {
        let left = dels.get(index);
        let right = adds.get(index);
        rows.push(SplitRow {
            left_kind: left.map(|line| line.kind),
            left_no: left.and_then(|line| line.old_no),
            left_text: left.map(|line| line.text.clone()),
            right_kind: right.map(|line| line.kind),
            right_no: right.and_then(|line| line.new_no),
            right_text: right.map(|line| line.text.clone()),
        });
    }
    dels.clear();
    adds.clear();
}

fn split_prefix(line: &str) -> (char, &str) {
    let mut chars = line.chars();
    let Some(prefix) = chars.next() else {
        return (' ', "");
    };
    (prefix, chars.as_str())
}

/// `@@ -old[,count] +new[,count] @@ optional function context`.
fn hunk_header(line: &str) -> Option<(u32, u32, &str)> {
    let rest = line.strip_prefix("@@ ")?;
    let (coords, after) = rest.split_once("@@")?;
    let mut parts = coords.split_whitespace();
    let old_start = parse_hunk_start(parts.next()?.strip_prefix('-')?)?;
    let new_start = parse_hunk_start(parts.next()?.strip_prefix('+')?)?;
    Some((old_start, new_start, after.trim()))
}

fn parse_hunk_start(value: &str) -> Option<u32> {
    let head = value.split_once(',').map_or(value, |(head, _)| head);
    head.parse().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HunkMark {
    pub(crate) label: String,
    pub(crate) anchor_line: u32,
    /// Inclusive source lines, excluding context and empty-side display anchors.
    pub(crate) removed: Option<(u32, u32)>,
    pub(crate) added: Option<(u32, u32)>,
    /// Address of this hunk in the view that owns the diff. Empty until the
    /// window knows the commit. The form is `reviewable://…#L<line>`.
    /// Scrolling uses [`HunkMark::unified_row`] or [`HunkMark::split_row`].
    pub(crate) address: String,
    /// 0-based first row in the unified column. Pure deletions are not rows there,
    /// so this is the review row the hunk is drawn against.
    pub(crate) unified_row: usize,
    /// 0-based last (inclusive) row in the unified column for this edit region.
    pub(crate) unified_end_row: usize,
    /// 0-based first row in the split view, which still shows deletions.
    pub(crate) split_row: usize,
    /// 0-based last (inclusive) row in the split view for this edit region.
    pub(crate) split_end_row: usize,
}

/// Full edit-region geometry for one [`HunkMark`], used by hunk navigation and the mini-map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HunkRegion {
    pub(crate) mark: HunkMark,
    /// Number of added lines in this region.
    pub(crate) added_lines: usize,
    /// Number of removed lines in this region.
    pub(crate) removed_lines: usize,
    /// First 0-based row in [`UnifiedModel::rows`] anchored to this region.
    pub(crate) unified_start: usize,
    /// Number of rows occupied in [`UnifiedModel::rows`] (`0` for pure deletions).
    pub(crate) unified_len: usize,
    /// First 0-based row in [`ParsedDiff::rows`] with a deletion on the left pane.
    pub(crate) split_left_start: Option<usize>,
    /// Row span on the left split pane covering this region's deletions (`0` when none).
    pub(crate) split_left_len: usize,
    /// First old-side source line number among this region's deletions.
    pub(crate) split_left_line: Option<u32>,
    /// First 0-based row in [`ParsedDiff::rows`] with an addition on the right pane.
    pub(crate) split_right_start: Option<usize>,
    /// Row span on the right split pane covering this region's additions (`0` when none).
    pub(crate) split_right_len: usize,
    /// First new-side source line number among this region's additions.
    pub(crate) split_right_line: Option<u32>,
}

#[cfg(test)]
pub(crate) fn hunk_regions(lines: &[DiffLine]) -> Vec<HunkRegion> {
    let never_cancel = AtomicBool::new(false);
    hunk_regions_cancellable(lines, &never_cancel, &mut || {}).unwrap_or_default()
}

/// One hunk per edit region, with line counts and row spans in both diff views.
///
/// An edit region is a run of added and removed lines. Unchanged lines between
/// runs are not part of the run, so a full-file diff is not one hunk just
/// because its line numbers stay continuous. `mark.anchor_line` is the new side of the
/// first changed line, or the old side when the region only removes lines.
/// A header section that contains no edits still counts as one hunk at its
/// first source line. The rows are indexes into the painted columns, not
/// `line - 1`.
pub(crate) fn hunk_regions_cancellable<T: FnMut()>(
    lines: &[DiffLine],
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<Vec<HunkRegion>> {
    let rows = visible_rows_cancellable(lines, cancel, on_tick)?;
    let mut build = HunkBuild {
        regions: Vec::new(),
        rows,
        last_new: None,
        last_old: None,
        pending_label: None,
        region: ChangeRegion::Outside,
        section_had_change: false,
        context_only: None,
    };
    for (index, line) in lines.iter().enumerate() {
        if index % CANCEL_STRIDE == 0 {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            on_tick();
        }
        if line.kind == LineKind::HunkHeader {
            build.begin_header(lines, line.text.clone());
            continue;
        }
        let Some(number) = line.new_no.or(line.old_no) else {
            continue;
        };
        let broken = line.hunk_break || build.number_break(line);
        if matches!(line.kind, LineKind::Added | LineKind::Removed) {
            let paired_with_removed = build.region == ChangeRegion::RemovedOnly
                && line.new_no.is_some()
                && build
                    .regions
                    .last()
                    .is_some_and(|last| last.mark.split_row == build.rows.split_row[index]);
            if paired_with_removed && let Some(new_no) = line.new_no {
                if let Some(last) = build.regions.last_mut() {
                    last.mark.anchor_line = new_no;
                }
                build.region = ChangeRegion::HasNew;
                build.extend_last(index, line);
            } else if build.region == ChangeRegion::Outside
                || broken
                || (build.region == ChangeRegion::RemovedOnly && line.new_no.is_some())
            {
                build.context_only = None;
                build.push_at(index, number);
                if broken {
                    if line.kind == LineKind::Removed {
                        build.last_new = None;
                    } else {
                        build.last_old = None;
                    }
                }
                build.region = if line.new_no.is_some() {
                    ChangeRegion::HasNew
                } else {
                    ChangeRegion::RemovedOnly
                };
                build.section_had_change = true;
                build.extend_last(index, line);
            } else {
                build.extend_last(index, line);
            }
        } else if line.kind == LineKind::Context {
            build.region = ChangeRegion::Outside;
            if broken && !build.section_had_change {
                build.flush_context_only(lines);
            }
            if !build.section_had_change && build.context_only.is_none() {
                build.context_only = Some(index);
            }
        }
        build.note_numbers(line);
    }
    build.flush_context_only(lines);
    Some(build.regions)
}

/// One hunk per edit region, plus the visible row in each diff view.
#[cfg(test)]
pub(crate) fn hunk_marks(lines: &[DiffLine]) -> Vec<HunkMark> {
    hunk_regions(lines)
        .into_iter()
        .map(|region| region.mark)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChangeRegion {
    Outside,
    RemovedOnly,
    HasNew,
}

struct HunkBuild {
    regions: Vec<HunkRegion>,
    rows: VisibleRows,
    last_new: Option<u32>,
    last_old: Option<u32>,
    pending_label: Option<String>,
    region: ChangeRegion,
    section_had_change: bool,
    /// First unchanged line of a header section that has no edits yet.
    context_only: Option<usize>,
}

impl HunkBuild {
    fn begin_header(&mut self, lines: &[DiffLine], label: String) {
        self.flush_context_only(lines);
        self.pending_label = Some(label);
        self.region = ChangeRegion::Outside;
        self.section_had_change = false;
        self.context_only = None;
        self.last_new = None;
        self.last_old = None;
    }

    fn number_break(&self, line: &DiffLine) -> bool {
        let new_break = line
            .new_no
            .is_some_and(|next| self.last_new.is_some_and(|prev| next != prev + 1));
        let old_break = line
            .old_no
            .is_some_and(|next| self.last_old.is_some_and(|prev| next != prev + 1));
        new_break || old_break
    }

    fn note_numbers(&mut self, line: &DiffLine) {
        if let Some(next) = line.new_no {
            self.last_new = Some(next);
        }
        if let Some(next) = line.old_no {
            self.last_old = Some(next);
        }
    }

    fn push_at(&mut self, index: usize, line: u32) {
        let unified_row = self.rows.unified_row[index];
        let split_row = self.rows.split_row[index];
        self.regions.push(HunkRegion {
            mark: HunkMark {
                label: self.pending_label.take().unwrap_or_default(),
                anchor_line: line,
                address: String::new(),
                removed: None,
                added: None,
                unified_row,
                unified_end_row: unified_row,
                split_row,
                split_end_row: split_row,
            },
            added_lines: 0,
            removed_lines: 0,
            unified_start: unified_row,
            unified_len: 0,
            split_left_start: None,
            split_left_len: 0,
            split_left_line: None,
            split_right_start: None,
            split_right_len: 0,
            split_right_line: None,
        });
    }

    fn extend_last(&mut self, index: usize, line: &DiffLine) {
        let Some(region) = self.regions.last_mut() else {
            return;
        };
        let u_row = self.rows.unified_row[index];
        let s_row = self.rows.split_row[index];
        region.mark.unified_row = region.mark.unified_row.min(u_row);
        region.mark.unified_end_row = region.mark.unified_end_row.max(u_row);
        region.mark.split_row = region.mark.split_row.min(s_row);
        region.mark.split_end_row = region.mark.split_end_row.max(s_row);
        match line.kind {
            LineKind::Added => {
                if region.added_lines == 0 {
                    region.unified_start = u_row;
                    region.unified_len = 1;
                    region.split_right_line = line.new_no;
                } else {
                    let prev_end = region.unified_start + region.unified_len;
                    let start = region.unified_start.min(u_row);
                    let end = prev_end.max(u_row + 1);
                    region.unified_start = start;
                    region.unified_len = end - start;
                }
                region.mark.added = region.split_right_line.zip(line.new_no);
                region.added_lines += 1;
                extend_span(
                    &mut region.split_right_start,
                    &mut region.split_right_len,
                    s_row,
                );
            }
            LineKind::Removed => {
                if region.removed_lines == 0 {
                    region.split_left_line = line.old_no;
                }
                region.mark.removed = region.split_left_line.zip(line.old_no);
                region.removed_lines += 1;
                extend_span(
                    &mut region.split_left_start,
                    &mut region.split_left_len,
                    s_row,
                );
            }
            LineKind::Context | LineKind::HunkHeader => {}
        }
    }

    fn flush_context_only(&mut self, lines: &[DiffLine]) {
        if self.section_had_change {
            self.context_only = None;
            return;
        }
        let Some(index) = self.context_only.take() else {
            return;
        };
        let Some(number) = lines[index].new_no.or(lines[index].old_no) else {
            return;
        };
        self.push_at(index, number);
        if let Some(region) = self.regions.last_mut() {
            region.unified_len = 1;
        }
    }
}

fn extend_span(start: &mut Option<usize>, len: &mut usize, row: usize) {
    match *start {
        None => {
            *start = Some(row);
            *len = 1;
        }
        Some(prev_start) => {
            let prev_end = prev_start + *len;
            let next_start = prev_start.min(row);
            let next_end = prev_end.max(row + 1);
            *start = Some(next_start);
            *len = next_end - next_start;
        }
    }
}

/// Next hunk in file order, preferring `current_index` over `current_line` so
/// duplicate `mark.anchor_line` values still advance and wrap cleanly.
#[cfg(test)]
fn next_hunk_at(
    marks: &[HunkMark],
    current_index: Option<usize>,
    current_line: u32,
) -> Option<(usize, &HunkMark)> {
    if marks.is_empty() {
        return None;
    }
    if let Some(index) = current_index
        .filter(|index| *index < marks.len())
        .or_else(|| {
            marks
                .iter()
                .position(|mark| mark.anchor_line == current_line)
        })
    {
        let next = (index + 1) % marks.len();
        return marks.get(next).map(|mark| (next, mark));
    }
    if current_line == 0 {
        return marks.first().map(|mark| (0, mark));
    }
    marks
        .iter()
        .enumerate()
        .find(|(_, mark)| mark.anchor_line > current_line)
        .or_else(|| marks.first().map(|mark| (0, mark)))
}

/// Previous hunk in file order, preferring `current_index` over `current_line`.
#[cfg(test)]
fn prev_hunk_at(
    marks: &[HunkMark],
    current_index: Option<usize>,
    current_line: u32,
) -> Option<(usize, &HunkMark)> {
    let index = current_index
        .filter(|index| *index < marks.len())
        .or_else(|| {
            marks
                .iter()
                .position(|mark| mark.anchor_line == current_line)
        })?;
    let prev = if index == 0 {
        marks.len() - 1
    } else {
        index - 1
    };
    marks.get(prev).map(|mark| (prev, mark))
}

/// Next hunk in file order. `current` is that hunk's source line, or `0`
/// when none is selected. The last hunk wraps to the first. One hunk stays
/// there. A later deletion can have a smaller line number than an earlier
/// insertion, so the walk follows the marks, not the numbers.
#[cfg(test)]
pub(crate) fn next_hunk(marks: &[HunkMark], current: u32) -> Option<&HunkMark> {
    next_hunk_at(marks, None, current).map(|(_, mark)| mark)
}

/// Previous hunk in file order. The first hunk wraps to the last. One hunk
/// stays there. `None` when `current` is not one of the marks.
#[cfg(test)]
pub(crate) fn prev_hunk(marks: &[HunkMark], current: u32) -> Option<&HunkMark> {
    prev_hunk_at(marks, None, current).map(|(_, mark)| mark)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffLayout {
    Unified,
    Split,
}

/// 1-based first viewport row for the scroller. This is not the source line.
pub(crate) fn hunk_scroll_row(mark: &HunkMark, layout: DiffLayout) -> u32 {
    let row = match layout {
        DiffLayout::Split => mark.split_row,
        DiffLayout::Unified => mark.unified_row,
    };
    u32::try_from(row).unwrap_or(u32::MAX).saturating_add(1)
}

/// 1-based inclusive end viewport row for the scroller, spanning the full edit region.
pub(crate) fn hunk_scroll_end_row(mark: &HunkMark, layout: DiffLayout) -> u32 {
    let row = match layout {
        DiffLayout::Split => mark.split_end_row,
        DiffLayout::Unified => mark.unified_end_row,
    };
    u32::try_from(row).unwrap_or(u32::MAX).saturating_add(1)
}

struct VisibleRows {
    unified_row: Vec<usize>,
    split_row: Vec<usize>,
}

struct RowCursor {
    split_len: usize,
    pending_del: Vec<usize>,
    pending_add: Vec<usize>,
    unified_len: usize,
    pending_unified: Vec<usize>,
    last_review: Option<usize>,
    last_hunk: Option<usize>,
    unified_row: Vec<usize>,
    split_row: Vec<usize>,
}

impl RowCursor {
    fn new(len: usize) -> Self {
        Self {
            split_len: 0,
            pending_del: Vec::new(),
            pending_add: Vec::new(),
            unified_len: 0,
            pending_unified: Vec::new(),
            last_review: None,
            last_hunk: None,
            unified_row: vec![0; len],
            split_row: vec![0; len],
        }
    }

    fn flush_split(&mut self) {
        let count = self.pending_del.len().max(self.pending_add.len());
        for index in 0..count {
            let row = self.split_len + index;
            if let Some(&line) = self.pending_del.get(index) {
                self.split_row[line] = row;
            }
            if let Some(&line) = self.pending_add.get(index) {
                self.split_row[line] = row;
            }
        }
        self.split_len += count;
        self.pending_del.clear();
        self.pending_add.clear();
    }

    fn place_unified(&mut self, row: usize) {
        for line in self.pending_unified.drain(..) {
            self.unified_row[line] = row;
        }
    }

    /// At a hunk boundary keep any pending mark in the preceding hunk.
    fn place_on_previous(&mut self) {
        if self.pending_unified.is_empty() {
            return;
        }
        if let Some(row) = self.last_review.or(self.last_hunk) {
            self.place_unified(row);
        }
    }

    fn finish(&mut self) {
        self.flush_split();
        // Match the unnumbered trailing row in unified_model_cancellable.
        if self.pending_unified.is_empty() {
            return;
        }
        let row = self.unified_len;
        self.unified_len += 1;
        self.place_unified(row);
    }
}

/// Viewport row of every diff line. Unified omits pure deletions and anchors
/// them on the review row that draws their gutter mark.
fn visible_rows_cancellable<T: FnMut()>(
    lines: &[DiffLine],
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<VisibleRows> {
    let mut cursor = RowCursor::new(lines.len());
    for (index, line) in lines.iter().enumerate() {
        if index % CANCEL_STRIDE == 0 {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            on_tick();
        }
        if line.hunk_break {
            cursor.flush_split();
        }
        match line.kind {
            LineKind::HunkHeader => {
                cursor.flush_split();
                cursor.place_on_previous();
                cursor.unified_row[index] = cursor.unified_len;
                cursor.split_row[index] = cursor.split_len;
                cursor.last_hunk = Some(cursor.unified_len);
                cursor.unified_len += 1;
                cursor.split_len += 1;
            }
            LineKind::Removed => {
                if !cursor.pending_add.is_empty() {
                    cursor.flush_split();
                }
                cursor.pending_del.push(index);
                cursor.pending_unified.push(index);
            }
            LineKind::Added => {
                let row = cursor.unified_len;
                cursor.unified_row[index] = row;
                cursor.unified_len += 1;
                cursor.place_unified(row);
                cursor.last_review = Some(row);
                cursor.pending_add.push(index);
            }
            LineKind::Context => {
                cursor.flush_split();
                let row = cursor.unified_len;
                cursor.unified_row[index] = row;
                cursor.split_row[index] = cursor.split_len;
                cursor.unified_len += 1;
                cursor.split_len += 1;
                cursor.place_unified(row);
                cursor.last_review = Some(row);
            }
        }
    }
    cursor.finish();
    Some(VisibleRows {
        unified_row: cursor.unified_row,
        split_row: cursor.split_row,
    })
}

/// One removed line carried by a gutter mark. It is not a row in the unified column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeletedLine {
    pub(crate) old_no: Option<u32>,
    pub(crate) text: String,
}

/// A run of deletions drawn in the unified gutter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeletionMark {
    /// Index into [`UnifiedModel::rows`].
    pub(crate) row: usize,
    /// New-side line number of that row, when it has one.
    pub(crate) anchor: Option<u32>,
    pub(crate) lines: Vec<DeletedLine>,
}

/// One row of the unified column: context, an addition, or a hunk header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnifiedRow {
    pub(crate) kind: LineKind,
    pub(crate) old_no: Option<u32>,
    pub(crate) new_no: Option<u32>,
    pub(crate) text: String,
    /// Indexes into [`UnifiedModel::marks`] drawn in this row's gutter.
    pub(crate) marks: Vec<usize>,
}

/// After rows plus the deletion marks that sit in the gutter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnifiedModel {
    pub(crate) rows: Vec<UnifiedRow>,
    pub(crate) marks: Vec<DeletionMark>,
    /// Maximum number of deletion marks attached to a single row.
    pub(crate) max_row_marks: usize,
    /// Longest run of deleted lines in any mark.
    pub(crate) max_deleted_run: usize,
}

impl UnifiedModel {
    /// A trailing deletion has a gutter target but contributes no source text.
    pub(crate) fn source_rows(&self) -> &[UnifiedRow] {
        match self.rows.as_slice() {
            [source @ .., last]
                if last.kind == LineKind::Context
                    && last.new_no.is_none()
                    && last.old_no.is_none()
                    && !last.marks.is_empty() =>
            {
                source
            }
            rows => rows,
        }
    }
}

/// Where a pointer press landed relative to the open deletion frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeletionClick {
    /// Gutter mark `usize` (an index into [`UnifiedModel::marks`]).
    Mark(usize),
    /// Inside the floating frame.
    InsideFrame,
    /// Anywhere else.
    Outside,
}

/// Unified column for `lines`. Deleted lines are omitted. Each contiguous run
/// becomes one gutter mark on the After line after the gap. At the end
/// of the diff an unnumbered row holds the trailing mark.
pub(crate) fn unified_model(lines: &[DiffLine]) -> UnifiedModel {
    let never_cancel = AtomicBool::new(false);
    unified_model_cancellable(lines, &never_cancel, &mut || {}).unwrap_or(UnifiedModel {
        rows: Vec::new(),
        marks: Vec::new(),
        max_row_marks: 0,
        max_deleted_run: 0,
    })
}

/// Cancellable variant of [`unified_model`] for background workers.
pub(crate) fn unified_model_cancellable<T: FnMut()>(
    lines: &[DiffLine],
    cancel: &AtomicBool,
    on_tick: &mut T,
) -> Option<UnifiedModel> {
    let mut rows = Vec::new();
    let mut marks = Vec::new();
    let mut pending = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index % CANCEL_STRIDE == 0 {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            on_tick();
        }
        match line.kind {
            LineKind::Removed => pending.push(DeletedLine {
                old_no: line.old_no,
                text: line.text.clone(),
            }),
            LineKind::HunkHeader => {
                place_pending(&mut pending, &mut rows, &mut marks, None);
                rows.push(UnifiedRow {
                    kind: LineKind::HunkHeader,
                    old_no: None,
                    new_no: None,
                    text: line.text.clone(),
                    marks: Vec::new(),
                });
            }
            LineKind::Context | LineKind::Added => {
                let row = rows.len();
                rows.push(UnifiedRow {
                    kind: line.kind,
                    old_no: line.old_no,
                    new_no: line.new_no,
                    text: line.text.clone(),
                    marks: Vec::new(),
                });
                place_pending(&mut pending, &mut rows, &mut marks, Some(row));
            }
        }
    }
    if !pending.is_empty() {
        let row = rows.len();
        let index = marks.len();
        rows.push(UnifiedRow {
            kind: LineKind::Context,
            old_no: None,
            new_no: None,
            text: String::new(),
            marks: vec![index],
        });
        marks.push(DeletionMark {
            row,
            anchor: None,
            lines: pending,
        });
    }
    let max_row_marks = rows.iter().map(|row| row.marks.len()).max().unwrap_or(0);
    let max_deleted_run = marks.iter().map(|mark| mark.lines.len()).max().unwrap_or(0);
    Some(UnifiedModel {
        rows,
        marks,
        max_row_marks,
        max_deleted_run,
    })
}

/// Row to reveal for a After line, or for a deleted line's old number.
pub(crate) fn unified_row_for_line(model: &UnifiedModel, line: u32) -> Option<usize> {
    if let Some(index) = model.rows.iter().position(|row| row.new_no == Some(line)) {
        return Some(index);
    }
    if let Some(mark) = model.marks.iter().find(|mark| {
        mark.lines
            .iter()
            .any(|deleted| deleted.old_no == Some(line))
    }) {
        return Some(mark.row);
    }
    model.rows.iter().position(|row| row.old_no == Some(line))
}

/// Gutter cue for a deletion mark. Three deleted lines read as `−3`.
pub(crate) fn deletion_mark_label(count: usize) -> String {
    format!("\u{2212}{count}")
}

/// Open or close the floating frame. One mark is open at a time.
///
/// Clicking the open mark closes it. Clicking another mark switches to that
/// mark. A press inside the frame leaves it open. A press anywhere else closes it.
pub(crate) fn deletion_click(open: &mut Option<usize>, target: DeletionClick) {
    match target {
        DeletionClick::Mark(index) => {
            *open = if *open == Some(index) {
                None
            } else {
                Some(index)
            };
        }
        DeletionClick::InsideFrame => {}
        DeletionClick::Outside => *open = None,
    }
}

fn place_pending(
    pending: &mut Vec<DeletedLine>,
    rows: &mut [UnifiedRow],
    marks: &mut Vec<DeletionMark>,
    explicit: Option<usize>,
) {
    if pending.is_empty() {
        return;
    }
    let Some(row) = explicit.or_else(|| previous_deletion_anchor(rows)) else {
        return;
    };
    if row >= rows.len() {
        return;
    }
    let index = marks.len();
    let anchor = rows[row].new_no;
    rows[row].marks.push(index);
    marks.push(DeletionMark {
        row,
        anchor,
        lines: std::mem::take(pending),
    });
}

fn previous_deletion_anchor(rows: &[UnifiedRow]) -> Option<usize> {
    rows.iter()
        .rposition(|row| matches!(row.kind, LineKind::Context | LineKind::Added))
        .or_else(|| {
            rows.iter()
                .rposition(|row| row.kind == LineKind::HunkHeader)
        })
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::DeletionClick;
    use super::DiffLayout;
    use super::LineKind;
    use super::deletion_click;
    use super::deletion_mark_label;
    use super::empty_diff_message;
    use super::hunk_marks;
    use super::hunk_scroll_end_row;
    use super::hunk_scroll_row;
    use super::next_hunk;
    use super::parse_unified;
    use super::prev_hunk;
    use super::unified_model;
    use super::unified_row_for_line;

    #[test]
    fn pairs_deletions_with_additions() {
        let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +1,4 @@
 fn main() {
-    old();
+    new();
+    extra();
 }
";
        let parsed = parse_unified(diff);
        assert!(!parsed.binary);
        assert_eq!(parsed.lines.len(), 5);
        assert_eq!(parsed.lines[1].kind, LineKind::Removed);
        assert_eq!(parsed.lines[1].text, "    old();");
        assert_eq!(parsed.lines[2].kind, LineKind::Added);
        assert_eq!(parsed.rows.len(), 4);
        assert_eq!(parsed.rows[0].left_text.as_deref(), Some("fn main() {"));
        assert_eq!(parsed.rows[1].left_text.as_deref(), Some("    old();"));
        assert_eq!(parsed.rows[1].right_text.as_deref(), Some("    new();"));
        assert_eq!(parsed.rows[2].left_text, None);
        assert_eq!(parsed.rows[2].right_text.as_deref(), Some("    extra();"));
        assert_eq!(parsed.rows[3].left_text.as_deref(), Some("}"));
        assert_eq!(parsed.rows[1].left_no, Some(2));
        assert_eq!(parsed.rows[1].right_no, Some(2));
        assert_eq!(parsed.rows[2].right_no, Some(3));
    }

    #[test]
    fn keeps_function_context_from_the_hunk_header() {
        let diff = "\
@@ -2,6 +2,11 @@ fn greet(name: &str) -> String {
     format!(\"hello {name}\")
";
        let parsed = parse_unified(diff);
        assert_eq!(parsed.lines[0].kind, LineKind::HunkHeader);
        assert_eq!(parsed.lines[0].text, "fn greet(name: &str) -> String {");
        assert_eq!(parsed.lines[0].old_no, None);
        assert_eq!(parsed.lines[1].kind, LineKind::Context);
        assert_eq!(parsed.lines[1].new_no, Some(2));
        assert_eq!(parsed.rows[0].left_kind, Some(LineKind::HunkHeader));
        assert_eq!(
            parsed.rows[0].right_text.as_deref(),
            Some("fn greet(name: &str) -> String {")
        );
    }

    #[test]
    fn ignores_no_newline_marker_and_flags_binary() {
        let diff = "\
@@ -1 +1 @@
-a
+b
\\ No newline at end of file
";
        let parsed = parse_unified(diff);
        assert_eq!(parsed.lines.len(), 2);
        assert!(parsed.note.is_none());

        let binary = parse_unified("Binary files a/a.png and b/a.png differ\n");
        assert!(binary.binary);
        assert!(binary.lines.is_empty(), "binary diff should have no lines");
        assert!(binary.note.is_some());
        let patch = parse_unified("GIT binary patch\nliteral 4\n");
        assert!(patch.binary);
        assert!(patch.lines.is_empty(), "binary patch should have no lines");
    }

    #[test]
    fn a_large_rust_diff_that_mentions_binary_markers_stays_text() {
        // Same shape as a full-file diff of this source file: hundreds of
        // added lines, a few removed, and unchanged lines that quote git's
        // binary notices. Those quotes are source text.
        let mut diff = String::from("@@ -1,40 +1,586 @@\n");
        for n in 0..38 {
            let _ = writeln!(diff, "-old line {n}");
        }
        for n in 0..584 {
            if n == 10 {
                diff.push_str(
                    "+    diff.contains(\"Binary files \") || diff.contains(\"GIT binary patch\")\n",
                );
            } else if n == 11 {
                diff.push_str("+    let sample = \"Binary files a/a.png and b/a.png differ\";\n");
            } else {
                let _ = writeln!(diff, "+    let value_{n} = {n};");
            }
        }
        diff.push_str(" fn untouched() {}\n");
        diff.push_str(" let quoted = \"Binary files a/logo.png and b/logo.png differ\";\n");
        diff.push_str(" let patch = \"GIT binary patch\";\n");
        let parsed = parse_unified(&diff);
        assert!(!parsed.binary);
        assert!(empty_diff_message(&parsed).is_none());
        assert_eq!(
            parsed
                .lines
                .iter()
                .filter(|line| line.kind == LineKind::Added)
                .count(),
            584
        );
        assert_eq!(
            parsed
                .lines
                .iter()
                .filter(|line| line.kind == LineKind::Removed)
                .count(),
            38
        );
        assert!(
            parsed.lines.iter().any(|line| {
                line.kind == LineKind::Added && line.text.contains("Binary files ")
            })
        );
    }

    #[test]
    fn hunk_control_reports_the_next_hunk_line() {
        let diff = "\
@@ -1,2 +1,2 @@
 alpha
-old
+new
@@ -40,1 +40,1 @@ later
 beta
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        assert_eq!(
            next_hunk(&marks, marks[0].anchor_line).map(|mark| mark.anchor_line),
            Some(40)
        );
    }

    #[test]
    fn unified_model_omits_two_deletions_and_opens_their_mark() {
        let diff = "\
@@ -1,2 +1,1 @@
-old one
-old two
+new line
";
        let parsed = parse_unified(diff);
        let model = unified_model(&parsed.lines);
        assert!(model.rows.iter().all(|row| row.kind != LineKind::Removed));
        assert_eq!(
            model
                .rows
                .iter()
                .map(|row| row.text.as_str())
                .collect::<Vec<_>>(),
            vec!["new line"]
        );
        assert_eq!(model.rows[0].kind, LineKind::Added);
        assert_eq!(model.marks.len(), 1);
        assert_eq!(model.marks[0].row, 0);
        assert_eq!(model.marks[0].anchor, Some(1));
        assert_eq!(
            model.marks[0]
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            vec!["old one", "old two"]
        );
        assert_eq!(model.rows[0].marks, vec![0]);
        assert_eq!(deletion_mark_label(model.marks[0].lines.len()), "\u{2212}2");
        assert_eq!(
            parsed
                .rows
                .iter()
                .filter(|row| { matches!(row.left_text.as_deref(), Some("old one" | "old two")) })
                .count(),
            2
        );

        let mut open = None;
        deletion_click(&mut open, DeletionClick::Mark(0));
        assert_eq!(open, Some(0));
        let payload = &model.marks[open.unwrap()].lines;
        assert_eq!(payload.len(), 2);
        assert_eq!(payload[0].text, "old one");
        assert_eq!(payload[1].text, "old two");
        deletion_click(&mut open, DeletionClick::InsideFrame);
        assert_eq!(open, Some(0));
        deletion_click(&mut open, DeletionClick::Outside);
        assert_eq!(open, None);
        deletion_click(&mut open, DeletionClick::Mark(0));
        deletion_click(&mut open, DeletionClick::Mark(1));
        assert_eq!(open, Some(1));
        deletion_click(&mut open, DeletionClick::Mark(1));
        assert_eq!(open, None);
        assert_eq!(unified_row_for_line(&model, 1), Some(0));
        assert_eq!(unified_row_for_line(&model, 2), Some(0));
    }

    #[test]
    fn separated_edits_in_one_file_are_not_one_hunk() {
        // Same shape as a full-file unified diff: one header, unchanged lines
        // between a comment edit, an import block, and a later const edit.
        let diff = "\
@@ -1,12 +1,16 @@
 kept comment
+// address, so two bindings that share a display name stay distinct.
 still a comment
 use std::collections::HashMap;
+use reviewable_model::Address;
+use reviewable_model::Focus;
 use std::path::Path;
 pub const MAX_SYMBOLS_PER_FILE: usize = 2_000;
+pub const MAX_BODY_CHECKS: usize = 100;
 pub const MAX_BODY: usize = 8_000;
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3);
        assert_ne!(marks[0].anchor_line, 1);
        assert!(
            marks
                .windows(2)
                .all(|pair| pair[0].anchor_line < pair[1].anchor_line)
        );
        let model = unified_model(&parsed.lines);
        assert_eq!(
            model.rows[marks[0].unified_row].text,
            "// address, so two bindings that share a display name stay distinct."
        );
        assert_eq!(
            model.rows[marks[1].unified_row].text,
            "use reviewable_model::Address;"
        );
        assert_eq!(
            model.rows[marks[2].unified_row].text,
            "pub const MAX_BODY_CHECKS: usize = 100;"
        );
        let mut current = 0;
        let mut unified_rows = Vec::new();
        let mut split_rows = Vec::new();
        while unified_rows.len() < marks.len() {
            let Some(mark) = next_hunk(&marks, current) else {
                break;
            };
            unified_rows.push(mark.unified_row);
            split_rows.push(mark.split_row);
            current = mark.anchor_line;
        }
        assert_eq!(unified_rows.len(), 3);
        assert!(unified_rows.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(split_rows.windows(2).all(|pair| pair[0] < pair[1]));
        assert_ne!(unified_rows[1], 0);
        assert_ne!(unified_rows[1], marks[0].unified_row);
        assert_eq!(
            prev_hunk(&marks, marks[2].anchor_line).map(|mark| mark.unified_row),
            Some(marks[1].unified_row)
        );
        assert_eq!(
            prev_hunk(&marks, marks[1].anchor_line).map(|mark| mark.split_row),
            Some(marks[0].split_row)
        );
        let second = next_hunk(&marks, marks[0].anchor_line).unwrap();
        assert_eq!(second.anchor_line, marks[1].anchor_line);
        assert_eq!(
            hunk_scroll_row(second, DiffLayout::Unified),
            u32::try_from(marks[1].unified_row).unwrap() + 1
        );
        assert_ne!(hunk_scroll_row(second, DiffLayout::Unified), 1);
        assert_eq!(
            hunk_scroll_row(second, DiffLayout::Split),
            u32::try_from(marks[1].split_row).unwrap() + 1
        );
    }

    #[test]
    fn first_edit_after_line_one_is_not_a_hunk_at_line_one() {
        let diff = "\
@@ -40,6 +40,8 @@
 kept
+added in the first region
 still kept
+pub const MAX_BODY_CHECKS: usize = 100;
 tail
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        assert_ne!(marks[0].anchor_line, 1);
        assert_ne!(marks[0].anchor_line, 40);
        assert!(marks[0].anchor_line > 40);
        let model = unified_model(&parsed.lines);
        assert_eq!(
            model.rows[marks[0].unified_row].text,
            "added in the first region"
        );
        assert_eq!(
            model.rows[marks[1].unified_row].text,
            "pub const MAX_BODY_CHECKS: usize = 100;"
        );
        let next = next_hunk(&marks, marks[0].anchor_line).unwrap();
        assert_eq!(next.unified_row, marks[1].unified_row);
        assert_ne!(next.unified_row, marks[0].unified_row);
        assert_ne!(next.split_row, marks[0].split_row);
    }

    #[test]
    fn next_hunk_walks_distinct_rows_in_order() {
        let diff = "\
@@ -1,1 +1,1 @@
 alpha
@@ -40,1 +40,1 @@ later
 beta
@@ -80,1 +80,1 @@ end
 gamma
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3);
        assert_eq!(
            marks
                .iter()
                .map(|mark| mark.anchor_line)
                .collect::<Vec<_>>(),
            vec![1, 40, 80]
        );
        let mut current = 0;
        let mut rows = Vec::new();
        while rows.len() < marks.len() {
            let Some(mark) = next_hunk(&marks, current) else {
                break;
            };
            rows.push(mark.unified_row);
            current = mark.anchor_line;
        }
        assert_eq!(rows, vec![0, 2, 4]);
        assert!(rows.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(prev_hunk(&marks, 80).map(|mark| mark.unified_row), Some(2));
        assert_eq!(prev_hunk(&marks, 40).map(|mark| mark.anchor_line), Some(1));
        assert_eq!(prev_hunk(&marks, 1).map(|mark| mark.anchor_line), Some(80));
        let row_count = unified_model(&parsed.lines).rows.len();
        let treated_as_lines = marks
            .iter()
            .map(|mark| crate::idx(mark.anchor_line.saturating_sub(1)).min(row_count - 1))
            .collect::<Vec<_>>();
        assert_ne!(rows, treated_as_lines);
        assert_eq!(
            marks
                .iter()
                .map(|mark| hunk_scroll_row(mark, DiffLayout::Unified))
                .collect::<Vec<_>>(),
            vec![1, 3, 5]
        );
    }

    #[test]
    fn hunk_that_starts_after_line_one_is_not_row_n_minus_one() {
        let diff = "\
@@ -40,2 +40,2 @@
 beta
 gamma
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].anchor_line, 40);
        assert_eq!(marks[0].unified_row, 0);
        assert_eq!(marks[0].split_row, 0);
        let rows = unified_model(&parsed.lines).rows.len();
        let treated_as_line = crate::idx(marks[0].anchor_line.saturating_sub(1)).min(rows - 1);
        assert_ne!(marks[0].unified_row, treated_as_line);
        assert_ne!(
            hunk_scroll_row(&marks[0], DiffLayout::Unified),
            marks[0].anchor_line
        );
        assert_eq!(next_hunk(&marks, 0).map(|mark| mark.unified_row), Some(0));
    }

    #[test]
    fn unified_next_hunk_lands_on_the_hunk_not_a_shifted_row() {
        let diff = "\
@@ -1,0 +1,5 @@
+a
+b
+c
+d
+e
@@ -2,2 +6,1 @@ next
-old
 kept
";
        let parsed = parse_unified(diff);
        let model = unified_model(&parsed.lines);
        assert!(model.rows.iter().all(|row| row.kind != LineKind::Removed));
        assert!(model.rows.iter().all(|row| row.text != "old"));
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        let next = next_hunk(&marks, marks[0].anchor_line).unwrap();
        assert_eq!(next.anchor_line, 2);
        assert_eq!(model.rows[next.unified_row].text, "kept");
        // A new-side lookup of the deleted line number stops on `b`.
        let shifted = unified_row_for_line(&model, next.anchor_line).unwrap();
        assert_eq!(model.rows[shifted].text, "b");
        assert_ne!(next.unified_row, shifted);
        let with_deletions = parsed
            .lines
            .iter()
            .position(|line| line.text == "kept")
            .unwrap();
        assert_ne!(next.unified_row, with_deletions);
    }

    #[test]
    fn split_hunk_lands_on_its_own_row() {
        let diff = "\
@@ -1,3 +1,1 @@
-old one
-old two
+new line
@@ -20,1 +18,1 @@ later
 tail
 more
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert!(marks.len() >= 2);
        let next = next_hunk(&marks, marks[0].anchor_line).unwrap();
        let split_tail = parsed
            .rows
            .iter()
            .position(|row| row.right_text.as_deref() == Some("tail"))
            .unwrap();
        assert_eq!(next.split_row, split_tail);
        assert_eq!(
            parsed.rows[next.split_row].right_text.as_deref(),
            Some("tail")
        );
        let row_count = parsed.rows.len();
        let treated_as_line = crate::idx(next.anchor_line.saturating_sub(1)).min(row_count - 1);
        assert_ne!(next.split_row, treated_as_line);
        let unified = unified_model(&parsed.lines);
        assert!(unified.rows.iter().all(|row| row.kind != LineKind::Removed));
        assert_eq!(unified.rows[next.unified_row].text, "tail");
        assert_ne!(next.unified_row, next.split_row);
    }

    #[test]
    fn trailing_deletion_has_its_own_row_after_the_last_survivor() {
        let parsed = parse_unified("@@ -1,3 +1 @@\n-use std::io;\n fn main() {}\n-// end\n");
        let model = unified_model(&parsed.lines);
        assert_eq!(model.rows.len(), 2);
        assert_eq!(model.rows[0].marks, [0]);
        assert_eq!(model.rows[1].marks, [1]);
        assert_eq!(model.rows[1].new_no, None);
        assert_eq!(model.rows[1].old_no, None);
        assert_eq!(model.marks[1].lines[0].text, "// end");
        let hunks = hunk_marks(&parsed.lines);
        assert_eq!(hunks.last().unwrap().unified_end_row, 1);
    }

    #[test]
    fn deletion_mark_anchors_after_the_gap_or_on_a_trailing_row() {
        let middle = "\
@@ -1,4 +1,3 @@ fn keep
 before
-gone one
-gone two
+added
 after
";
        let parsed = parse_unified(middle);
        let model = unified_model(&parsed.lines);
        assert_eq!(model.rows[0].kind, LineKind::HunkHeader);
        assert_eq!(model.marks.len(), 1);
        let row = model.marks[0].row;
        assert_eq!(model.rows[row].text, "added");
        assert_eq!(model.rows[row].kind, LineKind::Added);
        assert_eq!(model.marks[0].anchor, Some(2));
        assert!(model.rows.iter().any(|row| row.text == "before"));
        assert!(model.rows.iter().any(|row| row.text == "after"));
        assert!(model.rows.iter().all(|row| row.kind != LineKind::Removed));

        let end = "\
@@ -1,3 +1,1 @@
 kept
-gone one
-gone two
";
        let parsed_end = parse_unified(end);
        let model_end = unified_model(&parsed_end.lines);
        assert_eq!(model_end.marks.len(), 1);
        assert_eq!(model_end.marks[0].row, 1);
        assert_eq!(model_end.rows[1].text, "");
        assert_eq!(model_end.marks[0].anchor, None);
        assert!(
            model_end
                .rows
                .iter()
                .all(|row| row.text != "gone one" && row.text != "gone two")
        );

        let gone = "\
@@ -1,2 +0,0 @@
-alpha
-beta
";
        let parsed_gone = parse_unified(gone);
        let model_gone = unified_model(&parsed_gone.lines);
        assert_eq!(model_gone.marks.len(), 1);
        assert_eq!(model_gone.marks[0].lines.len(), 2);
        assert!(
            model_gone
                .rows
                .iter()
                .all(|row| row.text != "alpha" && row.text != "beta")
        );
    }

    #[test]
    fn hunk_marks_record_full_end_row_span_for_unified_and_split() {
        let diff = "\
@@ -1,8 +1,11 @@
 ctx_1
-old_a
-old_b
+new_a
+new_b
+new_c
+new_d
 ctx_2
-del_1
-del_2
-del_3
 ctx_3
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);

        // First hunk: 2 removed + 4 added -> 4 rows in both unified and split.
        assert_eq!(
            hunk_scroll_end_row(&marks[0], DiffLayout::Unified)
                - hunk_scroll_row(&marks[0], DiffLayout::Unified),
            3
        );
        assert_eq!(
            hunk_scroll_end_row(&marks[0], DiffLayout::Split)
                - hunk_scroll_row(&marks[0], DiffLayout::Split),
            3
        );

        // Second hunk: 3 pure deletions -> 1 anchor row in unified, 3 rows in split.
        assert_eq!(
            hunk_scroll_end_row(&marks[1], DiffLayout::Unified),
            hunk_scroll_row(&marks[1], DiffLayout::Unified)
        );
        assert_eq!(
            hunk_scroll_end_row(&marks[1], DiffLayout::Split)
                - hunk_scroll_row(&marks[1], DiffLayout::Split),
            2
        );
    }

    #[test]
    fn hunk_marks_uses_new_line_for_shifted_replacement_region() {
        let diff = "\
@@ -1,6 +1,9 @@
 ctx 1
+ins 2
+ins 3
+ins 4
 ctx 5
-old 3
-old 4
+new 6
+new 7
 ctx 8
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].anchor_line, 2);
        // Replacement hunk replaces old lines 3..=4 with new lines 6..=7.
        // `mark.anchor_line` must point at the first new-side line (6), not old line 3.
        assert_eq!(marks[1].anchor_line, 6);
        assert_eq!(
            super::split_row_line_for_side(
                &parsed.rows,
                marks[1].split_row,
                super::SourceSide::Before,
                super::ScanScope::HunkSection
            ),
            Some(3)
        );
        assert_eq!(
            super::split_row_line_for_side(
                &parsed.rows,
                marks[1].split_row,
                super::SourceSide::After,
                super::ScanScope::HunkSection
            ),
            Some(6)
        );
    }

    #[test]
    fn labelless_hunk_starting_with_replacement_produces_single_after_side_mark() {
        let diff = "\
@@ -1,3 +1,3 @@
 a
-b
+B
 c
@@ -20,2 +25,2 @@
-old 20
+new 25
 d
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].anchor_line, 2);
        assert_eq!(marks[1].anchor_line, 25);
    }

    #[test]
    fn hunk_section_scan_does_not_cross_hunk_headers() {
        let diff = "\
@@ -1,2 +1,0 @@ fn deleted_top()
-old 1
-old 2
@@ -50,2 +48,2 @@ fn later()
 x
-y
+Y
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 2);
        assert_eq!(
            super::split_row_line_for_side(
                &parsed.rows,
                marks[0].split_row,
                super::SourceSide::After,
                super::ScanScope::HunkSection
            ),
            None
        );
        assert_eq!(
            super::split_row_line_for_side(
                &parsed.rows,
                marks[0].split_row,
                super::SourceSide::Before,
                super::ScanScope::HunkSection
            ),
            Some(1)
        );
    }

    #[test]
    fn index_aware_hunk_stepping_handles_duplicate_mark_lines() {
        let diff = "\
@@ -1,7 +1,9 @@
 ctx 1
+ins 2
+ins 3
+ins 4
 ctx 2
-old 3
+new 6
 ctx 4
 ctx 5
-del 6
 ctx 7
";
        let parsed = parse_unified(diff);
        let marks = hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[1].anchor_line, 6);
        assert_eq!(marks[2].anchor_line, 6);

        // From index 2 (`del 6`), next wraps to index 0 and prev steps to index 1.
        assert_eq!(
            super::next_hunk_at(&marks, Some(2), 6).map(|(idx, _)| idx),
            Some(0)
        );
        assert_eq!(
            super::prev_hunk_at(&marks, Some(2), 6).map(|(idx, _)| idx),
            Some(1)
        );
    }

    #[test]
    fn diff_side_helpers_handle_asymmetric_empty_and_gapped_diffs() {
        let gapped = "\
@@ -1,3 +1,3 @@
 a
-b
+B
 c
@@ -30,3 +35,3 @@
 x
-y
+Y
 z
";
        let parsed = parse_unified(gapped);
        let gap = super::diff_side_line_window(&parsed, 4, super::SourceSide::After).unwrap();
        assert_eq!((gap.index, gap.count), (None, 6));
        assert_eq!(
            super::diff_side_max_line(&parsed, super::SourceSide::Before),
            Some(32)
        );
        assert_eq!(
            super::diff_side_max_line(&parsed, super::SourceSide::After),
            Some(37)
        );
        assert!(
            !super::diff_side_has_line(&parsed, 10, super::SourceSide::After),
            "line inside @@ gap must not report as present"
        );
        assert_eq!(
            super::diff_side_snap_line(
                &parsed,
                4,
                super::SourceSide::After,
                super::LineStepDir::Forward
            ),
            Some(35)
        );
        assert_eq!(
            super::diff_side_snap_line(
                &parsed,
                34,
                super::SourceSide::After,
                super::LineStepDir::Backward
            ),
            Some(3)
        );
        assert_eq!(
            super::diff_side_snap_line(
                &parsed,
                4,
                super::SourceSide::Before,
                super::LineStepDir::Forward
            ),
            Some(30)
        );

        let added_only = "\
@@ -0,0 +1,3 @@
+one
+two
+three
";
        let parsed_added = parse_unified(added_only);
        assert_eq!(
            super::diff_side_max_line(&parsed_added, super::SourceSide::Before),
            None
        );
        assert_eq!(
            super::diff_side_max_line(&parsed_added, super::SourceSide::After),
            Some(3)
        );
        assert_eq!(
            super::split_row_line_for_side(
                &parsed_added.rows,
                1,
                super::SourceSide::Before,
                super::ScanScope::HunkSection
            ),
            None
        );
    }

    #[test]
    fn hunk_regions_capture_add_delete_and_replace_counts_and_spans() {
        let diff = "\
@@ -1,9 +1,11 @@
 keep 1
+add 1
+add 2
 keep 2
-del 1
-del 2
-del 3
 keep 3
-old 1
+new 1
+new 2
+new 3
 keep 4
";
        let parsed = parse_unified(diff);
        let regions = super::hunk_regions(&parsed.lines);
        assert_eq!(regions.len(), 3);

        // Region 0: pure addition (2 lines)
        assert_eq!(regions[0].added_lines, 2);
        assert_eq!(regions[0].removed_lines, 0);
        assert_eq!(regions[0].unified_start, 1);
        assert_eq!(regions[0].unified_len, 2);
        assert_eq!(regions[0].split_left_start, None);
        assert_eq!(regions[0].split_left_len, 0);
        assert_eq!(regions[0].split_right_start, Some(1));
        assert_eq!(regions[0].split_right_len, 2);

        // Region 1: pure deletion (3 lines)
        assert_eq!(regions[1].added_lines, 0);
        assert_eq!(regions[1].removed_lines, 3);
        assert_eq!(regions[1].unified_len, 0);
        assert_eq!(regions[1].split_left_start, Some(4));
        assert_eq!(regions[1].split_left_len, 3);
        assert_eq!(regions[1].split_right_start, None);
        assert_eq!(regions[1].split_right_len, 0);

        // Region 2: replacement (1 removed, 3 added)
        assert_eq!(regions[2].added_lines, 3);
        assert_eq!(regions[2].removed_lines, 1);
        assert_eq!(regions[2].unified_len, 3);
        assert_eq!(regions[2].split_left_start, Some(8));
        assert_eq!(regions[2].split_left_len, 1);
        assert_eq!(regions[2].split_left_line, Some(7));
        assert_eq!(regions[2].split_right_start, Some(8));
        assert_eq!(regions[2].split_right_len, 3);
        assert_eq!(regions[2].split_right_line, Some(6));
    }

    #[test]
    fn consecutive_labelless_hunks_stay_separate_and_match_split_rows() {
        let diff = "\
@@ -1,2 +1,0 @@
-gone a
-gone b
@@ -3,0 +1,2 @@
+new a
+new b
@@ -3,1 +3,1 @@
 tail
";
        let parsed = parse_unified(diff);
        // parse_unified flushes at each `@@` header, so rows are:
        // 0: -gone a | None
        // 1: -gone b | None
        // 2: None    | +new a
        // 3: None    | +new b
        // 4: tail    | tail
        assert_eq!(parsed.rows.len(), 5);
        assert_eq!(parsed.rows[0].left_text.as_deref(), Some("gone a"));
        assert_eq!(parsed.rows[0].right_text, None);
        assert_eq!(parsed.rows[2].left_text, None);
        assert_eq!(parsed.rows[2].right_text.as_deref(), Some("new a"));
        assert_eq!(parsed.rows[4].left_text.as_deref(), Some("tail"));

        let regions = super::hunk_regions(&parsed.lines);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].removed_lines, 2);
        assert_eq!(regions[0].added_lines, 0);
        assert_eq!(regions[0].split_left_start, Some(0));
        assert_eq!(regions[0].split_left_len, 2);
        assert_eq!(regions[0].split_right_start, None);

        assert_eq!(regions[1].removed_lines, 0);
        assert_eq!(regions[1].added_lines, 2);
        assert_eq!(regions[1].split_left_start, None);
        assert_eq!(regions[1].split_right_start, Some(2));
        assert_eq!(regions[1].split_right_len, 2);
        assert_eq!(regions[1].mark.split_row, 2);
    }
}
