//! Inline annotations shared by local files, PRs and the input stories.
use super::kit::{self, AnnotationKind};
use super::viewer::{DRAFT_KEY, LineAttachment, comment_text_rows};
use crate::shell::{ComposerMode, Delivery, InlineDraft, ReviewComment};
use egui::{Frame, Key, Modifiers, Ui};

pub(super) mod saved;
pub(super) mod thread;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum RangeStatus {
    #[default]
    Inline,
    File,
    Outside,
    Loading,
    Unavailable,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Posting {
    #[default]
    PendingOrImmediate,
    ImmediateOnly,
}

impl Posting {
    fn hint(self, ui: &mut Ui) {
        let command = super::shortcut::CommandKey::current(ui.ctx()).name();
        let prefix = match self {
            Self::PendingOrImmediate => "Shift+Enter adds to review · ",
            Self::ImmediateOnly => "",
        };
        ui.weak(format!("{prefix}{command}+Enter posts now"));
    }
}

#[derive(Default)]
pub(super) struct Threads {
    paused_replies: std::collections::HashMap<egui::Id, String>,
    pub viewer_handle: Option<String>,
    pub collapsed: std::collections::HashSet<usize>,
    pub reveal: Option<usize>,
    pub highlight: Option<usize>,
    pub jump: Option<usize>,
    pub delete: Option<usize>,
    pub edit: Option<(usize, String)>,
    pub(super) editors: std::collections::HashMap<usize, CommentEditor>,
    pub toggle: Option<usize>,
    pub writes: ThreadWrites,
    pub read_only: bool,
    pub posting: Posting,
    pub suggestion: Option<(u64, u32, u32)>,
    pub use_suggestion: bool,
    pub range_status: RangeStatus,
    pub retry_ranges: bool,
}

#[derive(Default)]
pub(super) struct ThreadWrites {
    pub displaced: Vec<InlineDraft>,
    pub submitting: bool,
    pub busy: std::collections::HashSet<usize>,
    pub errors: std::collections::HashMap<usize, String>,
}

impl ThreadWrites {
    pub(super) fn park_sending(&mut self, slot: &mut Option<InlineDraft>) {
        if let Some(draft) = slot.take_if(|d| d.delivery == Delivery::Sending) {
            self.displaced.push(draft);
        }
    }
}

/// An edit belongs to the GitHub comment and version that opened it.
pub(super) struct CommentEditor {
    pub(super) id: String,
    original: String,
    opened: u64,
    pub(super) text: String,
    focus: bool,
}

pub(super) enum EditAction {
    Cancel,
    Save,
}

impl CommentEditor {
    pub(super) fn start(
        ui: &mut Ui,
        actions: kit::HoverActions,
        id: &str,
        body: &str,
    ) -> Option<Self> {
        actions
            .show(ui, |ui| {
                super::kit::icon_button(ui, "pencil-simple", "Edit comment")
            })
            .clicked()
            .then(|| Self {
                id: id.into(),
                original: body.into(),
                opened: ui.ctx().cumulative_frame_nr(),
                text: body.into(),
                focus: true,
            })
    }

    pub(super) fn matches(&self, comment: &ReviewComment) -> bool {
        comment.edit_id.as_ref() == Some(&self.id) && self.unchanged(&comment.body)
    }

    pub(super) fn unchanged(&self, body: &str) -> bool {
        body == self.original
    }

    pub(super) fn show(&mut self, ui: &mut Ui) -> Option<EditAction> {
        let id = egui::Id::unique(("edit-comment", &self.id, self.opened));
        let focused = ui.is_enabled() && ui.memory(|m| m.has_focus(id));
        let escape = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let submit = focused && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter));
        let mode = thread::InputMode::Edit {
            id,
            original: &self.original,
        };
        let (input, action) = thread::composer(ui, &mut self.text, mode, |ui, ready| {
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    let save = kit::primary(ui, "check", "Save changes", ready);
                    if ui.add(kit::button("Cancel")).clicked() || escape {
                        Some(EditAction::Cancel)
                    } else if save || (submit && matches!(ready, kit::Readiness::Ready)) {
                        Some(EditAction::Save)
                    } else {
                        None
                    }
                },
            )
            .inner
        });
        // Request focus after the input processes the pencil click outside its bounds.
        if std::mem::take(&mut self.focus) {
            input.request_focus();
        }
        action
    }
}

fn delete_popup_id(ui: &Ui, id: &str) -> egui::Id {
    ui.make_persistent_id(("delete-comment", id))
}

pub(super) fn confirm_delete(ui: &mut Ui, actions: kit::HoverActions, id: &str) -> bool {
    let popup = delete_popup_id(ui, id);
    let trash = |ui: &mut Ui| super::kit::icon_button(ui, "trash", "Delete comment");
    // Moving into the confirmation must keep its anchor visible.
    let button = if egui::Popup::is_id_open(ui.ctx(), popup) {
        trash(ui)
    } else {
        actions.show(ui, trash)
    };
    let mut confirmed = false;
    egui::Popup::menu(&button).id(popup).show(|ui| {
        ui.label("Delete this comment from GitHub? This cannot be undone.");
        ui.horizontal(|ui| {
            if ui.add(kit::button("Cancel")).clicked() {
                ui.close();
            }
            if ui
                .add(kit::button(
                    egui::RichText::new("Delete comment").color(ui.visuals().error_fg_color),
                ))
                .clicked()
            {
                confirmed = true;
                ui.close();
            }
        });
    });
    confirmed
}

pub(super) struct InlineAnnotationUi<'a> {
    pub(super) threads: &'a mut Threads,
    pub(super) mapped: Option<&'a super::viewer::MappedRows>,
    pub(super) avatar: &'a dyn Fn(&str) -> Option<egui::TextureId>,
    pub(super) comments: &'a [ReviewComment],
    pub(super) draft: &'a mut Option<InlineDraft>,
    pub(super) edit_id: &'a mut Option<egui::Id>,
    pub(super) draft_scroll: &'a mut bool,
    pub(super) draft_focus: &'a mut bool,
}

// Saved comments use their index. Give in-flight comments a stable slot
// below the context note range even after navigation frees the editor.
const FIRST_SEND: u64 = super::ai::FIRST / 2;

fn visible_drafts<'a>(
    draft: Option<&'a InlineDraft>,
    threads: &'a Threads,
) -> impl Iterator<Item = &'a InlineDraft> {
    threads
        .writes
        .displaced
        .iter()
        .filter(|d| d.delivery == Delivery::Sending)
        .chain(draft)
}

