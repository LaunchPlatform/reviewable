//! Inline annotations shared by local files, PRs and the input stories.
use super::viewer::{DRAFT_KEY, LineAttachment, note_text_rows};
use crate::shell::{ComposerMode, ReviewComment, ReviewDraft};
use egui::{Frame, Key, Modifiers, Ui};

pub(super) struct ReviewUi<'a> {
    pub(super) notes: &'a mut Vec<ReviewComment>,
    pub(super) draft: &'a mut Option<ReviewDraft>,
    pub(super) edit_id: &'a mut Option<egui::Id>,
    pub(super) draft_scroll: &'a mut bool,
    pub(super) draft_focus: &'a mut bool,
}

pub(super) fn inline_attachments(
    path: &str,
    comments: &[ReviewComment],
    draft: Option<&ReviewDraft>,
) -> Vec<LineAttachment> {
    let mut blocks = Vec::new();
    for (index, comment) in comments.iter().enumerate().filter(|(_, c)| c.path == path) {
        blocks.push(LineAttachment {
            side: u8::from(!comment.lines.is_base()),
            end_line: comment.end_line,
            file_level: false,
            lines: comment.lines,
            order: u32::try_from(comment.reply_to.unwrap_or(index)).unwrap_or(u32::MAX),
            key: u64::try_from(index).unwrap_or(0),
            editing: false,
            body_lines: note_text_rows(&comment.body),
        });
    }
    if let Some(d) = draft.filter(|d| d.path == path && d.mode != ComposerMode::Idle) {
        blocks.push(LineAttachment {
            side: u8::from(!d.lines.is_base()),
            end_line: d.end_line,
            file_level: false,
            lines: d.lines,
            order: d
                .reply_to
                .and_then(|i| u32::try_from(i).ok())
                .unwrap_or(u32::MAX),
            key: DRAFT_KEY,
            editing: true,
            body_lines: 0,
        });
    }
    blocks
}

