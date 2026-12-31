//! Keep source snapshots in the window. Restarting never sends queued work.
use super::{Context, Source, State, Status};
use crate::ui::context::Document;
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

impl State {
    pub(in crate::ui::context) fn enqueue(&mut self, ctx: &Context, id: u64) {
        let Some(chat) = self.book.sessions.active else {
            return;
        };
        let repo = self.request_repo().cloned();
        let session = &mut self.book.sessions.chats[chat];
        let Some(m) = session.messages.last_mut() else {
            return;
        };
        m.repo = repo;
        m.status = Status::Queued;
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

    pub(in crate::ui::context) fn advance_queue(&mut self, ctx: &Context) {
        // Skip blocked chats so an edit or a slow answer cannot stall another tab.
        while !self.live.busy() {
            let Some(index) = self.live.queue.iter().position(|waiting| {
                let messages = &self.book.sessions.chats[waiting.chat].messages;
                let head = messages.partition_point(|m| m.status != Status::Queued);
                messages
                    .get(head)
                    .is_some_and(|m| m.id == waiting.id && m.edit.is_none())
                    && messages[..head]
                        .last()
                        .is_none_or(|m| m.status != Status::Pending)
            }) else {
                break;
            };
            let waiting = self.live.queue.remove(index);
            if self.book.sessions.active == Some(waiting.chat) {
                self.reveal_chat = Some(waiting.id);
            }
            let session = &mut self.book.sessions.chats[waiting.chat];
            if !session.renamed
                && let Some(first) = session.messages.first().filter(|m| m.id == waiting.id)
            {
                let pull = waiting
                    .active
                    .as_ref()
                    .or(waiting.page.as_ref())
                    .and_then(|doc| doc.view.pull.as_ref());
                session.title = title(&first.question, pull.map(|p| p.title.as_str()));
            }
            self.dirty = true;
            self.prepare_live(ctx, waiting);
        }
    }

    pub(in crate::ui::context) fn cancel_queued(&mut self, id: u64) {
        if let Some(i) = self.live.queue.iter().position(|w| w.id == id) {
            let waiting = self.live.queue.remove(i);
            let messages = &mut self.book.sessions.chats[waiting.chat].messages;
            if let Some(index) = messages.iter().position(|m| m.id == id) {
                let removed = messages.remove(index);
                if let Some(prior) = removed.retry_of
                    && let Some(parent) = messages
                        .iter_mut()
                        .find(|m| m.id == prior && m.status == Status::Complete)
                {
                    parent.next = removed.resume;
                }
            }
            self.dirty = true;
        }
    }

    pub(super) fn history_for(&self, chat: usize, id: u64) -> Vec<Turn> {
        let messages = &self.book.sessions.chats[chat].messages;
        let Some(index) = messages.iter().rposition(|m| m.id == id) else {
            return Vec::new();
        };
        let current = &messages[index];
        let mut room = super::MAX;
        let mut history = Vec::new();
        for m in messages[..index].iter().rev() {
            if m.status != Status::Complete
                || !m.conversational
                || m.repo != current.repo
                || m.answer.trim().is_empty()
            {
                continue;
            }
            let user = m.prompt.as_deref().unwrap_or(&m.question);
            let Some(left) = room.checked_sub(user.len() + m.answer.len()) else {
                break;
            };
            room = left;
            history.push(Turn {
                user: user.into(),
                assistant: m.answer.clone(),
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
