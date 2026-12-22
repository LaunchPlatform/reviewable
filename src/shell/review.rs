//! GitHub review threads and unsent drafts. A reply always points to the root's stable index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ComposerMode {
    #[default]
    Idle,
    Ask,
    Review,
}

impl ComposerMode {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Select lines",
            Self::Ask => "Ask AI",
            Self::Review => "Review comment",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DraftSource {
    #[default]
    Pointer,
    Zen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineOrigin {
    Review,
    Base,
}

impl LineOrigin {
    pub(crate) const fn is_base(self) -> bool {
        matches!(self, Self::Base)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewTime {
    pub(crate) created: jiff::Timestamp,
    pub(crate) url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewSubject {
    Lines,
    File,
    OutdatedFile,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewComment {
    pub(crate) time: Option<ReviewTime>,
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) body: String,
    pub(crate) markdown: Option<std::sync::Arc<super::markdown::Markdown>>,
    pub(crate) subject: ReviewSubject,
    pub(crate) github_body: Option<String>,
    pub(crate) author: String,
    pub(crate) resolved: bool,
    pub(crate) can_toggle: bool,
    pub(crate) edit_id: Option<String>,
    pub(crate) last_edited_at: Option<String>,
    pub(crate) delete_id: Option<String>,
    pub(crate) thread_id: String,
    pub(crate) database_id: Option<u64>,
    pub(crate) reply_to: Option<usize>,
    pub(crate) submitted: bool,
    pub(crate) address: String,
    pub(crate) side: u8,
    pub(crate) lines: LineOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    Unavailable,
    Ready,
    Queue,
    Publish,
    Sending,
    Failed(String),
}

/// Half-open scalar offsets on the draft's first and last source lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Excerpt {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewDraft {
    pub(crate) excerpt: Option<Excerpt>,
    pub(crate) delivery: Delivery,
    /// Reopening a discarded range must never restore its editor undo stack.
    pub(crate) editor: u64,
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) body: String,
    pub(crate) question: String,
    pub(crate) mode: ComposerMode,
    pub(crate) source: DraftSource,
    pub(crate) address: String,
    pub(crate) side: u8,
    pub(crate) lines: LineOrigin,
    pub(crate) reply_to: Option<usize>,
    pub(crate) confirming: bool,
}

impl ReviewDraft {
    pub(crate) fn from_lines(
        path: &str,
        anchor: u32,
        head: u32,
        side: u8,
        lines: LineOrigin,
    ) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_EDITOR: AtomicU64 = AtomicU64::new(1);
        let (start_line, end_line) = ordered_lines(anchor, head);
        Self {
            excerpt: None,
            delivery: Delivery::Unavailable,
            editor: NEXT_EDITOR.fetch_add(1, Ordering::Relaxed),
            path: path.to_owned(),
            start_line,
            end_line,
            body: String::new(),
            question: String::new(),
            mode: ComposerMode::Review,
            source: DraftSource::Pointer,
            address: crate::symbols::line_note_address(None, path, start_line, end_line),
            side,
            lines,
            reply_to: None,
            confirming: false,
        }
    }

    pub(crate) fn reply(index: usize, comment: &ReviewComment) -> Self {
        let mut draft = Self::from_lines(
            &comment.path,
            comment.start_line,
            comment.end_line,
            comment.side,
            comment.lines,
        );
        draft.address.clone_from(&comment.address);
        draft.reply_to = Some(comment.reply_to.unwrap_or(index));
        draft
    }

    pub(crate) fn has_text(&self) -> bool {
        !self.body.is_empty() || !self.question.is_empty()
    }

    pub(crate) fn pending(&mut self) -> ReviewComment {
        ReviewComment {
            path: self.path.clone(),
            start_line: self.start_line,
            end_line: self.end_line,
            body: std::mem::take(&mut self.body),
            markdown: None,
            subject: if self.end_line == 0 {
                ReviewSubject::File
            } else {
                ReviewSubject::Lines
            },
            github_body: None,
            author: "You".into(),
            time: None,
            resolved: false,
            can_toggle: false,
            delete_id: None,
            edit_id: None,
            last_edited_at: None,
            thread_id: String::new(),
            database_id: None,
            submitted: false,
            reply_to: self.reply_to,
            address: self.address.clone(),
            side: self.side,
            lines: self.lines,
        }
    }
}

pub(crate) fn ordered_lines(anchor: u32, head: u32) -> (u32, u32) {
    (anchor.min(head), anchor.max(head))
}
