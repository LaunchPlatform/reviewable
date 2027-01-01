//! Keep source snapshots in the window. Restarting never sends queued work.
use super::{Context, RequestStatus, Source, State};
use crate::ui::ai::Document;
use reviewable_ai::provider::Turn;
use std::sync::Arc;

pub(super) struct Waiting {
    pub(super) id: u64,
    pub(super) chat: usize,
    pub(super) active: Option<Document>,
    pub(super) page: Option<Document>,
    pub(super) source: Option<Source>,
    pub(super) tree: Option<Arc<crate::ui::pulls::tree::Tree>>,
}

impl super::Live {
    pub(in crate::ui::ai) fn queued(&self, chat: usize) -> bool {
        self.queue.iter().any(|w| w.chat == chat)
    }
}

impl State {
    pub(in crate::ui::ai) fn enqueue(&mut self, ctx: &Context, id: u64) {
        let Some(chat) = self.chat_and_notes.tool_tabs.active_chat_index else {
            return;
        };
        let repo = self.request_repo().cloned();
        let conversation = &mut self.chat_and_notes.tool_tabs.chats[chat];
        if !conversation.renamed
            && let [first] = conversation.turns.as_slice()
        {
            let pull = self
                .document
                .as_ref()
                .or(self.page.as_ref())
                .and_then(|d| d.view.pull.as_ref());
            conversation.title = title(&first.question, pull.map(|p| p.title.as_str()));
        }
        let Some(m) = conversation.turns.last_mut() else {
            return;
        };
        m.repo = repo;
        m.status = RequestStatus::Queued;
        self.live.queue.push(Waiting {
            id,
            chat,
            active: self.document.clone(),
            page: self.page.clone(),
            source: self.live.source.clone(),
            tree: self.live.tree.clone(),
        });
        self.advance_queue(ctx);
        ctx.request_repaint();
    }

    pub(in crate::ui::ai) fn advance_queue(&mut self, ctx: &Context) {
        // Skip blocked chats so an edit or a slow answer cannot stall another tab.
        while !self.live.busy() {
            let Some(index) = self.live.queue.iter().position(|waiting| {
                let turns = &self.chat_and_notes.tool_tabs.chats[waiting.chat].turns;
                let head = turns.partition_point(|m| m.status != RequestStatus::Queued);
                turns
                    .get(head)
                    .is_some_and(|m| m.id == waiting.id && m.edit.is_none())
                    && turns[..head]
                        .last()
                        .is_none_or(|m| m.status != RequestStatus::Pending)
            }) else {
                break;
            };
            let waiting = self.live.queue.remove(index);
            if self.chat_and_notes.tool_tabs.active_chat_index == Some(waiting.chat) {
                self.reveal_chat = Some(waiting.id);
            }
            self.dirty = true;
            self.prepare_live(ctx, waiting);
        }
    }

    pub(in crate::ui::ai) fn cancel_queued(&mut self, id: u64) {
        if let Some(i) = self.live.queue.iter().position(|w| w.id == id) {
            let waiting = self.live.queue.remove(i);
            let turns = &mut self.chat_and_notes.tool_tabs.chats[waiting.chat].turns;
            if let Some(index) = turns.iter().position(|m| m.id == id) {
                let removed = turns.remove(index);
                if let Some(prior) = removed.retry_of
                    && let Some(parent) = turns
                        .iter_mut()
                        .find(|m| m.id == prior && m.status == RequestStatus::Complete)
                {
                    parent.next = removed.resume;
                }
            }
            self.dirty = true;
        }
    }