pub(super) fn inline_attachments(
    path: &str,
    comments: &[ReviewComment],
    draft: Option<&InlineDraft>,
    threads: &Threads,
) -> Vec<LineAttachment> {
    let mut blocks = Vec::new();
    let mut replies = std::collections::HashMap::<usize, usize>::new();
    for c in comments.iter().filter(|c| c.path == path) {
        if let Some(root) = c.root_comment_index {
            *replies.entry(root).or_default() += 3 + comment_text_rows(&c.body);
        }
    }
    for (index, comment) in comments
        .iter()
        .enumerate()
        .filter(|(_, c)| c.path == path && c.root_comment_index.is_none())
    {
        blocks.push(LineAttachment {
            end_line: comment.end_line,
            source_side: comment.source_side,
            order: u32::try_from(index).unwrap_or(u32::MAX),
            key: u64::try_from(index).unwrap_or(0),
            collapsed: threads.collapsed.contains(&index),
            editing: draft.is_some_and(|d| d.path == path && d.root_comment_index == Some(index)),
            measured_height_bits: None,
            body_lines: comment_text_rows(&comment.body)
                + replies.get(&index).copied().unwrap_or_default(),
        });
    }
    for d in visible_drafts(draft, threads).filter(|d| {
        d.path == path
            && d.mode != ComposerMode::Idle
            && d.root_comment_index
                .and_then(|i| comments.get(i))
                .is_none_or(|c| c.path != path)
    }) {
        blocks.push(LineAttachment {
            end_line: d.end_line,
            source_side: d.source_side,
            order: d
                .root_comment_index
                .and_then(|i| u32::try_from(i).ok())
                .unwrap_or(u32::MAX),
            key: if d.delivery == Delivery::Sending {
                FIRST_SEND + d.editor
            } else {
                DRAFT_KEY
            },
            collapsed: false,
            editing: d.delivery != Delivery::Sending,
            measured_height_bits: None,
            body_lines: comment_text_rows(&d.body),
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
    Asked,
    Discard,
    AddToPendingReview,
    PublishNow,
}

const LAST_MODE: &str = "last-annotation-mode";

pub(super) fn initial_mode(ctx: &egui::Context) -> ComposerMode {
    if super::ai::has_available_model(ctx) {
        ctx.data(|d| d.get_temp(egui::Id::unique(LAST_MODE)))
            .unwrap_or(ComposerMode::AskAi)
    } else {
        ComposerMode::ReviewComment
    }
}

pub(in crate::ui) fn draft_kind(mode: ComposerMode) -> AnnotationKind {
    match mode {
        ComposerMode::AskAi => AnnotationKind::Ai,
        ComposerMode::Idle | ComposerMode::ReviewComment => AnnotationKind::Review,
    }
}

fn mode_header(ui: &mut Ui, draft: &mut InlineDraft) -> bool {
    let mut selected = false;
    ui.horizontal_wrapped(|ui| {
        if draft.root_comment_index.is_some() {
            AnnotationKind::Review.heading(ui, "Reply");
        } else {
            for mode in [ComposerMode::AskAi, ComposerMode::ReviewComment] {
                let label = draft_kind(mode).marker(ui, mode.label());
                if kit::choice::toggle(ui, (draft.mode == mode).into(), label)
                    .accessible_name(mode.label())
                    .clicked()
                {
                    draft.mode = mode;
                    selected = true;
                }
            }
        }
        if draft.end_line == 0 {
            ui.weak("File");
            return;
        }
        let lines = range(draft.start_line, draft.end_line);
        if draft.delivery == Delivery::Unavailable {
            ui.weak(lines);
        } else {
            let side = if draft.source_side.is_before() {
                "Before"
            } else {
                "After"
            };
            ui.weak(format!("{side} {lines}"));
        }
    });
    selected
}

// Consume the chord before TextEdit. egui's consume_key also matches extra
// Shift or Alt modifiers, which must never turn into a public post.
fn take_submission(ui: &Ui, mode: ComposerMode) -> Option<Action> {
    let mut action = None;
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers,
                repeat,
                ..
            } = event
            else {
                return true;
            };
            let command = modifiers.command_only() && !(modifiers.mac_cmd && modifiers.ctrl);
            let submission = match mode {
                ComposerMode::AskAi if modifiers.is_none() || command => Action::Asked,
                ComposerMode::ReviewComment if modifiers.matches_exact(Modifiers::SHIFT) => {
                    Action::AddToPendingReview
                }
                ComposerMode::ReviewComment if command => Action::PublishNow,
                _ => return true,
            };
            if !repeat && action.is_none() {
                action = Some(submission);
            }
            false
        });
    });
    action
}

pub(super) fn composer(
    ui: &mut Ui,
    draft: &mut InlineDraft,
    focus: &mut bool,
    edit_id: &mut Option<egui::Id>,
    status: RangeStatus,
    posting: Posting,
    comments: &[ReviewComment],
) -> Option<Action> {
    let reply = draft.root_comment_index.is_some();
    let id = egui::Id::unique(("annotation", draft.editor));
    let opening = std::mem::take(focus);
    if opening {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.is_enabled() && ui.memory(|m| m.has_focus(id));
    let key = |mods, key| focused && ui.input_mut(|i| i.consume_key(mods, key));
    let escape = key(Modifiers::NONE, Key::Escape);
    let initial_mode = draft.mode;
    let submit = focused
        .then(|| take_submission(ui, initial_mode))
        .flatten()
        .filter(|action| {
            posting == Posting::PendingOrImmediate || !matches!(action, Action::AddToPendingReview)
        });
    let tab = key(Modifiers::SHIFT, Key::Tab) || key(Modifiers::NONE, Key::Tab);
    if tab && !reply && !draft.confirming {
        draft.mode = if draft.mode == ComposerMode::AskAi {
            ComposerMode::ReviewComment
        } else {
            ComposerMode::AskAi
        };
    }
    // Reserve the top-right corner before the mode labels wrap in narrow panes.
    let actions = kit::HoverActions::for_card(ui);
    let (selected, discard) = ui
        .with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let discard = actions.discard(ui, "Discard draft");
            let selected = ui.vertical(|ui| mode_header(ui, draft)).inner;
            (selected, discard)
        })
        .inner;
    let ask = draft.mode == ComposerMode::AskAi;
    let submit = submit.filter(|_| draft.mode == initial_mode);
    *edit_id = Some(id);
    if tab {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let hint = if ask {
        "Ask about this code…"
    } else if reply {
        "Reply to this thread…"
    } else {
        "Leave a review comment…"
    };
    let action = thread::composer_frame(ui, |ui| {
        if ask || draft.delivery != Delivery::Unavailable {
            text_field(ui, &mut draft.body, id, hint, FieldMode::Draft);
            // The opening gutter click and mode buttons are both outside TextEdit.
            if opening || selected {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if draft.confirming {
                ui.strong("Discard draft?");
                if ui.add(kit::button("Keep editing")).clicked() || escape {
                    draft.confirming = false;
                    *focus = true;
                } else if ui.add(kit::button("Discard changes")).clicked() {
                    return Some(Action::Discard);
                }
                return None;
            }
            if discard || escape {
                if !draft.has_text() {
                    return Some(Action::Discard);
                }
                draft.confirming = true;
                return None;
            }
            if ask {
                if super::ai::ask(ui, draft, submit.map(|_| ()), comments) {
                    return Some(Action::Asked);
                }
                return None;
            }
            if draft.delivery == Delivery::Unavailable {
                ui.weak("Open the full GitHub PR diff to comment.");
                return None;
            }
            let ready = if !matches!(status, RangeStatus::Inline | RangeStatus::File)
                || draft.body.trim().is_empty()
            {
                kit::Readiness::Empty
            } else {
                kit::Readiness::Ready
            };
            let label = if reply { "Reply now" } else { "Comment now" };
            let action = thread::actions(ui, label, ready, posting);
            if matches!(ready, kit::Readiness::Ready) {
                submit.or(action)
            } else {
                action
            }
        })
        .inner
    });
    // A forced fallback or a thread reply isn't a choice between modes.
    if !reply
        && (selected
            || draft.mode != initial_mode
            || matches!(
                action,
                Some(Action::Asked | Action::AddToPendingReview | Action::PublishNow)
            )
            || (opening
                && draft.source == crate::shell::DraftSource::Zen
                && super::ai::has_available_model(ui.ctx())))
    {
        ui.data_mut(|d| d.insert_temp(egui::Id::unique(LAST_MODE), draft.mode));
    }
    action
}

