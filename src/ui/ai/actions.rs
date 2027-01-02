//! Selection tools and permission-gated lookups shared by API and CLI providers.
use super::{Range, annotations};
use crate::shell::markdown::{Block, Markdown};
use reviewable_ai::provider::{
    Result,
    tools::{Host, Outcome, ROUNDS},
};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock, atomic::AtomicBool};

pub(super) const INVALID: &str = "Invalid review tool arguments. See AI request console.";
pub(super) const DENIED: &str = "Tool unavailable for this selection.";

pub(super) struct Event {
    pub name: &'static str,
    pub arguments: String,
    pub status: &'static str,
    pub result: String,
}
pub(super) type Log = Arc<[OnceLock<Event>; ROUNDS * super::live::PARTS]>;

// Keep the chat's bounded, session-only activity independent of console eviction.
// Neither arguments nor results should be retained by the transcript.
pub(super) type Activity = Arc<[OnceLock<super::ToolCall>; ROUNDS * super::live::PARTS]>;

#[derive(Default)]
pub(super) struct Actions {
    pub reviews: Option<super::reviews::Scope>,
    pub usage: reviewable_ai::provider::UsageLog,
    pub history: Option<super::live::history::History>,
    pub destination: String,
    pub explain: bool,
    pub access: Option<reviewable_ai::provider::Access>,
    pub files: Option<super::live::explore::ReviewFiles>,
    pub selected: Option<String>,
    pub current: Option<String>,
    pub log: Log,
    pub activity: Activity,
    pub wake: Option<egui::Context>,
}

