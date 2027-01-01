//! GitHub file threads for expanded context. See LaunchPlatform/reviewable#140.
use super::{Changes, Failure, SourceDocument};
use crate::diff::ParsedDiff;
use crate::diff::SourceSide;
use crate::shell::{Delivery, InlineDraft};
use reviewable_model::address::encode_path;
use std::fmt::Write as _;
use std::sync::Arc;

#[derive(Default, PartialEq, Eq)]
pub(super) enum Policy {
    #[default]
    Quote,
    RequireHunk,
}

const NOTE: &str = "_[Reviewable](https://github.com/LaunchPlatform/reviewable) used a file comment as a [temporary workaround](https://github.com/LaunchPlatform/reviewable/issues/140) for lines outside the diff._";
const MARK: &str = "\n\n<!-- reviewable-range-v2 ";
pub(super) struct Source {
    parsed: Arc<ParsedDiff>,
    revision: String,
    path: String,
}

impl Source {
    pub(super) fn new(changes: &Changes, i: usize, draft: &InlineDraft) -> Result<Self, Delivery> {
        let Some(SourceDocument::Diff { parsed, .. }) = changes.patches.get(i) else {
            return Err(Delivery::Failed(
                "Reopen the diff to quote the selected lines.".into(),
            ));
        };
        let (revision, path) = if draft.source_side.is_before() {
            (
                &changes.revisions.before_oid,
                changes.files[i].old_path.as_ref().unwrap_or(&draft.path),
            )
        } else {
            (&changes.revisions.after_oid, &draft.path)
        };
        Ok(Self {
            parsed: Arc::clone(parsed),
            revision: revision.clone(),
            path: path.clone(),
        })
    }

    // Run on the write worker. Indentation keeps source containing Markdown fences literal.
    pub(super) fn body(
        &self,
        draft: &InlineDraft,
        repo: &str,
        head: &str,
        base: &str,
    ) -> Result<String, Failure> {
        let before = draft.source_side.is_before();
        let (start, end) = (draft.start_line, draft.end_line);
        let side = if before { "Before" } else { "After" };
        let path = encode_path(&self.path);
        let revision = &self.revision;
        let range = if start == end {
            format!("L{start}")
        } else {
            format!("L{start}-L{end}")
        };
        let target = encode_path(&draft.path);
        let mut body = format!(
            "{}{MARK}{head} {base} {side} {start} {end} {target} -->\n[{side} {range}](https://github.com/{repo}/blob/{revision}/{path}#{range})\n\n",
            draft.body
        );
        let mut next = start;
        for line in &self.parsed.lines {
            let number = if before { line.old_no } else { line.new_no };
            if number != Some(next) {
                continue;
            }
            let _ = writeln!(body, "    {}", line.text);
            if body.len() + NOTE.len() + 1 > 65536 {
                return Err(Failure::Message(
                    "The quoted comment is too long for GitHub. Select fewer lines.".into(),
                ));
            }
            if next == end {
                body.push('\n');
                body.push_str(NOTE);
                return Ok(body);
            }
            next += 1;
        }
        Err(Failure::Message(
            "Could not quote the full selection. Refresh the diff and retry.".into(),
        ))
    }
}

pub(super) struct Anchor<'a> {
    pub origin: SourceSide,
    pub start: u32,
    pub end: u32,
    pub text: &'a str,
}

// Prefer exact paths. An old path is usable only for a unique rename.
pub(super) fn current_path<'a>(path: &'a str, changes: &'a Changes) -> &'a str {
    if changes.files.iter().any(|f| f.path == path) {
        return path;
    }
    let mut renamed = changes
        .files
        .iter()
        .filter(|f| f.old_path.as_deref() == Some(path));
    match (renamed.next(), renamed.next()) {
        (Some(file), None) => &file.path,
        _ => path,
    }
}

