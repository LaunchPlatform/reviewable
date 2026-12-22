//! A GitHub thread occupies one inline block, including its reply editor.
use super::{CommentEditor, EditAction, ReviewComment, ReviewDraft, ReviewUi, thread};
use crate::shell::ReviewSubject;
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
    actions: thread::HoverActions,
    index: usize,
    comment: &ReviewComment,
    state: &mut ReviewUi<'_>,
) {
    let root = comment.reply_to.unwrap_or(index);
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
    actions.show(ui, |ui| {
        if let Some(time) = &comment.last_edited_at {
            ui.weak("edited").on_hover_text(time);
        }
        if let Some(time) = &comment.time {
            super::timestamp(ui, time);
        }
    });
}

fn byline(ui: &mut Ui, comment: &ReviewComment, state: &ReviewUi<'_>) {
    identity(
        ui,
        &comment.author,
        (state.avatar)(comment.author.trim_start_matches('@')),
    );
    if !comment.submitted {
        ui.colored_label(thread::accent(ui), "Pending")
            .on_hover_text("Only you can see this comment until the review is submitted.");
    }
}

pub(in crate::ui) fn anchor(
    state: &ReviewUi<'_>,
    lines: crate::shell::LineOrigin,
    end: u32,
) -> Anchor {
    if lines.is_base() {
        if state.mapped.is_some_and(|m| {
            m.omitted
                .binary_search_by_key(&end, |&(old, _)| old)
                .is_ok()
        }) {
            Anchor::Deleted
        } else {
            Anchor::Original
        }
    } else if state
        .mapped
        .and_then(|m| m.rows.get(crate::idx(end.saturating_sub(1))))
        .is_some_and(|r| r.side0 == Some(end) && r.base_line.is_none())
    {
        Anchor::Added
    } else {
        Anchor::Review
    }
}

pub(super) fn sending(ui: &mut Ui, draft: &ReviewDraft, state: &ReviewUi<'_>) {
    let hovered = ui.response().contains_pointer();
    ui.horizontal_wrapped(|ui| {
        if draft.reply_to.is_none() {
            thread::provider(ui, "github-logo", "GitHub", "Review by");
        }
        identity(
            ui,
            state.threads.viewer_handle.as_deref().unwrap_or("You"),
            (state.avatar)(""),
        );
        ui.add(egui::Spinner::new().size(14.).color(thread::accent(ui)))
            .on_hover_text("Sending to GitHub…");
        if draft.reply_to.is_none() {
            thread::header_tools(ui, |ui| {
                if !hovered {
                    ui.set_invisible();
                }
                let range = anchor(state, draft.lines, draft.end_line);
                ui.label(range.label(ui, draft.start_line, draft.end_line).0);
            });
        }
    });
    ui.label(&draft.body);
}

fn root_tools(
    ui: &mut Ui,
    actions: thread::HoverActions,
    index: usize,
    c: &ReviewComment,
    state: &mut ReviewUi<'_>,
) {
    comment_tools(ui, actions, index, c, state);
    actions.show(ui, |ui| match c.subject {
        ReviewSubject::File => {
            ui.weak("File");
        }
        ReviewSubject::OutdatedFile => {
            ui.weak("File · Outdated");
        }
        ReviewSubject::Lines => {
            if anchor(state, c.lines, c.end_line).link(ui, c.start_line, c.end_line) {
                state.threads.highlight = Some(index);
                state.threads.jump = Some(index);
            }
        }
    });
}

fn body(ui: &mut Ui, index: usize, comment: &ReviewComment, state: &mut ReviewUi<'_>) {
    let root = comment.reply_to.unwrap_or(index);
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
        return;
    }
    if let Some(markdown) = &comment.markdown {
        markdown.show_body(ui);
    } else {
        ui.label(&comment.body);
    }
}

fn show_reply_controls(index: usize, c: &ReviewComment, state: &ReviewUi<'_>) -> bool {
    !state.threads.editors.contains_key(&index)
        && ((!c.resolved && !state.threads.read_only)
            || state
                .draft
                .as_ref()
                .is_some_and(|d| d.reply_to == Some(index)))
}

fn replies(
    ui: &mut Ui,
    index: usize,
    c: &ReviewComment,
    state: &mut ReviewUi<'_>,
) -> ReplyTransition {
    for (i, reply) in state
        .comments
        .iter()
        .enumerate()
        .filter(|(_, r)| r.reply_to == Some(index) && r.path == c.path)
    {
        ui.push_id(i, |ui| {
            ui.set_width(ui.available_width());
            let rect = ui.response().rect;
            ui.horizontal_wrapped(|ui| {
                byline(ui, reply, state);
                let actions = thread::HoverActions::for_rect(ui, rect);
                thread::header_tools(ui, |ui| comment_tools(ui, actions, i, reply, state));
            });
            body(ui, i, reply, state);
        });
    }
    if let Some(error) = state.threads.writes.errors.get(&index) {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    if !show_reply_controls(index, c, state) {
        return ReplyTransition::Stable;
    }
    let reply = state.draft.as_ref().filter(|d| d.reply_to == Some(index));
    if let Some(draft) = reply.filter(|d| d.delivery == super::Delivery::Sending) {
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
    actions: thread::HoverActions,
    index: usize,
    state: &ReviewUi<'_>,
) -> bool {
    let busy = state
        .draft
        .as_ref()
        .is_some_and(|d| d.has_text() && d.delivery != super::Delivery::Sending)
        || state.threads.writes.busy.contains(&index);
    actions
        .show(ui, |ui| ui.add_enabled(!busy, egui::Button::new("Reply")))
        .on_disabled_hover_text("Finish or discard your draft first")
        .clicked()
}

pub(super) fn show(ui: &mut Ui, index: usize, state: &mut ReviewUi<'_>) -> ReplyTransition {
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
            .is_none_or(|d| d.reply_to != Some(index))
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
                .any(|r| r.reply_to == Some(index) && r.path == c.path),
    };
    let mut start_reply = false;
    let was_editing = state.threads.editors.contains_key(&index);
    let mut transition = ReplyTransition::Stable;
    let response = thread::show(ui, &mut controls, |ui, part| match part {
        thread::Part::Header => {
            thread::provider(ui, "github-logo", "GitHub", "Review by");
            byline(ui, c, state);
        }
        thread::Part::Details(actions) => root_tools(ui, actions, index, c, state),
        thread::Part::Reply(actions) => {
            if show_reply_controls(index, c, state)
                && state
                    .draft
                    .as_ref()
                    .is_none_or(|d| d.reply_to != Some(index))
            {
                start_reply = reply_button(ui, actions, index, state);
            }
        }
        thread::Part::Body => body(ui, index, c, state),
        thread::Part::Replies => transition = replies(ui, index, c, state),
    });
    // Mount the editor after the header click so it cannot lose focus to that click.
    if start_reply {
        let mut reply = ReviewDraft::reply(index, c);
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