pub(super) struct InlineMeasurement {
    pub height: f32,
    pub animating: bool,
}

pub(super) fn paint_inline_block(
    ui: &mut Ui,
    rect: egui::Rect,
    key: u64,
    state: &mut InlineAnnotationUi<'_>,
) -> InlineMeasurement {
    if rect.width() < 10. || rect.height() < 10. {
        return InlineMeasurement {
            height: rect.height(),
            animating: false,
        };
    }
    // The document already reserved this strip. A separate child lets the
    // thread report its natural height without advancing the code cursor.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("review", key))
            .max_rect(rect),
    );
    // The two-point accent straddles the left edge of the frame.
    child.set_clip_rect(rect.expand2(egui::vec2(1., 0.)).intersect(ui.clip_rect()));
    let mut animating = false;
    if super::ai::is_note(key) {
        let (motion, proposed) = super::ai::inline(&mut child, key, state);
        animating = motion;
        if let Some(draft) = proposed
            && state.draft.is_none()
        {
            if let Some(root) = draft.root_comment_index {
                state.threads.collapsed.remove(&root);
            }
            *state.draft = Some(draft);
            *state.draft_focus = true;
            *state.draft_scroll = true;
            ui.ctx().request_repaint();
        }
    } else if key == DRAFT_KEY {
        if let Some(draft) = state.draft.as_ref() {
            draft_kind(draft.mode).show(&mut child, |ui| edit(ui, state));
        }
    } else if let Some(editor) = key.checked_sub(FIRST_SEND) {
        if let Some(draft) = visible_drafts(state.draft.as_ref(), state.threads)
            .find(|d| d.editor == editor && d.delivery == Delivery::Sending)
        {
            thread::annotation(&mut child, |ui| saved::sending(ui, draft, state));
        }
    } else if let Ok(index) = usize::try_from(key) {
        match saved::show(&mut child, index, state) {
            thread::ReplyTransition::Animating => animating = true,
            thread::ReplyTransition::Opened => {
                *state.draft_scroll = true;
                ui.ctx().request_repaint();
            }
            thread::ReplyTransition::Stable => {}
        }
    }
    InlineMeasurement {
        height: child.min_rect().height().ceil(),
        animating,
    }
}

impl Threads {
    #[cfg(test)]
    pub(super) fn pause_fixture(&mut self, root: &ReviewComment, body: &str) {
        self.paused_replies
            .insert(egui::Id::unique(&root.github_thread_id), body.into());
    }

    fn editor_status(&self, draft: &InlineDraft) -> RangeStatus {
        if self.writes.submitting
            || draft
                .root_comment_index
                .is_some_and(|i| self.writes.busy.contains(&i))
        {
            RangeStatus::Loading
        } else {
            self.range_status
        }
    }
}

fn edit(ui: &mut Ui, state: &mut InlineAnnotationUi<'_>) {
    let Some(draft) = state.draft.as_mut() else {
        return;
    };
    let status = state.threads.editor_status(draft);
    let action = composer(
        ui,
        draft,
        state.draft_focus,
        state.edit_id,
        status,
        state.threads.posting,
        state.comments,
    );
    if draft.mode == ComposerMode::ReviewComment
        && !draft.confirming
        && matches!(draft.delivery, Delivery::Ready | Delivery::Failed(_))
    {
        match state.threads.range_status {
            RangeStatus::Loading => {
                ui.weak("Checking GitHub comment ranges…");
            }
            RangeStatus::Unavailable => {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Comment ranges unavailable. Reopen the PR if it changed.");
                    if ui.add(kit::button("Retry ranges")).clicked() {
                        state.threads.retry_ranges = true;
                    }
                });
            }
            RangeStatus::File => {
                ui.label("Outside the diff · GitHub file comment with quoted code and a link to these lines");
            }
            RangeStatus::Outside if state.threads.suggestion.is_none() => {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Select lines within one GitHub diff hunk to comment.",
                );
            }
            _ => {}
        }
    }
    if draft.mode == ComposerMode::ReviewComment
        && !draft.confirming
        && let Some((editor, start, end)) = state.threads.suggestion
        && editor == draft.editor
        && action.is_none()
        && matches!(draft.delivery, Delivery::Ready | Delivery::Failed(_))
    {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Outside the diff · Narrow selection",
            );
            if ui
                .add(kit::choice::button(
                    ui,
                    kit::Toggle::On,
                    egui::RichText::new(format!("Use {}", range(start, end))).strong(),
                ))
                .clicked()
            {
                state.threads.use_suggestion = true;
            }
        });
    }
    if let Delivery::Failed(message) = &draft.delivery {
        ui.label(kit::action_label(
            ui,
            "warning-circle",
            message,
            ui.visuals().error_fg_color,
        ));
    } else if state.threads.range_status == RangeStatus::Inline
        && state.threads.suggestion.is_none()
        && draft.mode == ComposerMode::ReviewComment
        && draft.delivery != Delivery::Unavailable
    {
        state.threads.posting.hint(ui);
    }
    match action {
        Some(Action::Asked) => {
            *state.draft = None;
            *state.draft_focus = false;
            *state.draft_scroll = false;
        }
        Some(Action::Discard) => *state.draft = None,
        Some(Action::AddToPendingReview) => draft.delivery = Delivery::AddToPendingReview,
        Some(Action::PublishNow) => draft.delivery = Delivery::PublishNow,
        None => return,
    }
    if let Some(id) = *state.edit_id {
        egui::text_edit::TextEditState::default().store(ui.ctx(), id);
        ui.memory_mut(|m| m.surrender_focus(id));
    }
}

#[derive(Clone, Copy)]
pub(super) enum FieldMode {
    Draft,
    Proposal,
}

