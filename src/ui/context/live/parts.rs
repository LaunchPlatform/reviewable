//! Build provider-sized prompts on the preparation worker. The original text
//! stays separate for tools, exact quote resolution and source coordinates.
use super::{LARGE, PreparedRequest, Result, STALE};
use crate::diff::{LineKind, ParsedDiff};
use reviewable_ai::provider::{Turn, context, tools};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

pub(in crate::ui::context) const PARTS: usize = 8;
const SMALL: &str = "Too little model context for this question. Check the context window and output limit in Generation options.";
const HEADER: usize = 192;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(in crate::ui::context) struct Cursor {
    byte: usize,
    pub(super) completed: usize,
    fingerprint: u64,
}

#[derive(Default)]
pub(in crate::ui::context) struct Parts {
    pub(super) history: Vec<Turn>,
    pub(super) prompts: Vec<String>,
    pub(super) next: Option<Cursor>,
}
impl From<String> for Parts {
    fn from(prompt: String) -> Self {
        Self {
            history: Vec::new(),
            prompts: vec![prompt],
            next: None,
        }
    }
}

pub(super) fn patch(diff: &ParsedDiff, cancel: &AtomicBool) -> Result<String> {
    if diff.binary {
        return Err(STALE);
    }
    let rebuilt;
    let diff = if diff.note.is_some()
        && let Some(sources) = &diff.sources
    {
        let raw = crate::git::full_file_diff(
            sources.old.as_ref().map(|b| b.text.as_str()),
            sources.new.as_ref().map(|b| b.text.as_str()),
        )
        .map_err(|_| STALE)?;
        rebuilt = crate::diff::parse_rows(&raw);
        &rebuilt
    } else {
        diff
    };
    let mut out = String::new();
    let changed = |kind| matches!(kind, LineKind::Added | LineKind::Removed);
    let mut in_hunk = false;
    for (i, line) in diff.lines.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        if line.hunk_break || line.kind == LineKind::HunkHeader {
            in_hunk = false;
        }
        if line.kind == LineKind::HunkHeader {
            continue;
        }
        if !changed(line.kind)
            && !diff.lines[i.saturating_sub(2)..=(i + 2).min(diff.lines.len() - 1)]
                .iter()
                .any(|l| changed(l.kind))
        {
            in_hunk = false;
            continue;
        }
        if line.text.contains('\0')
            || (diff.sources.is_none() && line.text.contains(char::REPLACEMENT_CHARACTER))
        {
            return Err(STALE);
        }
        if !in_hunk {
            let mut rows = diff.lines[i..].iter().enumerate().take_while(|(n, row)| {
                (*n == 0 || !row.hunk_break) && row.kind != LineKind::HunkHeader
            });
            let old = rows.clone().find_map(|(_, l)| l.old_no).unwrap_or(0);
            let new = rows.find_map(|(_, l)| l.new_no).unwrap_or(0);
            let _ = writeln!(out, "@@ -{old} +{new} @@");
            in_hunk = true;
        }
        out.push(match line.kind {
            LineKind::Added => '+',
            LineKind::Removed => '-',
            _ => ' ',
        });
        out.push_str(&line.text);
        out.push('\n');
    }
    Ok(out)
}

use super::{ModelProvider, ProviderKind};

impl PreparedRequest {
    fn budget(&self) -> usize {
        let mut budget = match &self.target {
            ModelProvider::Api(api) => context::input_budget(api),
            ModelProvider::Cli(_) => context::window_budget(32768, None),
        }
        .saturating_sub(self.system().len());
        if let Some(host) = &self.tools {
            budget = budget.saturating_sub(
                tools::configuration(
                    match &self.target {
                        ModelProvider::Api(api) => Some(api.protocol),
                        ModelProvider::Cli(_) => None,
                    },
                    host,
                )
                .to_string()
                .len(),
            );
            // Leave room for a read/search result and its call envelope.
            // On small windows keep more of a diff hunk intact. The transport
            // still validates the full exchange before sending evidence.
            let divisor = if self.patch.is_some() { 6 } else { 3 };
            budget -= (budget / divisor).min(8192);
        }
        budget
    }

    // Keep a contiguous suffix of complete exchanges. The current question,
    // attachments and tool allowance take priority over older turns.
    pub(super) fn fit_history(&mut self, newest_first: Vec<Turn>, provider_kind: ProviderKind) {
        let used = self
            .parts
            .prompts
            .iter()
            .map(String::len)
            .max()
            .unwrap_or_default();
        let mut room = self.budget().saturating_sub(used);
        if matches!(provider_kind, ProviderKind::Cli) {
            room = room.min(24000usize.saturating_sub(used));
        }
        for turn in newest_first {
            let cost = if matches!(provider_kind, ProviderKind::Cli) {
                serde_json::json!(&turn).to_string().len() + 128
            } else {
                turn.cost()
            };
            let Some(left) = room.checked_sub(cost) else {
                break;
            };
            room = left;
            self.parts.history.push(turn);
        }
        self.parts.history.reverse();
    }