    pub(super) fn history_for(&self, chat: usize, id: u64) -> Vec<Turn> {
        let turns = &self.chat_and_notes.tool_tabs.chats[chat].turns;
        let Some(index) = turns.iter().rposition(|m| m.id == id) else {
            return Vec::new();
        };
        let current = &turns[index];
        // Inline Reply targets the newest completed answer for this local note.
        // Keep the marker on the request-local copy so it expires with the turn.
        let mut reply_note_key = current.note_key.filter(|_| {
            current.resume.is_none() && current.revision.is_none() && current.hover.is_none()
        });
        // Retain intervening context, but only mark answers preceding the
        // original question, even when retrying an earlier retry.
        let mut retry_of = current.retry_of;
        let mut room = super::MAX;
        let mut history = Vec::new();
        for m in turns[..index].iter().rev() {
            if retry_of == Some(m.id) {
                retry_of = m.retry_of;
            }
            if m.status != RequestStatus::Complete
                || !m.conversational
                || m.repo != current.repo
                || m.answer.trim().is_empty()
            {
                continue;
            }
            let user = m.prompt.as_deref().unwrap_or(&m.question);
            let prefix =
                if retry_of.is_none() && reply_note_key.is_some() && m.note_key == reply_note_key {
                    reply_note_key = None;
                    "[Reply target of the final user message]\n"
                } else {
                    ""
                };
            let Some(left) = room.checked_sub(user.len() + prefix.len() + m.answer.len()) else {
                break;
            };
            room = left;
            history.push(Turn {
                user: user.into(),
                assistant: format!("{prefix}{}", m.answer),
            });
        }
        history
    }
}

// A local title never needs an extra inference or uploads PR metadata.
fn topic(text: &str, limit: usize) -> String {
    const FILLER: &[&str] = &[
        "the", "a", "an", "is", "are", "does", "do", "did", "please", "can", "could", "you",
        "this", "that", "to", "in", "of", "for", "how", "why", "what", "where", "would", "we",
        "it",
    ];
    let result = text
        .split_whitespace()
        .take(24)
        .map(|word| word.trim_matches(['?', '.', ',', ':', '!', '"', '`']))
        .filter(|word| !word.is_empty() && !FILLER.contains(&word.to_ascii_lowercase().as_str()))
        .take(limit)
        .collect::<Vec<_>>()
        .join(" ");
    if result.is_empty() {
        return text
            .split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
    }
    result
}

fn title(question: &str, pull: Option<&str>) -> String {
    let part = |text: &str, count, len| {
        let words = topic(text, count);
        if words.chars().count() > len {
            format!(
                "{}…",
                words.chars().take(len - 1).collect::<String>().trim_end()
            )
        } else {
            words
        }
    };
    let question = if question.trim() == "?" {
        "Explain selection"
    } else {
        question
    };
    if let Some(pr) = pull.filter(|p| !p.trim().is_empty()) {
        format!("{} · {}", part(question, 3, 19), part(pr, 3, 16))
    } else {
        part(question, 5, 32)
    }
}

#[cfg(test)]
mod tests {
    use super::{RequestStatus, State};
    use crate::ui::ai::ComposerDraft;

    #[test]
    fn reply_marks_only_the_latest_answer_for_its_note_for_one_request() {
        let mut state = State::default();
        for (note_key, answer) in [
            (Some(7), "Original answer"),
            (Some(7), "Homebrew on macOS"),
            (Some(8), "Unrelated answer"),
            (None, "Chat answer"),
        ] {
            let id = state
                .chat_and_notes
                .submit(note_key, ComposerDraft::default());
            let turn = state.chat_and_notes.turn(id).unwrap();
            turn.status = RequestStatus::Complete;
            turn.answer = answer.into();
        }
        let reply = state
            .chat_and_notes
            .submit(Some(7), ComposerDraft::default());
        let mut history = state.history_for(0, reply);
        history.reverse();
        let input = super::super::cli::prompt("", "Do we support that?", None, &history);
        assert_eq!(input.matches("Homebrew on macOS").count(), 1);
        assert_eq!(input.matches("Reply target").count(), 1);
        assert!(input.contains(
            r#"{"assistant":"[Reply target of the final user message]\nHomebrew on macOS"}"#
        ));

        let plain = state.chat_and_notes.submit(None, ComposerDraft::default());
        let history = state.history_for(0, plain);
        assert!(
            history
                .iter()
                .all(|turn| !turn.assistant.contains("Reply target"))
        );
    }
}