pub(super) fn text_field(
    ui: &mut Ui,
    body: &mut String,
    id: egui::Id,
    hint: &str,
    mode: FieldMode,
) {
    // Only ordinary drafts intercept Tab to switch between Ask AI and review.
    // Proposals leave Tab available to reach the approval buttons.
    let (max_height, tab) = match mode {
        FieldMode::Draft => (52., true),
        FieldMode::Proposal => (120., false),
    };
    egui::ScrollArea::vertical()
        .id_salt(("body", id))
        .max_height(max_height)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(body)
                    .id(id)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2)
                    .event_filter(egui::EventFilter {
                        tab,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    }),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::{InlineAnnotationUi, InlineDraft, inline_attachments, paint_inline_block};
    use crate::diff::SourceSide;
    use egui::{Event, Key, Modifiers, Pos2};

    fn enter(modifiers: Modifiers) -> Vec<Event> {
        [true, false]
            .into_iter()
            .map(|pressed| Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .collect()
    }

    fn frame(
        ctx: &egui::Context,
        state: &mut InlineAnnotationUi<'_>,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let mut top = 0.;
                for block in
                    inline_attachments("f", state.comments, state.draft.as_ref(), state.threads)
                {
                    let h = crate::ui::viewer::annotation_block_height(&block);
                    paint_inline_block(
                        ui,
                        egui::Rect::from_min_size(egui::pos2(0., top), egui::vec2(640., h)),
                        block.key,
                        state,
                    );
                    top += h;
                }
            },
        );
        out.textures_delta.clear();
        out
    }

    fn icon(name: &str) -> String {
        crate::ui::kit::phosphor_icon(name).unwrap().0.to_string()
    }

    fn hover(ctx: &egui::Context, state: &mut InlineAnnotationUi<'_>, label: &str) -> Pos2 {
        let out = frame(ctx, state, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().ends_with(label) => Some(
                    t.pos
                        + t.galley.rows[0]
                            .rect_without_leading_space()
                            .center()
                            .to_vec2(),
                ),
                _ => None,
            })
            .expect("visible button");
        frame(ctx, state, vec![Event::PointerMoved(pos)]);
        pos
    }

    fn click(ctx: &egui::Context, state: &mut InlineAnnotationUi<'_>, label: &str) {
        let pos = hover(ctx, state, label);
        for pressed in [true, false] {
            frame(
                ctx,
                state,
                vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        frame(ctx, state, vec![Event::PointerMoved(Pos2::ZERO)]);
    }

    fn settle_motion(ctx: &egui::Context, state: &mut InlineAnnotationUi<'_>) {
        let end = ctx.input(|i| i.time) + f64::from(ctx.global_style().animation_time);
        while ctx.input(|i| i.time) < end {
            frame(ctx, state, vec![]);
        }
    }

    fn painted_rect(out: &egui::FullOutput, fill: egui::Color32) -> egui::Rect {
        out.shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            })
            .expect("painted rectangle")
    }

    #[test]
    fn edit_button_fades_in_and_out_without_moving_the_card() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut root = crate::ui::fixtures::note("f", 73, 82, "One comment");
        root.submitted = true;
        root.edit_id = Some("root".into());
        let mut state = InlineAnnotationUi {
            threads: &mut super::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[root],
            draft: &mut None,
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let pencil = crate::ui::kit::phosphor_icon("pencil-simple")
            .unwrap()
            .0
            .to_string();
        let alpha = |out: &egui::FullOutput| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == pencil => Some(t.fallback_color.a()),
                    _ => None,
                })
                .unwrap_or(0)
        };
        let idle = frame(&ctx, &mut state, vec![]);
        assert_eq!(alpha(&idle), 0);
        let entering = frame(
            &ctx,
            &mut state,
            vec![Event::PointerMoved(egui::pos2(30., 40.))],
        );
        settle_motion(&ctx, &mut state);
        let hovered = frame(&ctx, &mut state, vec![]);
        let leaving = frame(
            &ctx,
            &mut state,
            vec![Event::PointerMoved(egui::pos2(710., 40.))],
        );
        for transition in [&entering, &leaving] {
            assert!(0 < alpha(transition) && alpha(transition) < alpha(&hovered));
            let fill = ctx.global_style().visuals.faint_bg_color;
            assert_eq!(painted_rect(transition, fill), painted_rect(&idle, fill));
        }
        settle_motion(&ctx, &mut state);
        assert_eq!(alpha(&frame(&ctx, &mut state, vec![])), 0);
    }

    #[test]
    fn keyboard_focus_reveals_an_action_without_hover() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let pencil = crate::ui::kit::phosphor_icon("pencil-simple")
            .unwrap()
            .0
            .to_string();
        let paint = |ui: &mut egui::Ui| {
            super::kit::HoverActions::for_card(ui).show(ui, |ui| {
                crate::ui::kit::icon_button(ui, "pencil-simple", "Edit comment").request_focus();
            });
        };
        ctx.run_ui(egui::RawInput::default(), paint)
            .drop_without_applying_deltas();
        let mut output = ctx.run_ui(egui::RawInput::default(), paint);
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == pencil && t.fallback_color.a() > 0)));
    }

    #[test]
    fn editing_a_lone_comment_does_not_reserve_an_empty_reply_row() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut root = crate::ui::fixtures::note("f", 73, 82, "One comment");
        root.submitted = true;
        root.edit_id = Some("root".into());
        let mut state = InlineAnnotationUi {
            threads: &mut super::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[root],
            draft: &mut None,
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let pencil = icon("pencil-simple");
        hover(&ctx, &mut state, "One comment");
        click(&ctx, &mut state, &pencil);
        assert!(state.threads.editors.contains_key(&0));
        let out = frame(&ctx, &mut state, vec![]);
        let visuals = &ctx.global_style().visuals;
        let card = painted_rect(&out, visuals.faint_bg_color);
        let editor = painted_rect(&out, visuals.text_edit_bg_color());
        assert!(
            card.bottom() - editor.bottom() <= editor.left() - card.left(),
            "empty reply row below the editor"
        );
    }

    #[test]
    fn inline_draft_keeps_header_and_shortcut_clear_of_editor() {
        use super::{ComposerMode, Delivery};

        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        // The code viewport stacks source rows without vertical spacing.
        ctx.global_style_mut(|style| style.spacing.item_spacing.y = 0.);
        let mut state = InlineAnnotationUi {
            threads: &mut super::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut Some(InlineDraft::from_lines("f", 73, 82, SourceSide::After)),
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let visuals = &ctx.global_style().visuals;
        for (mode, delivery) in [
            (ComposerMode::ReviewComment, Delivery::Unavailable),
            (ComposerMode::AskAi, Delivery::Unavailable),
            (ComposerMode::ReviewComment, Delivery::Ready),
        ] {
            let draft = state.draft.as_mut().unwrap();
            draft.mode = mode;
            let expect_shortcut = delivery == Delivery::Ready;
            draft.delivery = delivery;
            // The selected fill cross-fades when switching between Ask and Review.
            settle_motion(&ctx, &mut state);
            let out = frame(&ctx, &mut state, vec![]);
            let selected = painted_rect(&out, visuals.selection.bg_fill);
            let editor = painted_rect(&out, visuals.text_edit_bg_color());
            assert!(
                editor.top() > selected.bottom(),
                "{mode:?} touches the editor"
            );

            if expect_shortcut {
                let (hint, clip) = out
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().starts_with("Shift+Enter") => {
                            Some((
                                egui::Rect::from_min_size(t.pos, t.galley.size()),
                                shape.clip_rect,
                            ))
                        }
                        _ => None,
                    })
                    .expect("review shortcut");
                assert!(hint.top() > editor.bottom(), "shortcut touches the editor");
                assert!(
                    clip.contains_rect(hint),
                    "shortcut clipped by the draft viewport"
                );
            }
        }
    }

    #[test]
    fn file_discussion_reply_editor_has_no_line_number() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let comments = [crate::ui::fixtures::note("f", 0, 0, "File question")];
        let mut state = InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &comments,
            draft: &mut None,
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let controls = ["Reply to this thread…", "Reply now", "Add to review"];
        let initial = frame(&ctx, &mut state, vec![]);
        for label in controls {
            assert!(
                !initial.shapes.iter().any(
                    |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().ends_with(label))
                ),
                "visible before clicking Reply: {label}"
            );
        }
        let height = |out: &egui::FullOutput| {
            painted_rect(out, ctx.global_style().visuals.faint_bg_color).height()
        };
        hover(&ctx, &mut state, "File question");
        click(&ctx, &mut state, &icon("arrow-bend-up-left"));
        let opening = height(&frame(&ctx, &mut state, vec![]));
        settle_motion(&ctx, &mut state);
        let out = frame(&ctx, &mut state, vec![]);
        assert!(height(&initial) < opening && opening < height(&out));
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in controls {
            assert!(labels.iter().any(|s| s.ends_with(label)), "missing {label}");
        }
        assert!(
            !labels
                .iter()
                .any(|s| s.contains("L0") || s.contains("Line 1")),
            "{labels:?}"
        );
        assert_eq!(labels.iter().filter(|&&s| s == "File").count(), 1);
        hover(&ctx, &mut state, "File question");
        click(&ctx, &mut state, &icon("x-circle"));
        let closing = height(&frame(&ctx, &mut state, vec![]));
        assert!(height(&initial) < closing && closing < height(&out));
        settle_motion(&ctx, &mut state);
        assert_eq!(height(&frame(&ctx, &mut state, vec![])), height(&initial));
    }

    #[test]
    fn hovering_a_comment_while_replying_keeps_its_actions_and_draft() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut root = crate::ui::fixtures::note("f", 633, 637, "Original");
        root.submitted = true;
        root.edit_id = Some("root".into());
        root.delete_id = Some("root".into());
        let mut reply = crate::ui::fixtures::note("f", 633, 637, "Follow-up");
        reply.root_comment_index = Some(0);
        reply.edit_id = Some("reply".into());
        let mut state = InlineAnnotationUi {
            threads: &mut super::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[root, reply],
            draft: &mut None,
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let pencil = icon("pencil-simple");
        let trash = icon("trash");
        let count = |out: &egui::FullOutput, glyph: &str| {
            out.shapes
                .iter()
                .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == glyph))
                .count()
        };
        let initial = frame(&ctx, &mut state, vec![]);
        assert_eq!(count(&initial, &pencil), 0);
        assert_eq!(count(&initial, &trash), 0);
        hover(&ctx, &mut state, "Original");
        click(&ctx, &mut state, &icon("arrow-bend-up-left"));
        frame(&ctx, &mut state, vec![Event::Text("Draft".into())]);
        settle_motion(&ctx, &mut state);
        hover(&ctx, &mut state, "Draft");
        let idle = frame(&ctx, &mut state, vec![]);
        assert_eq!(count(&idle, &pencil), 0);
        assert_eq!(count(&idle, &trash), 0);
        assert_eq!(count(&idle, &icon("x")), 1);
        assert_eq!(count(&idle, &icon("x-circle")), 1);
        assert_eq!(count(&idle, &icon("caret-down")), 1);
        hover(&ctx, &mut state, "Original");
        click(&ctx, &mut state, &icon("x-circle"));
        assert!(state.draft.is_none());
        settle_motion(&ctx, &mut state);
        hover(&ctx, &mut state, "Original");
        click(&ctx, &mut state, &icon("arrow-bend-up-left"));
        assert_eq!(state.draft.as_ref().unwrap().body, "Draft");
        settle_motion(&ctx, &mut state);
        hover(&ctx, &mut state, "Original");
        let hovered = frame(&ctx, &mut state, vec![]);
        assert_eq!(count(&hovered, &pencil), 1);
        assert_eq!(count(&hovered, &trash), 1);
        click(&ctx, &mut state, &trash);
        click(&ctx, &mut state, "Cancel");
        assert_eq!(state.threads.delete, None);
        hover(&ctx, &mut state, "Follow-up");
        settle_motion(&ctx, &mut state);
        let nested = frame(&ctx, &mut state, vec![]);
        assert_eq!(count(&nested, &pencil), 1);
        assert_eq!(count(&nested, &trash), 0);
        click(&ctx, &mut state, &pencil);
        assert_eq!(state.threads.editors[&0].text, "Follow-up");
        click(&ctx, &mut state, "Cancel");
        assert_eq!(state.draft.as_ref().unwrap().body, "Draft");
    }

    fn assert_github_thread_header(ctx: &egui::Context, state: &mut InlineAnnotationUi<'_>) {
        let idle = frame(ctx, state, vec![]);
        for label in [
            "After lines 120–129",
            &icon("check-circle"),
            &icon("arrow-bend-up-left"),
        ] {
            assert!(
                !idle.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text().contains(label))),
                "visible at rest: {label}"
            );
        }
        hover(ctx, state, "@fangpenlin");
        let out = frame(ctx, state, vec![]);
        let fill = ctx.global_style().visuals.faint_bg_color;
        assert_eq!(painted_rect(&idle, fill), painted_rect(&out, fill));
        let ink = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        let color = t.galley.job.sections[0].format.color;
                        Some(if color == egui::Color32::PLACEHOLDER {
                            t.fallback_color
                        } else {
                            color
                        })
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let body = ctx.global_style().visuals.strong_text_color();
        assert_eq!(ink("test"), body, "Markdown comment");
        assert_eq!(ink("follow up"), body, "plain reply");
        assert_ne!(ink("Review by"), body);
        let position = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        assert!(!out.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("Resolve"))
        ));
        let resolve = position(&icon("check-circle"));
        let collapse = position(&icon("caret-down"));
        let reply = position(&icon("arrow-bend-up-left"));
        assert!(
            resolve.right() < collapse.left() && resolve.y_range().contains(collapse.center().y)
        );
        let lines = position("After lines 120–129");
        assert!(reply.top() > position("test").bottom());
        assert!(reply.right() < lines.left() && reply.y_range().contains(lines.center().y));
        assert!(reply.bottom() < position("follow up").top());
        for label in [
            &icon("github-logo"),
            "Review by",
            "After lines 120–129",
            "@fangpenlin",
            "test",
            "Pending",
            "follow up",
            &icon("check-circle"),
            &icon("arrow-bend-up-left"),
        ] {
            assert!(
                out.shapes.iter().any(
                    |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(label))
                ),
                "missing {label}"
            );
        }
    }

    #[test]
    fn github_thread_uses_annotation_header_and_groups_pending_replies() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut root = crate::ui::fixtures::note("f", 120, 129, "test");
        root.author = "@fangpenlin".into();
        root.markdown = Some(crate::shell::markdown::Markdown::parse(&root.body).into());
        root.submitted = true;
        root.can_toggle = true;
        let mut reply = crate::ui::fixtures::note("f", 120, 129, "follow up");
        reply.root_comment_index = Some(0);
        reply.last_edited_at = Some("2026-01-01T00:00:00Z".into());
        reply.edit_id = Some("pending-reply".into());
        reply.delete_id = Some("pending-reply".into());
        let comments = [root, reply];
        let mut state = InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &comments,
            draft: &mut None,
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        assert_github_thread_header(&ctx, &mut state);
        assert_eq!(
            inline_attachments("f", &comments, None, state.threads).len(),
            1
        );
        let pencil = icon("pencil-simple");
        hover(&ctx, &mut state, "follow up");
        state.threads.read_only = true;
        let out = frame(&ctx, &mut state, vec![]);
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "edited"))
        );
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == pencil))
        );
        state.threads.read_only = false;
        hover(&ctx, &mut state, "follow up");
        click(&ctx, &mut state, &pencil);
        let editing = frame(&ctx, &mut state, vec![]);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert!(!editing.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(t) if t.galley.text() == icon("arrow-bend-up-left"))));
        frame(&ctx, &mut state, vec![Event::Text("discard".into())]);
        let first = state.threads.editors[&0].opened;
        click(&ctx, &mut state, "Cancel");
        assert_eq!(state.threads.edit, None);
        hover(&ctx, &mut state, "follow up");
        click(&ctx, &mut state, &pencil);
        assert_ne!(state.threads.editors[&0].opened, first);
        frame(&ctx, &mut state, vec![Event::Text("!".into())]);
        assert_eq!(state.threads.editors[&0].text, "follow up!");
        click(&ctx, &mut state, "Save changes");
        assert_eq!(state.threads.edit.take(), Some((1, "follow up!".into())));
        // A successful write refreshes the thread before actions become available.
        state.threads.editors.clear();
        let trash = icon("trash");
        hover(&ctx, &mut state, "follow up");
        click(&ctx, &mut state, &trash);
        assert_eq!(state.threads.delete, None);
        click(&ctx, &mut state, "Delete comment");
        assert_eq!(state.threads.delete.take(), Some(1));
        hover(&ctx, &mut state, "@fangpenlin");
        click(&ctx, &mut state, "After lines 120–129");
        assert_eq!(state.threads.jump, Some(0));
        hover(&ctx, &mut state, "@fangpenlin");
        click(&ctx, &mut state, &icon("check-circle"));
        assert_eq!(state.threads.toggle, Some(0));
        hover(&ctx, &mut state, "@fangpenlin");
        check_thread_animation(&ctx, &mut state);
    }

    fn check_thread_animation(ctx: &egui::Context, state: &mut InlineAnnotationUi<'_>) {
        let collapse = crate::ui::kit::phosphor_icon("caret-down")
            .unwrap()
            .0
            .to_string();
        click(ctx, state, &collapse);
        let blocks = inline_attachments("f", state.comments, None, state.threads);
        assert!(blocks[0].collapsed);
        let height = |out: &egui::FullOutput| {
            painted_rect(out, ctx.global_style().visuals.faint_bg_color).height()
        };
        let closing = height(&frame(ctx, state, vec![]));
        settle_motion(ctx, state);
        let out = frame(ctx, state, vec![]);
        let closed = height(&out);
        assert!(closing > closed);
        state.threads.collapsed.remove(&0);
        let opening = height(&frame(ctx, state, vec![]));
        settle_motion(ctx, state);
        let open = height(&frame(ctx, state, vec![]));
        assert!(closed < opening && opening < open && closing < open);
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="follow up"))
        );
    }

    #[test]
    fn range_hint_requires_a_click_and_does_not_submit() {
        let ctx = egui::Context::default();
        let mut draft = InlineDraft::from_lines("f", 1943, 1955, SourceSide::After);
        draft.body = "abc".into();
        draft.delivery = crate::shell::Delivery::Failed("could not be resolved".into());
        let mut threads = super::Threads {
            suggestion: Some((draft.editor, 1944, 1953)),
            range_status: super::RangeStatus::Outside,
            ..Default::default()
        };
        let mut state = InlineAnnotationUi {
            threads: &mut threads,
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut Some(draft),
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        frame(&ctx, &mut state, vec![]);
        assert!(!state.threads.use_suggestion);
        click(&ctx, &mut state, "Use L1944–1953");
        assert!(state.threads.use_suggestion);
        assert!(matches!(
            state.draft.as_ref().unwrap().delivery,
            crate::shell::Delivery::Failed(_)
        ));
    }

    #[test]
    fn sending_review_keeps_annotation_header_and_body() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut draft = InlineDraft::from_lines("f", 8, 5, SourceSide::Before);
        draft.delivery = crate::shell::Delivery::Ready;
        draft.body = "Check the return value".into();
        let mut state = InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut Some(draft),
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let card_top = |out: &egui::FullOutput| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == ctx.global_style().visuals.faint_bg_color => {
                        Some((r.rect.left_top(), r.rect.right_top()))
                    }
                    _ => None,
                })
                .expect("annotation card")
        };
        let editing = card_top(&frame(&ctx, &mut state, vec![]));
        state.draft.as_mut().unwrap().delivery = crate::shell::Delivery::Sending;
        hover(&ctx, &mut state, "You");
        let out = frame(&ctx, &mut state, vec![]);
        assert_eq!(card_top(&out), editing, "card shifted when sending");
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Path(path) if !path.closed && path.points.len() > 4)), "missing loading indicator");
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        for expected in [
            &icon("github-logo"),
            "Review by",
            "Before lines 5–8",
            "You",
            "Check the return value",
        ] {
            assert!(
                labels.iter().any(|t| t.ends_with(expected)),
                "missing {expected} in {labels:?}"
            );
        }
        assert!(
            !labels
                .iter()
                .any(|t| matches!(*t, "Pending" | "Comment now" | "Sending to GitHub…"))
        );
    }

    #[test]
    fn command_enter_only_publishes_a_focused_ready_comment() {
        use super::{Delivery, RangeStatus};

        let ctx = egui::Context::default();
        crate::ui::ai::select_fixture_model(&ctx);
        let mut draft = InlineDraft::from_lines("f", 8, 5, SourceSide::Before);
        draft.delivery = Delivery::Ready;
        draft.body = "A question".into();
        let mut state = InlineAnnotationUi {
            threads: &mut super::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut Some(draft),
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut false,
        };
        let submit = || enter(Modifiers::CTRL | Modifiers::COMMAND);
        frame(&ctx, &mut state, submit());
        assert_eq!(state.draft.as_ref().unwrap().delivery, Delivery::Ready);
        *state.draft_focus = true;
        state.threads.range_status = RangeStatus::Outside;
        frame(&ctx, &mut state, submit());
        assert_eq!(state.draft.as_ref().unwrap().delivery, Delivery::Ready);
        state.threads.range_status = RangeStatus::Inline;
        for extra in [Modifiers::SHIFT, Modifiers::ALT] {
            frame(
                &ctx,
                &mut state,
                enter(Modifiers::COMMAND | Modifiers::CTRL | extra),
            );
            assert_eq!(state.draft.as_ref().unwrap().delivery, Delivery::Ready);
        }
        state.threads.posting = super::Posting::ImmediateOnly;
        let out = frame(&ctx, &mut state, enter(Modifiers::SHIFT));
        assert_eq!(state.draft.as_ref().unwrap().delivery, Delivery::Ready);
        assert!(!out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("Add to review"))));
        frame(&ctx, &mut state, enter(Modifiers::NONE));
        assert_eq!(state.draft.as_ref().unwrap().body, "A question\n");
        // A restored comment may differ from the mode last used in another file.
        assert_eq!(super::initial_mode(&ctx), super::ComposerMode::AskAi);
        frame(&ctx, &mut state, submit());
        assert_eq!(
            super::initial_mode(&ctx),
            super::ComposerMode::ReviewComment
        );
        let draft = state.draft.as_ref().unwrap();
        assert_eq!(draft.delivery, Delivery::PublishNow);
        assert_eq!(draft.body, "A question\n");
    }

    #[test]
    fn direct_button_label_and_icon_have_high_contrast() {
        fn luminance(color: egui::Color32) -> f32 {
            let rgb = egui::Rgba::from(color);
            0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
        }
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let ctx = egui::Context::default();
            ctx.set_theme(theme);
            crate::ui::kit::install_fonts(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::thread::actions(
                    ui,
                    "Comment now",
                    super::kit::Readiness::Ready,
                    super::Posting::PendingOrImmediate,
                );
            });
            out.textures_delta.clear();
            let label = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with("Comment now") => Some(t),
                    _ => None,
                })
                .expect("direct button label");
            let center = label.pos + label.galley.size() * 0.5;
            let bg = out
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.rect.contains(center) => Some(luminance(r.fill)),
                    _ => None,
                })
                .expect("button background");
            for section in &label.galley.job.sections {
                let fg = luminance(section.format.color);
                let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                assert!(ratio >= 7., "{theme:?} contrast {ratio}");
            }
        }
    }

    #[test]
    fn keyboard_submission_keeps_replies_on_their_root() {
        let ctx = egui::Context::default();
        let mut state = InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut Some(InlineDraft::from_lines("f", 8, 5, SourceSide::Before)),
            edit_id: &mut None,
            draft_scroll: &mut false,
            draft_focus: &mut true,
        };
        state.draft.as_mut().unwrap().delivery = crate::shell::Delivery::Ready;
        frame(&ctx, &mut state, vec![]);
        frame(&ctx, &mut state, vec![Event::Text("A question".into())]);
        frame(&ctx, &mut state, enter(Modifiers::SHIFT));
        let mut draft = state.draft.take().unwrap();
        assert_eq!(draft.delivery, crate::shell::Delivery::AddToPendingReview);
        assert_eq!(state.comments.len(), 0);
        let mut saved = draft.take_comment();
        saved.submitted = true;
        let upstream = [saved];
        state.comments = &upstream;
        hover(&ctx, &mut state, "A question");
        click(&ctx, &mut state, &icon("arrow-bend-up-left"));
        assert_eq!(
            state.draft.as_ref().unwrap().delivery,
            crate::shell::Delivery::Ready
        );
        frame(&ctx, &mut state, vec![Event::Text("An answer".into())]);
        assert_eq!(state.draft.as_ref().unwrap().body, "An answer");
        frame(
            &ctx,
            &mut state,
            enter(Modifiers::MAC_CMD | Modifiers::COMMAND),
        );
        let reply = state.draft.as_ref().unwrap();
        assert_eq!(reply.delivery, crate::shell::Delivery::PublishNow);
        assert_eq!(reply.root_comment_index, Some(0));
        assert_eq!(reply.address, state.comments[0].address);
        assert_eq!(reply.body, "An answer");
        assert_eq!(state.comments.len(), 1);
        state.threads.viewer_handle = Some("@reviewer".into());
        state.draft.as_mut().unwrap().delivery = crate::shell::Delivery::Sending;
        let output = frame(&ctx, &mut state, vec![]);
        for label in ["An answer", "@reviewer"] {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
            );
        }
        state.draft.as_mut().unwrap().delivery = crate::shell::Delivery::Failed("Try again".into());
        settle_motion(&ctx, &mut state);
        click(&ctx, &mut state, "Reply now");
        let retry = state.draft.as_ref().unwrap();
        assert_eq!(retry.delivery, crate::shell::Delivery::PublishNow);
        assert_eq!(retry.body, "An answer");
    }
}

