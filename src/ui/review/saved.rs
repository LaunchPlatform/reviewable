//! A GitHub thread occupies one inline block, including its reply editor.
use super::{ReviewComment, ReviewDraft, ReviewUi, thread};
use egui::Ui;
use thread::Anchor;

fn author(ui: &mut Ui, index: usize, comment: &ReviewComment, state: &mut ReviewUi<'_>) {
    let handle = comment.author.as_str();
    let login = handle.trim_start_matches('@');
    let profile = (handle.starts_with('@')
        && !login.is_empty()
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| format!("https://github.com/{login}"));
    thread::author(ui, handle, profile.as_deref(), (state.avatar)(login));
    if let Some(time) = &comment.time {
        super::timestamp(ui, time);
    }
    if let Some(id) = &comment.delete_id
        && !state.threads.read_only
        && state.threads.busy.is_none()
        && state
            .draft
            .as_ref()
            .is_none_or(|d| d.reply_to != Some(index))
        && super::confirm_delete(ui, id)
    {
        state.threads.delete = Some(index);
    }
    if !comment.submitted {
        ui.colored_label(thread::accent(ui), "Pending")
            .on_hover_text("Submit from the PR overview");
    }
}

fn header(ui: &mut Ui, index: usize, c: &ReviewComment, state: &mut ReviewUi<'_>) {
    thread::provider(ui, "github-logo", "GitHub", "Review");
    let end = c.end_line;
    let anchor = if c.lines.is_base() {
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
    };
    if anchor.link(ui, c.start_line, end) {
        state.threads.highlight = Some(index);
        state.threads.jump = Some(index);
    }
    author(ui, index, c, state);
}

fn replies(ui: &mut Ui, index: usize, c: &ReviewComment, state: &mut ReviewUi<'_>) {
    for (i, reply) in state
        .comments
        .iter()
        .enumerate()
        .filter(|(_, r)| r.reply_to == Some(index) && r.path == c.path)
    {
        ui.horizontal_wrapped(|ui| author(ui, i, reply, state));
        ui.label(&reply.body);
    }
    if let Some((i, error)) = &state.threads.error
        && *i == index
    {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    let editing = state
        .draft
        .as_ref()
        .is_some_and(|d| d.reply_to == Some(index));
    if !editing && (c.resolved || state.threads.read_only) {
        return;
    }
    ui.horizontal_top(|ui| {
        thread::avatar(ui, "You", (state.avatar)(""));
        ui.vertical(|ui| {
            if editing {
                super::edit(ui, state);
            } else {
                let busy = state.draft.as_ref().is_some_and(ReviewDraft::has_text)
                    || state.threads.busy.is_some();
                ui.add_enabled_ui(!busy, |ui| {
                    let mut body = String::new();
                    let (input, _) =
                        thread::composer(ui, &mut body, "Reply to this thread…", |ui, ready| {
                            thread::actions(ui, "Reply now", ready)
                        });
                    if input.changed()
                        || (input.has_focus() && !ui.input(|i| i.pointer.primary_down()))
                        || input.clicked()
                    {
                        let mut reply = ReviewDraft::reply(index, c);
                        reply.delivery = super::Delivery::Ready;
                        reply.body = body;
                        *state.draft = Some(reply);
                        *state.draft_scroll = true;
                        *state.draft_focus = true;
                        ui.ctx().request_repaint();
                    }
                })
                .response
                .on_disabled_hover_text("Finish or discard your draft first");
            }
        });
    });
}

pub(super) fn show(ui: &mut Ui, index: usize, state: &mut ReviewUi<'_>) {
    let Some(c) = state.comments.get(index) else {
        return;
    };
    let action = if state.threads.busy == Some(index) {
        thread::Action::Busy
    } else if c.can_toggle
        && c.submitted
        && !state.threads.read_only
        && state.threads.busy.is_none()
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
    };
    let toggle = thread::show(ui, &mut controls, &c.body, |ui, part| match part {
        thread::Part::Header => header(ui, index, c, state),
        thread::Part::Replies => replies(ui, index, c, state),
    });
    if controls.collapsed {
        state.threads.collapsed.insert(index);
    } else {
        state.threads.collapsed.remove(&index);
    }
    if toggle {
        state.threads.toggle = Some(index);
    }
}
