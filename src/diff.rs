//! Unified diff text from `git diff`, split into rows for both views.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
    /// Git's `@@` function context. Not a changed line.
    Hunk,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitRow {
    pub left_kind: Option<LineKind>,
    pub left_no: Option<u32>,
    pub left_text: Option<String>,
    pub right_kind: Option<LineKind>,
    pub right_no: Option<u32>,
    pub right_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedDiff {
    pub lines: Vec<DiffLine>,
    pub rows: Vec<SplitRow>,
    pub binary: bool,
    pub note: Option<String>,
}

/// Sentence shown when the center has nothing to draw. `None` when text lines exist.
pub fn empty_diff_message(parsed: &ParsedDiff) -> Option<String> {
    if parsed.binary || (parsed.lines.is_empty() && parsed.rows.is_empty()) {
        Some(
            parsed
                .note
                .clone()
                .unwrap_or_else(|| "No text changes in this file.".to_owned()),
        )
    } else {
        None
    }
}

/// Parse `git diff` unified output. Non-hunk headers are ignored.
pub fn parse_unified(diff: &str) -> ParsedDiff {
    let binary = diff.contains("Binary files ") || diff.contains("GIT binary patch");
    let truncated = diff.contains("[diff truncated]");
    let mut note = None;
    if binary {
        note = Some("Binary file. No text diff.".to_owned());
    } else if truncated {
        note = Some("Diff truncated so the view stays responsive.".to_owned());
    }

    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut pending_del = Vec::new();
    let mut pending_add = Vec::new();
    let mut in_hunk = false;
    let mut old_no = 1u32;
    let mut new_no = 1u32;

    for raw in diff.split('\n') {
        let line = raw.trim_end_matches('\r');
        if let Some((old_start, new_start, label)) = hunk_header(line) {
            flush(&mut pending_del, &mut pending_add, &mut rows);
            old_no = old_start;
            new_no = new_start;
            in_hunk = true;
            if !label.is_empty() {
                push_hunk(&mut lines, &mut rows, label);
            }
            continue;
        }
        if line.starts_with("diff --git ") {
            flush(&mut pending_del, &mut pending_add, &mut rows);
            in_hunk = false;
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
                });
                rows.push(SplitRow {
                    left_kind: Some(LineKind::Context),
                    left_no: Some(old_no),
                    left_text: Some(text.to_owned()),
                    right_kind: Some(LineKind::Context),
                    right_no: Some(new_no),
                    right_text: Some(text.to_owned()),
                });
                old_no = old_no.saturating_add(1);
                new_no = new_no.saturating_add(1);
            }
            _ => {
                flush(&mut pending_del, &mut pending_add, &mut rows);
                in_hunk = false;
            }
        }
    }
    flush(&mut pending_del, &mut pending_add, &mut rows);

    ParsedDiff {
        lines,
        rows,
        binary,
        note,
    }
}

fn push_hunk(lines: &mut Vec<DiffLine>, rows: &mut Vec<SplitRow>, label: &str) {
    lines.push(DiffLine {
        kind: LineKind::Hunk,
        old_no: None,
        new_no: None,
        text: label.to_owned(),
    });
    rows.push(SplitRow {
        left_kind: Some(LineKind::Hunk),
        left_no: None,
        left_text: Some(label.to_owned()),
        right_kind: Some(LineKind::Hunk),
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
    let head = value.split_once(',').map(|(head, _)| head).unwrap_or(value);
    head.parse().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HunkMark {
    pub label: String,
    pub line: u32,
}

/// First source line of each hunk. `line` is the new side, or the old side
/// when the hunk only removes lines. A header with no function context still counts.
pub fn hunk_marks(lines: &[DiffLine]) -> Vec<HunkMark> {
    let mut marks = Vec::new();
    let mut last_new: Option<u32> = None;
    let mut last_old: Option<u32> = None;
    let mut pending_label: Option<String> = None;
    let mut after_hunk = false;
    for line in lines {
        if line.kind == LineKind::Hunk {
            pending_label = Some(line.text.clone());
            after_hunk = true;
            continue;
        }
        let Some(number) = line.new_no.or(line.old_no) else {
            continue;
        };
        let new_break = line
            .new_no
            .is_some_and(|next| last_new.is_some_and(|prev| next != prev + 1));
        let old_break = line
            .old_no
            .is_some_and(|next| last_old.is_some_and(|prev| next != prev + 1));
        if marks.is_empty() || after_hunk || new_break || old_break {
            marks.push(HunkMark {
                label: pending_label.take().unwrap_or_default(),
                line: number,
            });
            after_hunk = false;
            pending_label = None;
        }
        if let Some(next) = line.new_no {
            last_new = Some(next);
        }
        if let Some(next) = line.old_no {
            last_old = Some(next);
        }
    }
    marks
}

/// Line the Next hunk control moves to. `current` is the line already shown.
pub fn next_hunk_line(lines: &[DiffLine], current: u32) -> Option<u32> {
    hunk_marks(lines)
        .into_iter()
        .map(|mark| mark.line)
        .find(|line| *line > current)
}

pub fn prev_hunk_line(lines: &[DiffLine], current: u32) -> Option<u32> {
    hunk_marks(lines)
        .into_iter()
        .map(|mark| mark.line)
        .rfind(|line| *line < current)
}

#[cfg(test)]
mod tests {
    use super::LineKind;
    use super::next_hunk_line;
    use super::parse_unified;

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
        assert_eq!(parsed.lines[0].kind, LineKind::Hunk);
        assert_eq!(parsed.lines[0].text, "fn greet(name: &str) -> String {");
        assert_eq!(parsed.lines[0].old_no, None);
        assert_eq!(parsed.lines[1].kind, LineKind::Context);
        assert_eq!(parsed.lines[1].new_no, Some(2));
        assert_eq!(parsed.rows[0].left_kind, Some(LineKind::Hunk));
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
        assert!(binary.lines.is_empty());
        assert!(binary.note.is_some());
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
        assert_eq!(next_hunk_line(&parsed.lines, 1), Some(40));
    }
}