#[test]
fn undo_history_follows_the_draft_across_modes_but_not_reopening() {
    let ctx = egui::Context::default();
    let mut draft = InlineDraft::from_lines("f", 2, 2, crate::diff::SourceSide::After);
    let field = |draft: &mut InlineDraft| {
        let mut id = None;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            composer(
                ui,
                draft,
                &mut true,
                &mut id,
                RangeStatus::Inline,
                crate::ui::inline_annotations::Posting::PendingOrImmediate,
                &[],
            );
        })
        .drop_without_applying_deltas();
        id.unwrap()
    };
    let review = field(&mut draft);
    draft.mode = ComposerMode::AskAi;
    assert_eq!(review, field(&mut draft));
    let mut reopened = InlineDraft::from_lines("f", 2, 2, crate::diff::SourceSide::After);
    assert_ne!(review, field(&mut reopened));
}

#[test]
fn discard_stays_at_the_top_right_when_the_header_wraps() {
    let ctx = egui::Context::default();
    super::kit::install_fonts(&ctx);
    let close = super::kit::phosphor_icon("x").unwrap().0.to_string();
    for width in [190., 640.] {
        let mut draft = InlineDraft::from_lines("f", 100, 120, crate::diff::SourceSide::After);
        let mut corner = egui::Pos2::ZERO;
        let mut paint = |ui: &mut egui::Ui| {
            ui.set_width(width);
            corner = ui.available_rect_before_wrap().right_top();
            composer(
                ui,
                &mut draft,
                &mut false,
                &mut None,
                RangeStatus::Inline,
                crate::ui::inline_annotations::Posting::PendingOrImmediate,
                &[],
            );
        };
        ctx.run_ui(egui::RawInput::default(), &mut paint)
            .drop_without_applying_deltas();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(egui::pos2(20., 20.))],
                ..Default::default()
            },
            paint,
        );
        output.textures_delta.clear();
        let icon = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == close => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("visible discard icon");
        assert!(
            icon.distance(corner) < 24.,
            "icon {icon:?} moved away from {corner:?}"
        );
    }
}