/// Resolve against the pinned comparison on the details worker. Neither the
/// marker nor the link can select a Git object or a path to read.
pub(super) fn anchor<'a>(
    body: &'a str,
    path: &str,
    pr: &serde_json::Value,
    repo: &str,
    changes: &Changes,
) -> Option<Anchor<'a>> {
    use reviewable_model::address::is_oid;
    let (text, suffix) = body.strip_suffix(NOTE)?.rsplit_once(MARK)?;
    let (marker, rest) = suffix.split_once(" -->\n")?;
    let mut fields = marker.split(' ');
    let head = fields.next()?;
    let base = fields.next()?;
    let side = fields.next()?;
    let origin = match side {
        "Before" => SourceSide::Before,
        "After" => SourceSide::After,
        _ => return None,
    };
    let start = fields.next()?.parse::<u32>().ok()?;
    let end = fields.next()?.parse::<u32>().ok()?;
    let recorded = fields.next()?;
    if fields.next().is_some()
        || start == 0
        || end < start
        || i32::try_from(end).is_err()
        || (!is_oid(head) && pr["headRefOid"] != head)
        || (!is_oid(base) && pr["baseRefOid"] != base)
    {
        return None;
    }
    let index = changes.files.iter().position(|f| f.path == path)?;
    let file = &changes.files[index];
    if recorded != encode_path(path)
        && !file
            .old_path
            .as_ref()
            .is_some_and(|old| recorded == encode_path(old) && current_path(old, changes) == path)
    {
        return None;
    }
    let (revision, source_path) = if origin.is_before() {
        (&changes.revisions.before_oid, file.diff_paths().before)
    } else {
        (&changes.revisions.after_oid, path)
    };
    let range = if start == end {
        format!("L{start}")
    } else {
        format!("L{start}-L{end}")
    };
    let (link, quote) = rest.strip_suffix("\n\n")?.split_once("\n\n")?;
    let (linked_repo, blob) = link
        .strip_prefix(&format!("[{side} {range}](https://github.com/"))?
        .split_at_checked(repo.len())?;
    if !linked_repo.eq_ignore_ascii_case(repo) {
        return None;
    }
    let (oid, target) = blob.strip_prefix("/blob/")?.split_once('/')?;
    let link_path = if origin.is_before() {
        encode_path(source_path)
    } else {
        recorded.to_owned()
    };
    if (!is_oid(oid) && oid != revision)
        || (!origin.is_before() && oid != head)
        || target != format!("{link_path}#{range})")
    {
        return None;
    }
    let lines = quote
        .split('\n')
        .map(|line| line.strip_prefix("    "))
        .collect::<Option<Vec<_>>>()?;
    if lines.len() != crate::idx(end - start + 1) {
        return None;
    }
    let same = pr["headRefOid"] == head
        && (!origin.is_before() || pr["baseRefOid"] == base)
        && oid == revision;
    let source = pinned_source(changes, index, origin, revision, source_path);
    let found = source.as_deref().and_then(|s| {
        if same {
            s.lines()
                .skip(crate::idx(start - 1))
                .take(lines.len())
                .eq(lines.iter().copied())
                .then_some(start)
        } else {
            unique_start(s, &lines)
        }
    });
    Some(match found {
        Some(first) => Anchor {
            origin,
            start: first,
            end: first + (end - start),
            text,
        },
        None => Anchor {
            origin: SourceSide::After,
            start: 0,
            end: 0,
            text: body,
        },
    })
}

fn pinned_source<'a>(
    changes: &'a Changes,
    index: usize,
    origin: SourceSide,
    revision: &str,
    path: &str,
) -> Option<std::borrow::Cow<'a, str>> {
    use std::borrow::Cow;
    if let Some(SourceDocument::Diff { parsed, .. }) = changes.patches.get(index)
        && let Some(sources) = &parsed.sources
    {
        let blob = if origin.is_before() {
            &sources.old
        } else {
            &sources.new
        };
        return Some(Cow::Borrowed(&blob.as_ref()?.text));
    }
    let store = changes.revisions.store.as_ref()?;
    crate::git::show_blob(&store.root, revision, path).map(Cow::Owned)
}

// Include both line boundaries and check overlapping occurrences too.
fn unique_start(source: &str, lines: &[&str]) -> Option<u32> {
    let snippet = lines.join("\n");
    if !snippet.chars().any(char::is_alphanumeric) {
        return None;
    }
    let needle = format!("\n{snippet}\n");
    let mut haystack = String::with_capacity(source.len() + 2);
    haystack.push('\n');
    for line in source.lines() {
        haystack.push_str(line);
        haystack.push('\n');
    }
    let first = haystack.find(&needle)?;
    if haystack[first + 1..].contains(&needle) {
        return None;
    }
    u32::try_from(haystack[..=first].bytes().filter(|&b| b == b'\n').count()).ok()
}

#[test]
fn file_discussion_requires_a_unique_complete_quote() {
    let quote = &["alpha", "  beta"];
    assert_eq!(unique_start("shift\r\nalpha\r\n  beta", quote), Some(2));
    for source in [
        "alpha\n  beta\nalpha\n  beta",
        "alpha\n beta",
        "alpha",
        "xalpha\n  beta",
        "alpha\n  betax",
    ] {
        assert_eq!(unique_start(source, quote), None);
    }
    assert_eq!(unique_start("a\na\na", &["a", "a"]), None);
    assert_eq!(unique_start("}", &["}"]), None);
}
