//! GitHub review threads and unsent drafts. A reply always points to the root's stable index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ComposerMode {
    #[default]
    Idle,
    AskAi,
    ReviewComment,
}

impl ComposerMode {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Idle => "Select lines",
            Self::AskAi => "Ask AI",
            Self::ReviewComment => "Review comment",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DraftSource {
    #[default]
    Pointer,
    Zen,
}

use crate::diff::SourceSide;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewTime {
    pub(crate) created: jiff::Timestamp,
    pub(crate) url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommentSubject {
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
    pub(crate) subject: CommentSubject,
    pub(crate) github_body: Option<String>,
    pub(crate) author: String,
    pub(crate) resolved: bool,
    pub(crate) can_toggle: bool,
    pub(crate) edit_id: Option<String>,
    pub(crate) last_edited_at: Option<String>,
    pub(crate) delete_id: Option<String>,
    pub(crate) github_thread_id: String,
    pub(crate) database_id: Option<u64>,
    pub(crate) root_comment_index: Option<usize>,
    pub(crate) submitted: bool,
    pub(crate) address: String,
    pub(crate) source_side: SourceSide,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    Unavailable,
    Ready,
    AddToPendingReview,
    PublishNow,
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
pub(crate) struct InlineDraft {
    pub(crate) excerpt: Option<Excerpt>,
    pub(crate) delivery: Delivery,
    /// Reopening a discarded range must never restore its editor undo stack.
    pub(crate) editor: u64,
    pub(crate) path: String,
    pub(crate) start_line: u32,
    pub(crate) end_line: u32,
    pub(crate) body: String,
    pub(crate) mode: ComposerMode,
    pub(crate) source: DraftSource,
    pub(crate) address: String,
    pub(crate) source_side: SourceSide,
    pub(crate) root_comment_index: Option<usize>,
    pub(crate) confirming: bool,
}

impl InlineDraft {
    pub(crate) fn from_lines(path: &str, anchor: u32, head: u32, source_side: SourceSide) -> Self {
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
            mode: ComposerMode::ReviewComment,
            source: DraftSource::Pointer,
            address: crate::symbols::line_note_address(None, path, start_line, end_line),
            source_side,
            root_comment_index: None,
            confirming: false,
        }
    }

    pub(crate) fn reply(index: usize, comment: &ReviewComment) -> Self {
        let mut draft = Self::from_lines(
            &comment.path,
            comment.start_line,
            comment.end_line,
            comment.source_side,
        );
        draft.address.clone_from(&comment.address);
        draft.root_comment_index = Some(comment.root_comment_index.unwrap_or(index));
        draft
    }

    pub(crate) fn has_text(&self) -> bool {
        !self.body.is_empty()
    }

    pub(crate) fn take_comment(&mut self) -> ReviewComment {
        ReviewComment {
            path: self.path.clone(),
            start_line: self.start_line,
            end_line: self.end_line,
            body: std::mem::take(&mut self.body),
            markdown: None,
            subject: if self.end_line == 0 {
                CommentSubject::File
            } else {
                CommentSubject::Lines
            },
            github_body: None,
            author: "You".into(),
            time: None,
            resolved: false,
            can_toggle: false,
            delete_id: None,
            edit_id: None,
            last_edited_at: None,
            github_thread_id: String::new(),
            database_id: None,
            submitted: false,
            root_comment_index: self.root_comment_index,
            address: self.address.clone(),
            source_side: self.source_side,
        }
    }
}

pub(crate) fn ordered_lines(anchor: u32, head: u32) -> (u32, u32) {
    (anchor.min(head), anchor.max(head))
}