fn time_label(created: jiff::Timestamp, now: jiff::Timestamp) -> String {
    let seconds = now.as_second() - created.as_second();
    match seconds {
        -59..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86_400 => format!("{}h ago", seconds / 3600),
        86_400..604_800 => format!("{}d ago", seconds / 86_400),
        _ => created.strftime("%b %-d, %Y").to_string(),
    }
}

pub(super) fn timestamp(ui: &mut Ui, time: &crate::shell::ReviewTime) {
    let now = jiff::Timestamp::now();
    let label = time_label(time.created, now);
    let color = thread::metadata_color(ui);
    let clock = kit::action_label(ui, "clock", &label, color);
    let response = if time.url.starts_with("https://github.com/") {
        if ui.opacity() == 0. {
            kit::HoverActions::link(ui, clock)
        } else {
            ui.hyperlink_to(clock, &time.url)
        }
    } else {
        ui.label(clock)
    };
    if ui.is_rect_visible(response.rect)
        && (now.as_second() - time.created.as_second()).abs() < 604_800
    {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(60));
    }
    response.on_hover_ui(|ui| {
        ui.label(time.created.strftime("%Y-%m-%d %H:%M:%S UTC").to_string());
    });
}

#[test]
fn review_time_switches_from_relative_to_calendar_dates() {
    let start: jiff::Timestamp = "2026-01-02T03:04:05Z".parse().unwrap();
    for (seconds, expected) in [
        (0, "just now"),
        (60, "1m ago"),
        (7200, "2h ago"),
        (86_400, "1d ago"),
        (604_800, "Jan 2, 2026"),
    ] {
        assert_eq!(
            time_label(start, start + std::time::Duration::from_secs(seconds)),
            expected
        );
    }
}

