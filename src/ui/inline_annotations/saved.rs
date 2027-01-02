//! A GitHub thread occupies one inline block, including its reply editor.
use super::{CommentEditor, EditAction, InlineAnnotationUi, InlineDraft, ReviewComment, thread};
use crate::shell::CommentSubject;
use crate::ui::kit::{AnnotationKind, HoverActions, accent};
use egui::Ui;
use thread::{Anchor, ReplyTransition};

fn identity(ui: &mut Ui, handle: &str, avatar: Option<egui::TextureId>) {
    let login = handle.trim_start_matches('@');
    let profile = (handle.starts_with('@')
        && !login.is_empty()
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| format!("https://github.com/{login}"));
    thread::author(ui, handle, profile.as_deref(), avatar);
}

fn comment_tools(
    ui: &mut Ui,
    actions: HoverActions,
    index: usize,
    comment: &ReviewComment,
    state: &mut InlineAnnotationUi<'_>,
) {
    let root = comment.root_comment_index.unwrap_or(index);
    if !state.threads.read_only
        && (comment.submitted || !state.threads.writes.submitting)
        && !state.threads.editors.contains_key(&root)
        && !state.threads.writes.busy.contains(&root)
        && (comment.edit_id.is_some() || comment.delete_id.is_some())
    {
        ui.push_id(("comment-actions", index), |ui| {
            if let Some(id) = &comment.edit_id
                && let Some(editor) = CommentEditor::start(ui, actions, id, &comment.body)
            {
                state.threads.editors.insert(root, editor);
                ui.ctx().request_repaint();
            }
            if let Some(id) = &comment.delete_id
                && super::confirm_delete(ui, actions, id)
            {
                state.threads.delete = Some(index);
            }
        });
    }
    if let Some(time) = &comment.last_edited_at {
        actions.show(ui, |ui| ui.weak("edited").on_hover_text(time));
    }
}

fn byline(ui: &mut Ui, comment: &ReviewComment, state: &InlineAnnotationUi<'_>) {
    identity(
        ui,
        &comment.author,
        (state.avatar)(comment.author.trim_start_matches('@')),
    );
    if !comment.submitted {
        ui.colored_label(accent(ui), "Pending")
            .on_hover_text("Only you can see this comment until the review is submitted.");
    }
}

pub(in crate::ui) fn anchor(
    state: &InlineAnnotationUi<'_>,
    lines: crate::diff::SourceSide,
    end: u32,
) -> Anchor {
    if lines.is_before() {
        if state.mapped.is_some_and(|m| {
            m.omitted
                .binary_search_by_key(&end, |&(old, _)| old)
                .is_ok()
        }) {
            Anchor::Deleted
        } else {
            Anchor::Before
        }
    } else if state
        .mapped
        .and_then(|m| m.rows.get(crate::idx(end.saturating_sub(1))))
        .is_some_and(|r| r.single_or_left_line == Some(end) && r.unified_before_anchor.is_none())
    {
        Anchor::Added
    } else {
        Anchor::After
    }
}

pub(super) fn sending(ui: &mut Ui, draft: &InlineDraft, state: &InlineAnnotationUi<'_>) {
    let actions = HoverActions::for_card(ui);
    ui.horizontal_wrapped(|ui| {
        if draft.root_comment_index.is_none() {
            thread::provider(ui, AnnotationKind::Review, "Review by");
        }
        identity(
            ui,
            state.threads.viewer_handle.as_deref().unwrap_or("You"),
            (state.avatar)(""),
        );
        ui.add(egui::Spinner::new().size(14.).color(accent(ui)))
            .on_hover_text("Sending to GitHub…");
    });
    thread::review_text(ui, &draft.body);
    if draft.root_comment_index.is_none() {
        thread::footer(
            ui,
            actions,
            None,
            |_| {},
            |ui| {
                let range = anchor(state, draft.source_side, draft.end_line);
                ui.label(range.label(ui, draft.start_line, draft.end_line).0);
            },
        );
    }
}

fn location(ui: &mut Ui, c: &ReviewComment, state: &InlineAnnotationUi<'_>) -> bool {
    match c.subject {
        CommentSubject::File => {
            ui.weak("File");
        }
        CommentSubject::OutdatedFile => {
            ui.weak("File · Outdated");
        }
        CommentSubject::Lines => {
            return anchor(state, c.source_side, c.end_line).link(ui, c.start_line, c.end_line);
        }
    }
    false
}