fn range(start: u32, end: u32) -> String {
    if start == end {
        format!("L{start}")
    } else {
        format!("L{start}–{end}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Discard,
    Pending,
    Direct,
}

fn mode_label(ui: &Ui, icon: &str, label: &str) -> egui::WidgetText {
    if let Some((glyph, font)) = super::kit::phosphor_icon(icon) {
        super::kit::icon_label(ui, glyph, font, ui.visuals().strong_text_color(), label).into()
    } else {
        label.into()
    }
}

pub(super) fn composer(
    ui: &mut Ui,
    draft: &mut ReviewDraft,
    focus: &mut bool,
    edit_id: &mut Option<egui::Id>,
) -> Option<Action> {
    let reply = draft.reply_to.is_some();
    let id = ui.make_persistent_id(("annotation", &draft.address, draft.reply_to));
    *edit_id = Some(id);
    if std::mem::take(focus) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    let key = |mods, key| focused && ui.input_mut(|i| i.consume_key(mods, key));
    let escape = key(Modifiers::NONE, Key::Escape);
    let submit = key(Modifiers::SHIFT, Key::Enter);
    let tab = key(Modifiers::SHIFT, Key::Tab) || key(Modifiers::NONE, Key::Tab);
    if tab && !reply && !draft.confirming {
        draft.mode = if draft.mode == ComposerMode::Ask {
            ComposerMode::Review
        } else {
            ComposerMode::Ask
        };
    }
    let mut discard = escape;
    ui.horizontal_wrapped(|ui| {
        if reply {
            ui.strong("Reply");
        } else {
            for (mode, icon) in [
                (ComposerMode::Ask, "sparkle"),
                (ComposerMode::Review, "chat-circle"),
            ] {
                if ui
                    .selectable_value(&mut draft.mode, mode, mode_label(ui, icon, mode.label()))
                    .clicked()
                {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
        }
        ui.weak(range(draft.start_line, draft.end_line));
    });
    let ask = draft.mode == ComposerMode::Ask;
    let hint = if ask {
        "Ask AI is coming soon…"
    } else if reply {
        "Reply to this thread…"
    } else {
        "Leave a review comment…"
    };
    Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            text_field(ui, draft, id, hint);
            ui.horizontal_wrapped(|ui| {
                if draft.confirming {
                    ui.strong("Discard draft?");
                    if ui.button("Keep editing").clicked() || escape {
                        draft.confirming = false;
                        *focus = true;
                    } else if ui.button("Discard changes").clicked() {
                        return Some(Action::Discard);
                    }
                    return None;
                }
                discard |= ui.button("Discard").clicked();
                if discard {
                    if !draft.has_text() {
                        return Some(Action::Discard);
                    }
                    draft.confirming = true;
                    return None;
                }
                if ask {
                    ui.weak("Coming soon · Tab to review");
                    return None;
                }
                let ready = !draft.body.trim().is_empty();
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(if reply { "Reply now" } else { "Comment now" }),
                    )
                    .clicked()
                {
                    return Some(Action::Direct);
                }
                if ui
                    .add_enabled(ready, egui::Button::new("Add to review").selected(true))
                    .clicked()
                    || (submit && ready)
                {
                    return Some(Action::Pending);
                }
                None
            })
            .inner
        })
        .inner
}

pub(super) fn paint_inline_block(
    ui: &mut Ui,
    rect: egui::Rect,
    key: u64,
    state: &mut ReviewUi<'_>,
) {
    if rect.width() < 10. || rect.height() < 10. {
        return;
    }
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(("review", key))
            .max_rect(rect),
        |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            egui::ScrollArea::vertical()
                .max_height(rect.height())
                .show(ui, |ui| {
                    Frame::new()
                        .fill(ui.visuals().window_fill())
                        .stroke(egui::Stroke::new(
                            1.,
                            ui.visuals().hyperlink_color.gamma_multiply(0.55),
                        ))
                        .corner_radius(5)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if key == DRAFT_KEY {
                                let Some(draft) = state.draft.as_mut() else {
                                    return;
                                };
                                let action = composer(ui, draft, state.draft_focus, state.edit_id);
                                if draft.mode == ComposerMode::Review {
                                    ui.weak("Shift+Enter adds to review · Local only");
                                }
                                match action {
                                    Some(Action::Discard) => *state.draft = None,
                                    Some(post) => {
                                        let mut comment = draft.pending();
                                        comment.submitted = post == Action::Direct;
                                        state.notes.push(comment);
                                        if draft.question.is_empty() {
                                            *state.draft = None;
                                        } else {
                                            draft.mode = ComposerMode::Ask;
                                        }
                                    }
                                    None => return,
                                }
                                if let Some(id) = *state.edit_id {
                                    ui.memory_mut(|m| m.surrender_focus(id));
                                }
                            } else if let Ok(index) = usize::try_from(key) {
                                saved(ui, index, state);
                            }
                        });
                });
        },
    );
}

fn saved(ui: &mut Ui, index: usize, state: &mut ReviewUi<'_>) {
    let Some(c) = state.notes.get(index) else {
        return;
    };
    let mut submit = false;
    ui.horizontal_wrapped(|ui| {
        if c.reply_to.is_some() {
            ui.label("↳ Reply");
        }
        ui.strong(&c.author);
        ui.weak(range(c.start_line, c.end_line));
        if !c.submitted {
            ui.colored_label(ui.visuals().hyperlink_color, "Pending");
            let count = state.notes.iter().filter(|c| !c.submitted).count();
            submit = ui.button(format!("Submit locally ({count})")).clicked();
        } else if c.author == "You" {
            ui.weak("Local");
        }
        let busy = state.draft.as_ref().is_some_and(ReviewDraft::has_text);
        if ui
            .add_enabled(!busy, egui::Button::new("Reply"))
            .on_disabled_hover_text("Finish or discard your draft first")
            .clicked()
        {
            *state.draft = Some(ReviewDraft::reply(index, c));
            *state.draft_scroll = true;
            *state.draft_focus = true;
        }
    });
    ui.label(&c.body);
    if submit {
        for c in state.notes.iter_mut() {
            c.submitted = true;
        }
    }
}

fn text_field(ui: &mut Ui, draft: &mut ReviewDraft, id: egui::Id, hint: &str) {
    let ask = draft.mode == ComposerMode::Ask;
    egui::ScrollArea::vertical()
        .id_salt(("body", id))
        .max_height(52.)
        .show(ui, |ui| {
            let text = if ask {
                &mut draft.question
            } else {
                &mut draft.body
            };
            ui.add(
                egui::TextEdit::multiline(text)
                    .id(id)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2)
                    .event_filter(egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    }),
            );
        });
}