#[test]
fn timestamp_hover_and_click_use_the_exact_comment() {
    let ctx = egui::Context::default();
    super::kit::install_fonts(&ctx);
    let glyph = super::kit::phosphor_icon("clock").unwrap().0;
    let expected = format!("{glyph}Jan 2, 2020");
    let time = crate::shell::ReviewTime {
        created: "2020-01-02T03:04:05Z".parse().unwrap(),
        url: "https://github.com/o/r/pull/1#discussion_r42".into(),
    };
    let paint = |seconds, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                time: Some(seconds),
                events,
                ..Default::default()
            },
            |ui| timestamp(ui, &time),
        );
        out.textures_delta.clear();
        out
    };
    let pos = paint(0., vec![])
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == expected => {
                let row = &t.galley.rows[0];
                Some(t.pos + row.pos.to_vec2() + row.glyphs[0].logical_rect().center().to_vec2())
            }
            _ => None,
        })
        .expect("visible timestamp");
    paint(0.1, vec![egui::Event::PointerMoved(pos)]);
    paint(1., vec![]);
    let hover = paint(1.1, vec![]);
    assert!(hover.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("2020-01-02 03:04:05 UTC"))));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    paint(1.2, vec![button(true)]);
    let click = paint(1.3, vec![button(false)]);
    assert!(
        click
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::OutputCommand::OpenUrl(link) if link.url == time.url))
    );
}