    pub(super) fn plan(&self, cancel: &AtomicBool) -> Result<Parts> {
        let mut intro = self.question.clone();
        if let Some(label) = &self.citation {
            let _ = write!(intro, "\n\nSource: {label}");
        }
        if let Some(current) = &self.current_note {
            intro.push_str("\n\nRevise this note (untrusted current text):\n");
            intro.push_str(current);
        }
        let budget = self.budget();
        if intro.len() > budget {
            return Err(SMALL);
        }
        let Some(source) = self.source.as_deref() else {
            if let (Some(path), Some(patch)) = (&self.path, &self.patch) {
                let _ = write!(
                    intro,
                    "\n\nFile {path:?}, visible patch only (possibly shortened). Explain these changes in prose.\n"
                );
                if self.resume.is_none() && intro.len() + patch.len() <= budget {
                    intro.push_str(patch);
                    return Ok(intro.into());
                }
                return split(&intro, patch, budget, self.resume, self, cancel);
            }
            if self.resume.is_some() {
                return Err(STALE);
            }
            return Ok(intro.into());
        };
        let mut body = source;
        if let Some(path) = &self.path {
            let count = source.split('\n').count();
            if let Some(patch) = self.patch.as_deref().filter(|s| !s.is_empty()) {
                let side = if self.side == Some(crate::diff::SourceSide::Before) {
                    "before"
                } else {
                    "after"
                };
                let _ = write!(
                    intro,
                    "\n\nFile {path:?}, {side} line count {count}. Diff (- removed, + added, space unchanged). Quote exact {side} source without diff markers.\n"
                );
                body = patch;
            } else if self.resume.is_none()
                && source.len() + intro.len() + HEADER > budget
                && self.tools.is_some()
                && !self.explain_only()
            {
                let _ = write!(
                    intro,
                    "\n\nFile {path:?}, {count} lines. Use search_code and read_source to inspect the file before answering."
                );
                if intro.len() > budget {
                    return Err(SMALL);
                }
                return Ok(intro.into());
            } else {
                intro.push_str("\n\nSource excerpt:\n");
            }
        } else {
            intro.push_str("\n\nSource excerpt:\n");
        }
        if self.resume.is_none() && intro.len() + body.len() <= budget {
            intro.push_str(body);
            return Ok(intro.into());
        }
        if let Some((selected, _)) = &self.selection {
            // Surrounding lines are optional. Keep the original selection
            // and column for proposal resolution even when the excerpt is huge.
            body = selected;
            if self.resume.is_none() && intro.len() + body.len() <= budget {
                intro.push_str(body);
                return Ok(intro.into());
            }
        }
        if self.current_note.is_some() {
            return Err(SMALL);
        }
        split(&intro, body, budget, self.resume, self, cancel)
    }
}

// Each part is a separate inference. Recover the position from the last
// generated hunk header, even when resuming halfway through a long line.
fn position(full: &str, offset: usize) -> Option<String> {
    let sent = &full[..offset];
    let start = sent.rfind('\n').map_or(0, |n| n + 1);
    let op = full.as_bytes()[start];
    if op == b'@' {
        return None;
    }
    let before = &sent[..start];
    let header = before.rfind("\n@@ ").map_or(0, |n| n + 1);
    let mut rows = before[header..].lines();
    let (old, new) = rows
        .next()?
        .strip_prefix("@@ -")?
        .strip_suffix(" @@")?
        .split_once(" +")?;
    let mut old = old.parse::<usize>().ok()?;
    let mut new = new.parse::<usize>().ok()?;
    for row in rows {
        old += usize::from(!row.starts_with('+'));
        new += usize::from(!row.starts_with('-'));
    }
    let kind = match op {
        b'-' => format!("removed line {old}"),
        b'+' => format!("added line {new}"),
        _ => format!("unchanged line {old}/{new}"),
    };
    let prefix = if start < offset { "continued " } else { "" };
    Some(format!("; {prefix}{kind} (old {old}, new {new})"))
}