pub(super) fn definition(name: &str, description: &str, properties: &Value) -> Value {
    let required: Vec<_> = properties
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
        .collect();
    json!({"type":"function","function":{"name":name,"description":description,
        "parameters":{"type":"object","additionalProperties":false,"properties":properties,"required":required}}})
}
fn page_text(raw: &str) -> String {
    use html5gum::{Token, Tokenizer};
    let mut out = String::new();
    let mut hidden = false;
    for token in Tokenizer::new(raw).flatten() {
        match token {
            Token::StartTag(tag) if matches!(tag.name.as_slice(), b"script" | b"style") => {
                hidden = true;
            }
            Token::EndTag(tag) if matches!(tag.name.as_slice(), b"script" | b"style") => {
                hidden = false;
            }
            Token::String(text) if !hidden => {
                out.push_str(&String::from_utf8_lossy(&text));
                out.push(' ');
            }
            _ => (),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Actions {
    pub(super) fn authorize(
        &self,
        permission: reviewable_ai::provider::Permission,
        detail: &str,
        call: &super::ToolCall,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        use reviewable_ai::provider::Permission;
        if permission == Permission::Off {
            return Err(DENIED);
        }
        if permission == Permission::Ask {
            let approval = call.approval.get_or_init(|| super::Approval {
                detail: format!("{}\n{detail}", self.destination),
                decision: OnceLock::new(),
            });
            if let Some(ctx) = &self.wake {
                ctx.request_repaint();
            }
            let start = std::time::Instant::now();
            loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err("Cancelled");
                }
                if let Some(&allowed) = approval.decision.get() {
                    return Ok(allowed);
                }
                if start.elapsed().as_secs() >= 120 {
                    return Err("Approval timed out.");
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        Ok(permission == Permission::Allow)
    }

    fn additional(
        &self,
        name: &str,
        args: &Value,
        call: &super::ToolCall,
        cancel: &AtomicBool,
    ) -> Result<Outcome> {
        use reviewable_ai::provider::{Permission, web};
        let access = self.access.ok_or(DENIED)?;
        let (permission, detail) = match name {
            "fetch_url" => (
                access.web,
                format!(
                    "Visit this URL and share the response with the model?\n{}",
                    web::destination(field(args, "url")?)?
                ),
            ),
            // Existing file grants never authorize revealing older chat text.
            "read_message" | "read_thread"
                if self.history.is_some() && access.files != Permission::Off =>
            {
                (
                    Permission::Ask,
                    format!(
                        "Share earlier questions and answers from this chat and repository?\n{name} {args}"
                    ),
                )
            }
            "read_file" | "search_review" => {
                let files = self.files.as_ref().ok_or(DENIED)?;
                let scope = if name == "search_review" {
                    "Search this file and available sources at this revision"
                } else if args["path"] == "@diff" {
                    "Share lines from both sides of the patch"
                } else {
                    "Share lines from this revision"
                };
                (
                    access.files,
                    format!("{scope}?\n{} · {}\n{name} {args}", files.scope, files.path),
                )
            }
            _ => return Err(DENIED),
        };
        if !self.authorize(permission, &detail, call, cancel)? {
            return Ok(Outcome::Evidence(
                "User declined. Answer without this result.".into(),
            ));
        }
        let mut text = match name {
            "read_message" | "read_thread" => {
                self.history.as_ref().ok_or(DENIED)?.lookup(name, args)?
            }
            "fetch_url" => page_text(&web::fetch(field(args, "url")?, cancel)?),
            "read_file" => self.files.as_ref().ok_or(DENIED)?.read(
                field(args, "path")?,
                args["start"].as_u64().filter(|n| *n > 0).ok_or(INVALID)?,
                cancel,
            )?,
            "search_review" => self
                .files
                .as_ref()
                .ok_or(DENIED)?
                .search(field(args, "query")?, cancel)?,
            _ => return Err(DENIED),
        };
        if text.is_empty() {
            text.push_str("No matches.");
        }
        text.truncate(text.floor_char_boundary(8192));
        Ok(Outcome::Evidence(text))
    }

    pub(super) fn lookup_tools(&self) -> Vec<Value> {
        use reviewable_ai::provider::Permission;
        let mut tools = vec![];
        if self.review_allowed() {
            super::reviews::Scope::definitions(&mut tools);
        }
        let Some(access) = self.access else {
            return tools;
        };
        let string = json!({"type":"string"});
        if self.history.is_some() && access.files != Permission::Off {
            tools.push(definition("read_message","Read an earlier turn in this chat and repository. For missing reply_to=tN use turn tN and byte offset 0. Follow Next offset for more.",&json!({"turn":string,"offset":{"type":"integer","minimum":0}})));
            tools.push(definition("read_thread","Read up to four excerpts ending at turn tN for the same AI annotation in this chat and repository.",&json!({"turn":string})));
        }
        if access.web != Permission::Off {
            tools.push(definition("fetch_url","Read a public HTTPS page. Never send private source, keys or conversation text in URLs.",&json!({"url":string})));
        }
        if access.files != Permission::Off
            && let Some(files) = &self.files
        {
            tools.push(definition("read_file",&format!("Read up to 120 lines starting at start. Use @file for the displayed side around line {}, @diff for the patch, or a path from search_review.",files.line),&json!({"path":string,"start":{"type":"integer","minimum":1}})));
            tools.push(definition("search_review","Search literal text in the active file and available source files. Returns paths and line numbers.",&json!({"query":string})));
        }
        tools
    }

    fn perform(&self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Outcome> {
        if name == "render_diagram" && self.current.is_none() {
            let source = field(args, "source")?;
            if source.contains("```") {
                return Err(INVALID);
            }
            let text = format!("```mermaid\n{source}\n```");
            if !matches!(
                Markdown::parse_cancelable(
                    &text,
                    cancel,
                    &mut crate::shell::markdown::DiagramBudget::default()
                )
                .0
                .as_slice(),
                [Block::Diagram(_)]
            ) {
                return Err(INVALID);
            }
            return Ok(Outcome::Display(text));
        }
        let selected = self.selected.as_deref().ok_or(DENIED)?;
        match name {
            "read_source" => {
                let start = args["start"].as_u64().ok_or(INVALID)?;
                let end = args["end"].as_u64().ok_or(INVALID)?;
                if start == 0
                    || end < start
                    || end - start >= 80
                    || end > u64::try_from(selected.split('\n').count()).map_err(|_| INVALID)?
                {
                    return Err(INVALID);
                }
                Ok(evidence(
                    selected
                        .split('\n')
                        .zip(1u64..)
                        .filter(|(_, n)| (start..=end).contains(n)),
                ))
            }
            "search_code" => {
                let query = field(args, "query")?;
                Ok(evidence(
                    selected
                        .split('\n')
                        .zip(1u64..)
                        .filter(|(l, _)| l.contains(query))
                        .take(20),
                ))
            }
            "annotate" if self.current.is_none() => {
                let scope = Range {
                    source_side: Some(crate::diff::SourceSide::After),
                    start: 1,
                    end: u32::MAX,
                };
                annotations::proposals(args, selected, &scope, 0).ok_or(INVALID)?;
                Ok(Outcome::Proposal)
            }
            "revise_annotation" => {
                let current = self.current.as_deref().ok_or(DENIED)?;
                annotations::replacement(args, current).ok_or(INVALID)?;
                Ok(Outcome::Proposal)
            }
            _ => Err(DENIED),
        }
    }
}

pub(super) fn field<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(INVALID)
}
fn evidence<'a>(lines: impl Iterator<Item = (&'a str, u64)>) -> Outcome {
    let mut text = String::new();
    for (line, n) in lines {
        let entry = format!("{n}: {line}\n");
        if text.len() + entry.len() > 8192 {
            const MORE: &str = "\n[Result shortened]";
            text.push_str(&entry[..entry.floor_char_boundary(8192 - text.len())]);
            text.truncate(text.floor_char_boundary((8192 - MORE.len()).min(text.len())));
            text.push_str(MORE);
            break;
        }
        text.push_str(&entry);
    }
    if text.is_empty() {
        text.push_str("No matches.");
    }
    Outcome::Evidence(text)
}
impl Host for Actions {
    fn usage(&self) -> reviewable_ai::provider::UsageLog {
        self.usage.clone()
    }
    fn definitions(&self) -> Vec<Value> {
        let mut tools = self.lookup_tools();
        if self.explain {
            return tools;
        }
        let string = json!({"type":"string"});
        let line = json!({"type":"integer","minimum":1});
        if self.selected.is_some() {
            tools.push(definition(
                "read_source",
                "Read up to 80 selected lines inclusive.",
                &json!({"start":line,"end":line}),
            ));
            tools.push(definition(
                "search_code",
                "Find up to 20 lines containing literal text.",
                &json!({"query":string}),
            ));
            if self.current.is_some() {
                tools.push(definition(
                    "revise_annotation",
                    "Propose replacement wording for the current note.",
                    &json!({"replace":string}),
                ));
            } else {
                let item = json!({
                    "type":"object",
                    "properties":{"quote":string,"note":string},
                    "required":["quote","note"],
                    "additionalProperties":false
                });
                tools.push(definition(
                    "annotate",
                    "Propose up to six notes. Quote unique exact substrings of selected text.",
                    &json!({"notes":{"type":"array","minItems":1,"maxItems":6,"items":item}}),
                ));
            }
        }
        if self.current.is_none() {
            tools.push(definition(
                "render_diagram",
                "Show a complete Mermaid diagram including its header, without fences.",
                &json!({"source":string}),
            ));
        }
        tools
    }

    fn invoke(&mut self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Outcome> {
        let arguments = args.to_string();
        let known = [
            "propose_review_comment",
            "list_review_proposals",
            "update_review_proposal",
            "delete_review_proposal",
            "read_message",
            "read_thread",
            "read_file",
            "search_review",
            "fetch_url",
            "read_source",
            "search_code",
            "annotate",
            "revise_annotation",
            "render_diagram",
        ]
        .into_iter()
        .find(|n| *n == name);
        let name = known.unwrap_or("unknown");
        let activity = Arc::clone(&self.activity);
        let call = activity.iter().find(|v| v.get().is_none()).map(|slot| {
            let call = slot.get_or_init(|| super::ToolCall {
                review: OnceLock::new(),
                approval: OnceLock::new(),
                name,
                status: OnceLock::new(),
            });
            if let Some(ctx) = &self.wake {
                ctx.request_repaint();
            }
            call
        });
        let count = match name {
            "list_review_proposals" => 0,
            "read_source"
            | "read_file"
            | "read_message"
            | "propose_review_comment"
            | "update_review_proposal" => 2,
            _ => 1,
        };

        let outcome = if known.is_none()
            || (self.explain
                && !matches!(
                    name,
                    "fetch_url" | "read_file" | "search_review" | "read_message" | "read_thread"
                )) {
            Err(DENIED)
        } else if arguments.len() > 16384 || args.as_object().is_none_or(|v| v.len() != count) {
            Err(INVALID)
        } else if matches!(
            name,
            "propose_review_comment"
                | "list_review_proposals"
                | "update_review_proposal"
                | "delete_review_proposal"
        ) {
            self.review(name, args, call.ok_or(DENIED)?, cancel)
        } else if matches!(
            name,
            "read_file" | "search_review" | "fetch_url" | "read_message" | "read_thread"
        ) {
            self.additional(name, args, call.ok_or(DENIED)?, cancel)
        } else {
            self.perform(name, args, cancel)
        };
        let (status, result) = match &outcome {
            Ok(Outcome::Evidence(text)) => ("Result", text.clone()),
            Ok(Outcome::Display(text)) => ("Rendered", text.clone()),
            Ok(Outcome::Proposal) => ("Proposed", "Review the proposed wording.".into()),
            Ok(_) => return Err(DENIED),
            Err(reason) => ("Rejected", (*reason).into()),
        };
        if let Some(call) = call {
            let _ = call.status.set(status);
        }
        if let Some(slot) = self.log.iter().find(|v| v.get().is_none()) {
            let _ = slot.set(Event {
                name,
                arguments: if arguments.len() > 16384 {
                    "Oversized arguments".into()
                } else {
                    arguments
                },
                status,
                result,
            });
        }
        if let Some(ctx) = &self.wake {
            ctx.request_repaint();
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    impl Actions {
        fn call(&mut self, name: &str, args: &Value) -> Result<Outcome> {
            self.invoke(name, args, &AtomicBool::new(false))
        }
    }

    #[test]
    fn reads_preserve_a_selected_blank_line_and_reject_out_of_bounds_ranges() {
        let mut host = Actions {
            selected: Some("first\nsecond\n".into()),
            ..Actions::default()
        };
        let Ok(Outcome::Evidence(text)) = host.call("read_source", &json!({"start":2,"end":3}))
        else {
            panic!("lost selected lines")
        };
        assert_eq!(text, "2: second\n3: \n");
        assert!(
            host.call("read_source", &json!({"start":1,"end":4}))
                .is_err()
        );
        assert_eq!(host.log[1].get().unwrap().status, "Rejected");
    }

    #[test]
    fn tools_are_scoped_to_the_selection_and_revision() {
        let mut tools = Actions::default();
        assert_eq!(tools.definitions().len(), 1);
        assert!(
            tools
                .call("read_source", &json!({"start":1,"end":1}))
                .is_err()
        );
        tools.selected = Some("one\ncheck()\none".into());
        assert!(
            tools
                .call(
                    "read_source",
                    &json!({"start":1,"end":1,"path":"elsewhere"})
                )
                .is_err()
        );
        assert!(
            tools
                .call(
                    "annotate",
                    &json!({"notes":[{"quote":"one","note":"ambiguous"}]})
                )
                .is_err()
        );
        let args = json!({"notes":[{"quote":"check()","note":"Verify."}]});
        assert!(matches!(
            tools.call("annotate", &args),
            Ok(Outcome::Proposal)
        ));
        let notes = annotations::proposals(
            &args,
            "one\ncheck()\none",
            &Range {
                source_side: Some(crate::diff::SourceSide::After),
                start: 9,
                end: 11,
            },
            0,
        )
        .unwrap();
        assert_eq!(notes[0].lines.start, 10);
        let replace = json!({"replace":"Revised."});
        assert!(tools.call("revise_annotation", &replace).is_err());
        tools.current = Some("Original.".into());
        assert!(
            tools
                .call(
                    "annotate",
                    &json!({"notes":[{"quote":"check()","note":"Verify."}]})
                )
                .is_err()
        );
        assert!(matches!(
            tools.call("revise_annotation", &replace),
            Ok(Outcome::Proposal)
        ));
    }

    #[test]
    fn large_review_read_returns_numbered_prefix() {
        let mut tools = Actions {
            selected: Some("界".repeat(4000)),
            ..Actions::default()
        };
        let Ok(Outcome::Evidence(text)) = tools.call("read_source", &json!({"start":1,"end":1}))
        else {
            panic!("missing evidence")
        };
        assert!(
            text.starts_with("1: 界") && text.ends_with("[Result shortened]") && text.len() <= 8192
        );
    }

    #[test]
    fn tool_annotation_rejects_positional_notes() {
        let mut tools = Actions {
            selected: Some("take()".into()),
            ..Actions::default()
        };
        assert!(
            tools
                .call("annotate", &json!({"notes":[["take()","note"]]}))
                .is_err()
        );
    }

    #[test]
    fn only_renderable_diagrams_are_accepted() {
        let mut tools = Actions::default();
        assert!(
            tools
                .call("render_diagram", &json!({"source":"a[Read] --> b[Check]"}))
                .is_err()
        );
        assert!(matches!(
            tools.call("render_diagram", &json!({"source":"flowchart TD\nA --> B"})),
            Ok(Outcome::Display(_))
        ));
    }
}