#[test]
fn dated_thread_keeps_reply_and_metadata_below_short_text() {
    let ctx = egui::Context::default();
    super::kit::install_fonts(&ctx);
    let mut root = crate::ui::fixtures::note("f", 1000, 1200, "test");
    root.author = "@a-very-long-github-reviewer-handle".into();
    root.submitted = true;
    root.can_toggle = true;
    root.time = Some(crate::shell::ReviewTime {
        created: "2020-01-02T03:04:05Z".parse().unwrap(),
        url: "https://github.com/o/r/pull/1#discussion_r1".into(),
    });
    let mut state = InlineAnnotationUi {
        threads: &mut Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[root],
        draft: &mut None,
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut false,
    };
    let mut paint = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(535., 220.));
                paint_inline_block(ui, rect, 0, &mut state);
            },
        )
    };
    paint(vec![]).textures_delta.clear();
    let mut output = paint(vec![egui::Event::PointerMoved(egui::pos2(35., 24.))]);
    output.textures_delta.clear();
    let collapse = super::kit::phosphor_icon("caret-down")
        .unwrap()
        .0
        .to_string();
    let glyph = super::kit::phosphor_icon("clock").unwrap().0;
    let bounds = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let timestamp = bounds(&format!("{glyph}Jan 2, 2020"));
    let lines = bounds("After lines 1000–1200");
    assert!(lines.right() < timestamp.left());
    assert!(lines.y_range().contains(timestamp.center().y));
    let caret = bounds(&collapse);
    assert!(caret.right() <= 535.);
    let reply = bounds(
        &super::kit::phosphor_icon("arrow-bend-up-left")
            .unwrap()
            .0
            .to_string(),
    );
    assert!(bounds("test").bottom() < lines.top());
    assert!(reply.left() < bounds("test").right() && reply.right() < lines.left());
    assert!(reply.y_range().contains(timestamp.center().y));
    assert!((caret.right()..=535.).contains(&timestamp.right()));
}

#[test]
fn wrapped_markdown_keeps_metadata_below_the_last_row_without_hover_reflow() {
    for text in [
        "code ".repeat(13),
        "code ".repeat(20),
        format!("> {}", "code ".repeat(13)),
        format!("- First\n  - {}", "code ".repeat(13)),
    ] {
        let ctx = egui::Context::default();
        super::kit::install_fonts(&ctx);
        let md = crate::shell::markdown::Markdown::parse(text.trim());
        let mut height = 0.;
        let mut paint = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(340.);
                    let actions = kit::HoverActions::for_card(ui);
                    let _ = md.show_answer(ui, None);
                    thread::ai_footer(
                        ui,
                        actions,
                        Some(jiff::Timestamp::now()),
                        |_| {},
                        |ui| {
                            thread::Anchor::After.link(ui, 100, 110);
                        },
                    );
                    height = ui.min_rect().height();
                },
            );
            output.textures_delta.clear();
            (height, output)
        };
        let (idle, _) = paint(vec![]);
        let (hovered, out) = paint(vec![egui::Event::PointerMoved(egui::pos2(10., 10.))]);
        assert_eq!(idle, hovered);
        let label = |prefix: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(prefix) => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {prefix}"))
        };
        let body = label("code");
        assert!(body.galley.rows.len() > 1);
        let last = body
            .galley
            .rows
            .last()
            .unwrap()
            .rect()
            .translate(body.pos.to_vec2());
        let lines = label("After lines 100–110").visual_bounding_rect();
        assert!(lines.top() >= last.bottom(), "{last:?} {lines:?}");
    }
}

#[test]
fn hidden_timestamp_ignores_a_direct_tap() {
    let ctx = egui::Context::default();
    let time = crate::shell::ReviewTime {
        created: jiff::Timestamp::now(),
        url: "https://github.com/o/r/pull/1#discussion_r42".into(),
    };
    let paint = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_opacity(0.);
                timestamp(ui, &time);
            },
        )
    };
    paint(vec![]).drop_without_applying_deltas();
    let pos = egui::pos2(15., 10.);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    paint(vec![egui::Event::PointerMoved(pos), button(true)]).drop_without_applying_deltas();
    let click = paint(vec![button(false)]);
    assert!(
        !click
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::OutputCommand::OpenUrl(_)))
    );
}

#[test]
fn linked_and_local_timestamps_use_the_same_ink() {
    let ctx = egui::Context::default();
    super::kit::install_fonts(&ctx);
    let created = "2020-01-02T03:04:05Z".parse().unwrap();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        for url in ["https://github.com/o/r/pull/1#discussion_r42", ""] {
            if url.is_empty() {
                super::ai::widgets::style(ui);
            }
            timestamp(
                ui,
                &crate::shell::ReviewTime {
                    created,
                    url: url.into(),
                },
            );
        }
    });
    out.textures_delta.clear();
    let colors: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text().ends_with("Jan 2, 2020") => Some(
                t.galley
                    .job
                    .sections
                    .iter()
                    .map(|s| s.format.color)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(colors.len(), 2);
    assert_eq!(colors[0], colors[1]);
}
