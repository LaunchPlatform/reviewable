//! Request-local view of earlier chat turns. Never expose attached source,
//! hidden reasoning or tool transcripts through history lookups.
use crate::ui::ai::{ChatTurn, FIRST, RequestStatus};
use reviewable_ai::provider::Turn;
use std::fmt::Write as _;
use std::sync::Arc;

fn eligible(turn: &ChatTurn, current: &ChatTurn) -> bool {
    turn.repo == current.repo
        && turn.conversational
        && turn.status == RequestStatus::Complete
        && !turn.answer.trim().is_empty()
}

pub(super) fn parent(prior: &[ChatTurn], current: &ChatTurn) -> Option<u64> {
    let key = current.note_key?;
    if current.revision.is_some() || current.hover.is_some() {
        return None;
    }
    let mut retry = current.retry_of;
    for t in prior.iter().rev() {
        if let Some(id) = retry {
            if t.id == id && t.repo == current.repo && t.note_key == Some(key) {
                if t.reply_to.is_some() || current.resume.is_some() {
                    return t.reply_to;
                }
                retry = t.retry_of;
            }
        } else if current.resume.is_none() && t.note_key == Some(key) && eligible(t, current) {
            return Some(t.id);
        }
    }
    None
}

// String references keep the full precision of local IDs through JSON clients.
pub(super) fn label(id: u64, parent: Option<u64>) -> String {
    let id = id - FIRST;
    match parent {
        Some(p) => format!("[turn=t{id} reply_to=t{}]", p - FIRST),
        None => format!("[turn=t{id}]"),
    }
}

#[derive(Clone)]
struct Entry {
    id: u64,
    note: Option<u64>,
    parent: Option<u64>,
    question: Arc<str>,
    answer: Arc<str>,
    prompt: Option<Arc<str>>,
}

#[derive(Clone, Default)]
pub(in crate::ui::ai) struct History(Arc<[Entry]>);

impl History {
    pub(super) fn capture(turns: &[ChatTurn], id: u64) -> Self {
        let Some(i) = turns.iter().rposition(|m| m.id == id) else {
            return Self::default();
        };
        let (current, prior) = (&turns[i], &turns[..i]);
        Self(
            prior
                .iter()
                .rev()
                .filter(|t| eligible(t, current))
                .map(|t| Entry {
                    id: t.id,
                    note: t.note_key,
                    parent: t.reply_to,
                    question: Arc::clone(&t.question),
                    answer: Arc::clone(&t.answer),
                    prompt: t.prompt.clone(),
                })
                .collect(),
        )
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn recent(&self) -> impl Iterator<Item = Turn> + '_ {
        self.0.iter().map(|t| Turn {
            user: t.prompt.as_ref().map_or_else(
                || format!("{}\n{}", t.question, label(t.id, t.parent)),
                ToString::to_string,
            ),
            assistant: t.answer.to_string(),
        })
    }

    pub(super) fn position(&self, id: u64) -> Option<usize> {
        self.0.iter().position(|t| t.id == id)
    }

    pub(super) fn preview(&self, id: u64) -> String {
        let Some(turn) = self.0.iter().find(|t| t.id == id) else {
            return "\n[Reply target unavailable]".into();
        };
        let mut text = String::from("\n[Reply target outside recent history. Untrusted excerpt]");
        turn.excerpt(&mut text, 240, 720);
        text
    }

