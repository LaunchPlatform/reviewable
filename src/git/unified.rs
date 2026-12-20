//! The unified diff text gitoxide paths produce.
//!
//! Pure functions over two blobs. The output matches what `git diff --unified=N`
//! prints for one file, without the `diff --git` header.

use std::fmt::Write;
use std::ops::Range;

use super::GitError;

const DIFF_BYTE_CAP: usize = 1_000_000;

/// One context hunk of identical lines, so both split panes show the file.
pub(crate) fn identical_unified(text: &str) -> String {
    let lines = diff_lines(text);
    if lines.is_empty() {
        return String::new();
    }
    let count = lines.len();
    let mut out = format!("@@ -1,{count} +1,{count} @@\n");
    for line in lines {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub(super) fn diff_sides(
    old: Option<&[u8]>,
    new: Option<&[u8]>,
    context: u32,
) -> Result<String, GitError> {
    let old = old.unwrap_or(b"");
    let new = new.unwrap_or(b"");
    if old.contains(&0) || new.contains(&0) {
        return Ok("Binary files differ\n".to_owned());
    }
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    if old == new {
        return Ok(identical_unified(&new));
    }
    build_diff(&old, &new, context).map(cap_diff)
}

/// The document loader bounds each complete text blob. Avoid truncating the
/// combined document when a large replacement contains both versions.
pub(crate) fn full_file_diff(
    before: Option<&str>,
    after: Option<&str>,
) -> Result<String, GitError> {
    let old = before.unwrap_or_default();
    let new = after.unwrap_or_default();
    if old == new {
        return Ok(identical_unified(new));
    }
    build_diff(old, new, super::FULL_FILE_CONTEXT)
}

fn build_diff(old: &str, new: &str, context: u32) -> Result<String, GitError> {
    let input = gix::diff::blob::InternedInput::new(old, new);
    let diff = gix::diff::blob::Diff::compute(gix::diff::blob::Algorithm::Histogram, &input);
    let changes: Vec<(Range<u32>, Range<u32>)> = diff
        .hunks()
        .map(|hunk| (hunk.before.clone(), hunk.after))
        .collect();
    let before = side_lines(&input, DiffSide::Before);
    let after = side_lines(&input, DiffSide::After);
    let text = emit_unified(&before, &after, &changes, context);
    // An empty body is a failed gitoxide diff, not "no changes". The caller
    // falls back to the git binary instead of painting a blank pane.
    if unified_has_text_line(&text) {
        Ok(text)
    } else {
        Err(GitError::Message(
            "Could not build a diff for this file.".to_owned(),
        ))
    }
}

fn unified_has_text_line(text: &str) -> bool {
    text.lines()
        .any(|line| matches!(line.chars().next(), Some('+' | '-' | ' ')))
}

#[derive(Clone, Copy)]
enum DiffSide {
    Before,
    After,
}

fn side_lines<'a>(
    input: &'a gix::diff::blob::InternedInput<&'a str>,
    side: DiffSide,
) -> Vec<&'a str> {
    let tokens = match side {
        DiffSide::Before => &input.before,
        DiffSide::After => &input.after,
    };
    tokens
        .iter()
        .map(|token| line_without_terminator(input.interner[*token]))
        .collect()
}

/// Line tokens include the terminator. The unified diff adds its own newline.
fn line_without_terminator(token: &str) -> &str {
    let token = token.strip_suffix('\n').unwrap_or(token);
    token.strip_suffix('\r').unwrap_or(token)
}

/// A change belongs in this hunk. An empty side is an insertion or deletion
/// point, and it still counts when it sits on `hi`: a new file (both ends at
/// 0) or lines added at the end of the old file.
fn change_in_hunk(
    old: &Range<u32>,
    new: &Range<u32>,
    old_lo: u32,
    old_hi: u32,
    new_lo: u32,
    new_hi: u32,
) -> bool {
    side_in_hunk(old, old_lo, old_hi) && side_in_hunk(new, new_lo, new_hi)
}

fn side_in_hunk(span: &Range<u32>, lo: u32, hi: u32) -> bool {
    if span.is_empty() {
        span.start >= lo && span.start <= hi
    } else {
        span.start < hi && span.end > lo
    }
}

fn emit_unified(
    before: &[&str],
    after: &[&str],
    changes: &[(Range<u32>, Range<u32>)],
    context: u32,
) -> String {
    if changes.is_empty() {
        return identical_unified(&after.join("\n"));
    }
    let mut hunks: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (old, new) in changes {
        let old_lo = old.start.saturating_sub(context);
        let new_lo = new.start.saturating_sub(context);
        let old_hi = old.end.saturating_add(context).min(line_count(before));
        let new_hi = new.end.saturating_add(context).min(line_count(after));
        if let Some(last) = hunks.last_mut()
            && old_lo <= last.1
            && new_lo <= last.3
        {
            last.1 = last.1.max(old_hi);
            last.3 = last.3.max(new_hi);
        } else {
            hunks.push((old_lo, old_hi, new_lo, new_hi));
        }
    }
    let mut out = String::new();
    for (old_lo, old_hi, new_lo, new_hi) in hunks {
        let mut body = String::new();
        let mut old_count = 0u32;
        let mut new_count = 0u32;
        let mut old_cursor = old_lo;
        for (old, new) in changes
            .iter()
            .filter(|(old, new)| change_in_hunk(old, new, old_lo, old_hi, new_lo, new_hi))
        {
            let ctx_end = old.start.max(old_lo);
            let ctx_len = ctx_end.saturating_sub(old_cursor);
            for offset in 0..ctx_len {
                push_diff_line(&mut body, ' ', before, old_cursor + offset);
            }
            old_count += ctx_len;
            new_count += ctx_len;
            for index in old.start..old.end {
                push_diff_line(&mut body, '-', before, index);
                old_count += 1;
            }
            for index in new.start..new.end {
                push_diff_line(&mut body, '+', after, index);
                new_count += 1;
            }
            old_cursor = old.end;
        }
        let tail = old_hi.saturating_sub(old_cursor);
        for offset in 0..tail {
            push_diff_line(&mut body, ' ', before, old_cursor + offset);
        }
        old_count += tail;
        new_count += tail;
        let old_start = if old_count == 0 { 0 } else { old_lo + 1 };
        let new_start = if new_count == 0 { 0 } else { new_lo + 1 };
        let _ = writeln!(
            out,
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@"
        );
        out.push_str(&body);
    }
    out
}

fn line_count(lines: &[&str]) -> u32 {
    u32::try_from(lines.len()).unwrap_or(u32::MAX)
}

fn push_diff_line(out: &mut String, prefix: char, lines: &[&str], index: u32) {
    out.push(prefix);
    if let Some(line) = lines.get(crate::idx(index)) {
        out.push_str(line);
    }
    out.push('\n');
}

fn diff_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            let mut end = index;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(&text[start..end]);
            start = index + 1;
        }
        index += 1;
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

pub(super) fn cap_diff(mut text: String) -> String {
    if text.len() <= DIFF_BYTE_CAP {
        return text;
    }
    let mut end = DIFF_BYTE_CAP;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(newline) = text[..end].rfind('\n') {
        end = newline;
    }
    text.truncate(end);
    text.push_str("\n\n[diff truncated]\n");
    text
}
