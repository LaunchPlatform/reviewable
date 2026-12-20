//! GitHub file threads for expanded context. See LaunchPlatform/reviewable#140.
use super::{Center, Changes, Failure};
use crate::diff::ParsedDiff;
use crate::shell::{Delivery, LineOrigin, ReviewDraft};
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
const MARK: &str = "\n\n<!-- reviewable-range-v1 ";
pub(super) struct Source {
    parsed: Arc<ParsedDiff>,
    revision: String,
    path: String,
}

impl Source {
    pub(super) fn new(changes: &Changes, i: usize, draft: &ReviewDraft) -> Result<Self, Delivery> {
        let Some(Center::Diff { parsed, .. }) = changes.patches.get(i) else {
            return Err(Delivery::Failed(
                "Reopen the diff to quote the selected lines.".into(),
            ));
        };
        let (revision, path) = if draft.lines.is_base() {
            (
                &changes.revisions.base,
                changes.files[i].old_path.as_ref().unwrap_or(&draft.path),
            )
        } else {
            (&changes.revisions.head, &draft.path)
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
        draft: &ReviewDraft,
        repo: &str,
        head: &str,
        base: &str,
    ) -> Result<String, Failure> {
        let original = draft.lines.is_base();
        let (start, end) = (draft.start_line, draft.end_line);
        let side = if original { "Original" } else { "Current" };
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
            let number = if original { line.old_no } else { line.new_no };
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
    pub origin: LineOrigin,
    pub start: u32,
    pub end: u32,
    pub text: &'a str,
}

// Only interpret our own versioned suffix on FILE subjects. Never follow a URL
// supplied by a comment, or infer a location from a free-form Markdown link.
pub(super) fn anchor<'a>(body: &'a str, path: &str, pr: &serde_json::Value) -> Option<Anchor<'a>> {
    let (text, suffix) = body.strip_suffix(NOTE)?.rsplit_once(MARK)?;
    let (marker, _) = suffix.split_once(" -->\n")?;
    let mut fields = marker.split_ascii_whitespace();
    let head = fields.next()?;
    let base = fields.next()?;
    let origin = match fields.next()? {
        "Original" if pr["baseRefOid"] == base => LineOrigin::Base,
        "Current" => LineOrigin::Review,
        _ => return None,
    };
    let start = fields.next()?.parse::<u32>().ok()?;
    let end = fields.next()?.parse::<u32>().ok()?;
    if fields.next()? != encode_path(path)
        || fields.next().is_some()
        || start == 0
        || end < start
        || i32::try_from(end).is_err()
        || pr["headRefOid"] != head
    {
        return None;
    }
    Some(Anchor {
        origin,
        start,
        end,
        text,
    })
}