fn body(
    ui: &mut Ui,
    index: usize,
    comment: &ReviewComment,
    state: &mut InlineAnnotationUi<'_>,
) -> bool {
    let root = comment.root_comment_index.unwrap_or(index);
    if !state.threads.read_only
        && let Some(editor) = state.threads.editors.get_mut(&root)
        && editor.matches(comment)
    {
        let action = ui
            .add_enabled_ui(
                !state.threads.writes.busy.contains(&root)
                    && (comment.submitted || !state.threads.writes.submitting),
                |ui| editor.show(ui),
            )
            .inner;
        match action {
            Some(EditAction::Save) => state.threads.edit = Some((index, editor.text.clone())),
            Some(EditAction::Cancel) => {
                state.threads.editors.remove(&root);
                ui.ctx().request_repaint();
            }
            None => {}
        }
        return false;
    }
    if let Some(markdown) = &comment.markdown {
        ui.scope(|ui| {
            ui.visuals_mut().widgets.noninteractive.fg_stroke.color =
                ui.visuals().strong_text_color();
            markdown.show_review_body(ui);
        });
    } else {
        thread::review_text(ui, &comment.body);
    }
    true
}

fn show_reply_controls(index: usize, c: &ReviewComment, state: &InlineAnnotationUi<'_>) -> bool {
    !state.threads.editors.contains_key(&index)
        && ((!c.resolved && !state.threads.read_only)
            || state
                .draft
                .as_ref()
                .is_some_and(|d| d.root_comment_index == Some(index)))
}