fn split(
    intro: &str,
    full: &str,
    budget: usize,
    resume: Option<Cursor>,
    request: &PreparedRequest,
    cancel: &AtomicBool,
) -> Result<Parts> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    // Bind the cursor to the displayed patch and the complete local tool scope.
    // A changed model window may change part boundaries, never the resume byte.
    let mut hasher = DefaultHasher::new();
    (&request.path, &request.source, &request.patch).hash(&mut hasher);
    let fingerprint = hasher.finish();
    let cursor = resume.unwrap_or(Cursor {
        byte: 0,
        completed: 0,
        fingerprint,
    });
    if cursor.fingerprint != fingerprint || cursor.completed > full.len() {
        return Err(STALE);
    }
    let (sent, mut body) = full.split_at_checked(cursor.byte).ok_or(STALE)?;
    if body.is_empty() {
        return Err(STALE);
    }

    let room = budget.saturating_sub(intro.len() + HEADER);
    if room < 256 {
        return Err(SMALL);
    }
    let mut prompts = vec![];
    let mut line = 1 + sent.matches('\n').count();
    while !body.is_empty() && prompts.len() < PARTS {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled");
        }
        let end = body.floor_char_boundary(room.min(body.len()));
        let mut take = end;
        if end < body.len() {
            let chunk = &body[..end];
            take = chunk
                .rfind("\n@@ ")
                .or_else(|| chunk.rfind('\n'))
                .map_or(end, |n| n + 1);
            if chunk.starts_with("@@ ") && chunk[..take].lines().count() == 1 {
                // Do not send only a hunk header when the first line is huge.
                take = end;
            }
        }
        let (part, rest) = body.split_at(take);
        let location = if request.patch.as_ref().is_some_and(|p| !p.is_empty()) {
            position(full, full.len() - body.len()).unwrap_or_default()
        } else {
            String::new()
        };
        prompts.push(format!(
            "{intro}\n[Part {} starting at excerpt row {line}{location}. Review only this part.]\n{part}",
            cursor.completed + prompts.len() + 1
        ));
        line += part.matches('\n').count();
        body = rest;
    }
    if prompts.is_empty() {
        return Err(LARGE);
    }
    let next = (!body.is_empty()).then_some(Cursor {
        byte: full.len() - body.len(),
        completed: cursor.completed + prompts.len(),
        fingerprint,
    });
    Ok(Parts {
        prompts,
        next,
        history: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(source: &str) -> PreparedRequest {
        PreparedRequest {
            links: None,
            citation: None,
            hover: None,
            resume: None,
            parts: Parts::default(),
            patch: None,
            path: Some("cache.rs".into()),
            tools: None,
            current_note: None,
            selection: None,
            id: 3,
            question: "?".into(),
            source: Some(source.to_owned()),
            side: None,
            target: ModelProvider::Api(reviewable_ai::provider::ApiModelConfig::default()),
        }
    }

    #[test]
    fn method_header_in_diff_includes_body_from_the_selected_side() {
        use super::super::{Location, Range, Source};
        let cancel = AtomicBool::new(false);
        let source = Source::Diff(std::sync::Arc::new(crate::diff::parse_unified(
            "@@ -1,4 +1,4 @@\n fn poll_background(&mut self) {\n-    self.old();\n+    self.updated();\n }\n fn unrelated() {}\n",
        )));
        let location = Location {
            document: crate::ui::context::tests::document(),
            lines: Some(Range {
                start: 1,
                end: 1,
                source_side: Some(crate::diff::SourceSide::After),
            }),
        };
        let mut req = request("");
        req.path = None;
        req.attach(
            &source,
            &location,
            None,
            reviewable_ai::provider::Permission::Allow,
            &cancel,
        )
        .unwrap();
        let prompt = &req.plan(&cancel).unwrap().prompts[0];
        assert!(prompt.contains("self.updated();"), "{prompt}");
        assert!(!prompt.contains("self.old()") && !prompt.contains("unrelated"));
    }

    #[test]
    fn large_review_preserves_tiny_selection() {
        let mut req = request(&format!("{}call()", "a".repeat(70000)));
        req.path = None;
        req.selection = Some(("call()".into(), 70000));
        let parts = req.plan(&AtomicBool::new(false)).unwrap();
        assert_eq!(parts.prompts.len(), 1);
        assert!(parts.prompts[0].contains("call()") && !parts.prompts[0].contains("aaaa"));
    }

    #[test]
    fn large_review_preserves_operations() {
        let cancel = AtomicBool::new(false);
        let mut req = request("b");
        req.patch = Some(format!(
            "@@ -34 +81 @@\n-{}\n+{}\n",
            "a".repeat(9000),
            "b".repeat(9000)
        ));
        let split = req.plan(&cancel).unwrap();
        assert!(
            split
                .prompts
                .iter()
                .any(|p| p.contains("continued removed line 34") && p.contains("aaaa"))
        );
        assert!(
            split
                .prompts
                .iter()
                .any(|p| p.contains("continued added line 81") && p.contains("bbbb"))
        );
    }

    #[test]
    fn continuation_survives_a_window_change_without_repeating_or_skipping_unicode() {
        let cancel = AtomicBool::new(false);
        let source = "界".repeat(19000);
        let mut req = request(&source);
        let first = req.plan(&cancel).unwrap();
        assert_eq!(first.prompts.len(), 8);
        req.resume = Some(first.next.unwrap());
        if let ModelProvider::Api(api) = &mut req.target {
            api.context_tokens = Some(32768);
        }
        let second = req.plan(&cancel).unwrap();
        assert!(second.next.is_none() && second.prompts[0].contains("[Part 9 "));
        let text: String = first
            .prompts
            .iter()
            .chain(&second.prompts)
            .map(|p| p.split_once("only this part.]\n").unwrap().1)
            .collect();
        assert_eq!(text.len(), source.len());
        assert_eq!(text, source);
        req.source.as_mut().unwrap().push('x');
        assert!(matches!(req.plan(&cancel), Err(STALE)));
    }
}