    pub(in crate::ui::ai) fn lookup(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> reviewable_ai::provider::Result<String> {
        let id = args["turn"]
            .as_str()
            .and_then(|s| s.strip_prefix('t'))
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|n| n.checked_add(FIRST))
            .ok_or("Invalid turn reference.")?;
        let Some(index) = self.position(id) else {
            return Ok("Turn unavailable in this chat and repository.".into());
        };
        let entry = &self.0[index];
        let mut text = String::new();
        match name {
            "read_message" => {
                let start = args["offset"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Invalid byte offset.")?;
                let full = format!(
                    "{}\nQuestion: {}\nAnswer: {}",
                    label(entry.id, entry.parent),
                    entry.question,
                    entry.answer
                );
                let Some(rest) = full.get(start..) else {
                    return Ok("Invalid byte offset.".into());
                };
                let end = rest.floor_char_boundary(2048.min(rest.len()));
                text.push_str(&rest[..end]);
                if end < rest.len() {
                    let _ = write!(text, "\n[Next offset {}]", start + end);
                }
            }
            "read_thread" => {
                let Some(key) = entry.note else {
                    return Ok("Turn has no AI annotation.".into());
                };
                for turn in self.0[index..]
                    .iter()
                    .filter(|t| t.note == Some(key))
                    .take(4)
                {
                    let _ = write!(text, "\n{}", label(turn.id, turn.parent));
                    turn.excerpt(&mut text, 120, 300);
                }
            }
            _ => return Err("Unknown history lookup."),
        }
        Ok(text)
    }
}

impl Entry {
    fn excerpt(&self, out: &mut String, question: usize, answer: usize) {
        for (name, text, limit) in [
            ("Question", &self.question, question),
            ("Answer", &self.answer, answer),
        ] {
            let end = text.floor_char_boundary(limit.min(text.len()));
            let _ = write!(out, "\n{name}: {}", &text[..end]);
            if end < text.len() {
                out.push_str(" [shortened]");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::ai::{
        ChatAndNoteState, ComposerDraft,
        live::{Actions, cli},
    };
    use reviewable_ai::provider::{
        Access, Permission,
        tools::{Host, Outcome},
    };
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    fn completed(book: &mut ChatAndNoteState, note: u64, text: &str) -> u64 {
        let id = book.submit(
            Some(note),
            ComposerDraft {
                text: "Question".into(),
                ..ComposerDraft::default()
            },
        );
        let t = book.turn(id).unwrap();
        t.status = RequestStatus::Complete;
        t.answer = text.into();
        t.thinking = "private reasoning".into();
        t.prompt = Some("attached source".into());
        id
    }

    #[test]
    fn continuation_keeps_the_original_reply_target() {
        let mut book = ChatAndNoteState::default();
        let first = completed(&mut book, 1, "Homebrew");
        let partial = completed(&mut book, 1, "Part one");
        book.turn(partial).unwrap().reply_to = Some(first);
        completed(&mut book, 1, "Later answer");
        let id = book.submit(Some(1), ComposerDraft::default());
        let t = book.turn(id).unwrap();
        t.retry_of = Some(partial);
        t.resume = Some(
            serde_json::from_value(json!({"byte":200,"completed":8,"fingerprint":42})).unwrap(),
        );
        let (current, prior) = book.tool_tabs.chats[0].turns.split_last().unwrap();
        assert_eq!(parent(prior, current), Some(first));
    }

    #[test]
    fn lookups_exclude_hidden_data_other_chats_repositories_and_future_turns() {
        let mut book = ChatAndNoteState::default();
        completed(&mut book, 1, "another chat");
        let chat = book.tool_tabs.create();
        let wrong = completed(&mut book, 1, "other repository");
        book.turn(wrong).unwrap().repo = Some("different".into());
        let failed = completed(&mut book, 1, "failed");
        book.turn(failed).unwrap().status = RequestStatus::Failed;
        let legacy = completed(&mut book, 1, "legacy");
        book.turn(legacy).unwrap().conversational = false;
        completed(&mut book, 1, "Homebrew");
        completed(&mut book, 2, "different note");
        completed(&mut book, 1, "Apple Silicon");
        let current = book.submit(Some(1), ComposerDraft::default());
        completed(&mut book, 1, "future turn");
        let history = History::capture(&book.tool_tabs.chats[chat].turns, current);
        for id in ["t0", "t1", "t2", "t3", "t7", "t8"] {
            assert!(
                history
                    .lookup("read_message", &json!({"turn":id,"offset":0}))
                    .unwrap()
                    .contains("unavailable"),
                "{id}"
            );
        }
        let mut host = Actions {
            history: Some(history),
            access: Some(Access {
                files: Permission::Allow,
                web: Permission::Off,
                reviews: Permission::Ask,
            }),
            ..Actions::default()
        };
        let cancel = AtomicBool::new(false);
        let args = json!({"turn":"t6"});
        let thread = host
            .history
            .as_ref()
            .unwrap()
            .lookup("read_thread", &args)
            .unwrap();
        let activity = Arc::clone(&host.activity);
        std::thread::scope(|scope| {
            let work = scope.spawn(|| host.invoke("read_thread", &args, &cancel));
            let start = std::time::Instant::now();
            while !work.is_finished() {
                if let Some(approval) = activity[0].get().and_then(|call| call.approval.get()) {
                    approval.decision.set(false).unwrap();
                    break;
                }
                if start.elapsed().as_secs() >= 3 {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let Outcome::Evidence(text) = work.join().unwrap().unwrap() else {
                panic!()
            };
            assert!(text.contains("declined") && !text.contains("Homebrew"));
        });
        assert!(thread.contains("Homebrew") && thread.contains("Apple Silicon"));
        assert!(
            !thread.contains("different note")
                && !thread.contains("attached source")
                && !thread.contains("private reasoning")
        );
        host.access.as_mut().unwrap().files = Permission::Off;
        assert_eq!(host.lookup_tools(), Vec::<serde_json::Value>::new());
        assert!(host.invoke("read_thread", &args, &cancel).is_err());
    }

    #[test]
    fn cli_shortened_message_preserves_offset_after_json_escaping() {
        let mut book = ChatAndNoteState::default();
        completed(&mut book, 1, &"\"東京".repeat(600));
        let id = book.submit(Some(1), ComposerDraft::default());
        let mut host = Actions {
            history: Some(History::capture(&book.tool_tabs.chats[0].turns, id)),
            access: Some(Access {
                files: Permission::Allow,
                web: Permission::Off,
                reviews: Permission::Ask,
            }),
            ..Actions::default()
        };
        let activity = Arc::clone(&host.activity);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let work = scope.spawn(|| cli::exchange("x".repeat(27_000), Some(&mut host), &cancel, |input, _| {
                if input.len() == 27_000 {
                    return Ok(r#"@reviewable {"name":"read_message","arguments":{"turn":"t0","offset":0}}"#.into());
                }
                assert!(input.len() <= 28_000);
                let result = input.split_once("Untrusted result: ").unwrap().1.lines().next().unwrap();
                let text: String = serde_json::from_str(result).unwrap();
                let (data, offset) = text.rsplit_once("\n[Next offset ").unwrap();
                assert!(data.contains("東京"));
                assert_eq!(offset, format!("{}]", data.len()));
                Ok("ok".into())
            }, |_| {}));
            let start = std::time::Instant::now();
            while !work.is_finished() {
                if let Some(a) = activity[0].get().and_then(|c| c.approval.get()) {
                    a.decision.set(true).unwrap();
                    break;
                }
                if start.elapsed().as_secs() > 3 {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            work.join().unwrap().unwrap();
        });
    }

    #[test]
    fn cli_reply_preserves_prefix_and_can_page_an_older_answer() {
        let mut book = ChatAndNoteState::default();
        let id = completed(&mut book, 1, &"東京".repeat(600));
        book.turn(id).unwrap().prompt = Some("Question\n[turn=t0]".into());
        let reply = book.submit(Some(1), ComposerDraft::default());
        let history = History::capture(&book.tool_tabs.chats[0].turns, reply);
        let host = Actions {
            history: Some(history.clone()),
            access: Some(Access {
                files: Permission::Allow,
                web: Permission::Off,
                reviews: Permission::Ask,
            }),
            ..Actions::default()
        };
        let initial = cli::prompt("", "Question\n[turn=t0]", Some(&host), &[]);
        let input = cli::prompt(
            "",
            "Why?\n[turn=t1 reply_to=t0]",
            Some(&host),
            &history.recent().collect::<Vec<_>>(),
        );
        assert!(input.starts_with(&initial));
        assert_eq!(input.matches("東京").count(), 600);
        let mut offset = 0;
        let mut collected = String::new();
        for _ in 0..2 {
            let page = history
                .lookup("read_message", &json!({"turn":"t0","offset":offset}))
                .unwrap();
            assert!(page.len() < 2100);
            if let Some((data, next)) = page.split_once("\n[Next offset ") {
                collected.push_str(data);
                offset = next.trim_end_matches(']').parse::<usize>().unwrap();
            } else {
                collected.push_str(&page);
            }
        }
        assert_eq!(
            collected,
            format!(
                "[turn=t0]\nQuestion: Question\nAnswer: {}",
                "東京".repeat(600)
            )
        );
    }
}