fn replies(
    ui: &mut Ui,
    index: usize,
    c: &ReviewComment,
    state: &mut InlineAnnotationUi<'_>,
) -> ReplyTransition {
    for (i, reply) in state
        .comments
        .iter()
        .enumerate()
        .filter(|(_, r)| r.root_comment_index == Some(index) && r.path == c.path)
    {
        ui.push_id(i, |ui| {
            ui.set_width(ui.available_width());
            let actions = HoverActions::for_card(ui);
            ui.horizontal_wrapped(|ui| {
                byline(ui, reply, state);
                thread::header_tools(ui, |ui| comment_tools(ui, actions, i, reply, state));
            });
            if body(ui, i, reply, state)
                && let Some(time) = &reply.time
            {
                thread::footer(ui, actions, Some(time), |_| {}, |_| {});
            }
        });
    }
    if let Some(error) = state.threads.writes.errors.get(&index) {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if !show_reply_controls(index, c, state) {
        return ReplyTransition::Stable;
    }
    let reply = state
        .draft
        .as_ref()
        .filter(|d| d.root_comment_index == Some(index));
    if let Some(draft) = super::visible_drafts(state.draft.as_ref(), state.threads)
        .find(|d| d.root_comment_index == Some(index) && d.delivery == super::Delivery::Sending)
    {
        sending(ui, draft, state);
        return ReplyTransition::Stable;
    }
    if reply.is_none() {
        return thread::reply_row(ui, thread::ReplyRow::Closed, |_| {});
    }
    thread::reply_row(ui, thread::ReplyRow::Editor, |ui| {
        ui.horizontal_top(|ui| {
            thread::avatar(ui, "You", (state.avatar)(""));
            ui.vertical(|ui| super::edit(ui, state));
        });
    })
}

fn reply_button(
    ui: &mut Ui,
    actions: HoverActions,
    state: &InlineAnnotationUi<'_>,
    index: usize,
    button: thread::ReplyButton,
) -> bool {
    let busy = state.threads.writes.busy.contains(&index)
        || state.draft.as_ref().is_some_and(|d| {
            if matches!(button, thread::ReplyButton::Close) {
                matches!(
                    d.delivery,
                    super::Delivery::Sending
                        | super::Delivery::AddToPendingReview
                        | super::Delivery::PublishNow
                )
            } else {
                d.has_text() && d.delivery != super::Delivery::Sending
            }
        });
    ui.add_enabled_ui(!busy, |ui| button.show(ui, actions))
        .inner
        .on_disabled_hover_text("Finish or discard your draft first")
        .clicked()
}

fn reply_key(index: usize, c: &ReviewComment) -> egui::Id {
    // GitHub thread IDs survive a refresh. Local comments only have a session index.
    if c.github_thread_id.is_empty() {
        egui::Id::unique((index, &c.address, &c.author, &c.body))
    } else {
        egui::Id::unique(&c.github_thread_id)
    }
}

pub(in crate::ui) fn reply_available(
    threads: &super::Threads,
    index: usize,
    root: &ReviewComment,
) -> bool {
    !threads.paused_replies.contains_key(&reply_key(index, root))
        && !threads.writes.busy.contains(&index)
        && !threads.editors.contains_key(&index)
}

pub(super) fn show(
    ui: &mut Ui,
    index: usize,
    state: &mut InlineAnnotationUi<'_>,
) -> ReplyTransition {
    let Some(c) = state.comments.get(index) else {
        return ReplyTransition::Stable;
    };
    let action = if state.threads.writes.busy.contains(&index) {
        thread::Action::Busy
    } else if c.can_toggle
        && c.submitted
        && !state.threads.editors.contains_key(&index)
        && !state.threads.read_only
        && state
            .draft
            .as_ref()
            .is_none_or(|d| d.root_comment_index != Some(index))
    {
        thread::Action::Available
    } else {
        thread::Action::Hidden
    };
    let mut controls = thread::Controls {
        collapsed: state.threads.collapsed.contains(&index),
        resolved: c.resolved,
        action,
        indent_replies: state.threads.writes.errors.contains_key(&index)
            || state
                .comments
                .iter()
                .any(|r| r.root_comment_index == Some(index) && r.path == c.path),
    };

    let key = reply_key(index, c);
    let reply = state
        .draft
        .as_ref()
        .filter(|d| d.root_comment_index == Some(index));
    let button = thread::ReplyButton::for_thread(
        reply.map(|d| d.body.as_str()),
        state
            .threads
            .paused_replies
            .get(&key)
            .map_or("", String::as_str),
    );
    let mut toggle_reply = false;
    let was_editing = state.threads.editors.contains_key(&index);
    let mut transition = ReplyTransition::Stable;
    let response = thread::show(ui, &mut controls, |ui, part| match part {
        thread::Part::Header => {
            thread::provider(ui, AnnotationKind::Review, "Review by");
            byline(ui, c, state);
        }
        thread::Part::Details(actions) => comment_tools(ui, actions, index, c, state),
        thread::Part::Body { comment, thread } => {
            if body(ui, index, c, state) {
                let mut jump = false;
                toggle_reply = thread::footer(
                    ui,
                    comment,
                    c.time.as_ref(),
                    |ui| {
                        show_reply_controls(index, c, state)
                            && reply_button(ui, thread, state, index, button)
                    },
                    |ui| jump = location(ui, c, state),
                );
                if jump {
                    state.threads.highlight = Some(index);
                    state.threads.jump = Some(index);
                }
            }
        }
        thread::Part::Replies => transition = replies(ui, index, c, state),
    });
    // Mount the editor after the footer click so it cannot lose focus to that click.
    if toggle_reply && matches!(button, thread::ReplyButton::Close) {
        if let Some(draft) = state.draft.take().filter(InlineDraft::has_text) {
            state.threads.paused_replies.insert(key, draft.body);
        }
        *state.draft_focus = false;
        *state.draft_scroll = false;
        if let Some(id) = state.edit_id.take() {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        ui.ctx().request_repaint();
    } else if toggle_reply {
        let mut reply = InlineDraft::reply(index, c);
        reply.body = state
            .threads
            .paused_replies
            .remove(&key)
            .unwrap_or_default();
        reply.delivery = super::Delivery::Ready;
        state.threads.writes.park_sending(state.draft);
        *state.draft = Some(reply);
        *state.draft_scroll = true;
        *state.draft_focus = true;
        ui.ctx().request_repaint();
    }
    if controls.collapsed && (was_editing || !state.threads.editors.contains_key(&index)) {
        state.threads.collapsed.insert(index);
    } else {
        state.threads.collapsed.remove(&index);
    }
    if response.toggle {
        state.threads.toggle = Some(index);
    }
    if response.animating {
        ReplyTransition::Animating
    } else {
        transition
    }
}
