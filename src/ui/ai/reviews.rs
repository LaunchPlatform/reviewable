//! Session-only proposals. The host binds each operation to one annotation,
//! chat and model. No tool can modify an editor or send a GitHub write.
use super::{
    ChatTurn, ToolCall,
    actions::{Actions, DENIED, INVALID, definition, field},
};
use crate::shell::{Delivery, InlineDraft, ReviewComment};
use crate::ui::inline_annotations::{self, thread};
use crate::ui::kit::{self, AnnotationKind};
use reviewable_ai::provider::{Permission, Result, tools::Outcome};
use serde_json::{Value, json};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(super) struct Anchor {
    draft: InlineDraft,
    roots: Vec<u64>,
}

impl Anchor {
    pub(super) fn capture(draft: &InlineDraft, comments: &[ReviewComment]) -> Self {
        let mut target = InlineDraft::from_lines(
            &draft.path,
            draft.start_line,
            draft.end_line,
            draft.source_side,
        );
        target.address.clone_from(&draft.address);
        if draft.delivery == Delivery::Ready {
            target.delivery = Delivery::Ready;
        }
        let roots = comments
            .iter()
            .filter(|c| matches_root(c, draft))
            .filter_map(|c| c.database_id)
            .collect();
        Self {
            draft: target,
            roots,
        }
    }

    fn root<'a>(
        &self,
        change: &Change,
        comments: &'a [ReviewComment],
    ) -> Option<(usize, &'a ReviewComment)> {
        let root = change.root?;
        comments
            .iter()
            .enumerate()
            .find(|(_, c)| c.database_id == Some(root) && matches_root(c, &self.draft))
    }

    pub(super) fn draft(&self, change: &Change, comments: &[ReviewComment]) -> Option<InlineDraft> {
        if !change.active() || self.draft.delivery != Delivery::Ready {
            return None;
        }
        let mut draft = if change.root.is_some() {
            let (index, comment) = self.root(change, comments)?;
            InlineDraft::reply(index, comment)
        } else {
            let d = &self.draft;
            let mut fresh =
                InlineDraft::from_lines(&d.path, d.start_line, d.end_line, d.source_side);
            fresh.address.clone_from(&d.address);
            fresh
        };
        draft.body.clone_from(change.wording()?);
        draft.delivery = Delivery::Ready;
        Some(draft)
    }
}

fn matches_root(c: &ReviewComment, d: &InlineDraft) -> bool {
    c.root_comment_index.is_none()
        && c.submitted
        && !c.resolved
        && c.path == d.path
        && c.source_side == d.source_side
        && c.start_line <= d.end_line
        && c.end_line >= d.start_line
}

pub(in crate::ui) struct Change {
    id: String,
    root: Option<u64>,
    previous: Option<String>,
    body: Option<String>,
    // Both views share the editor. Only the approved text crosses to the worker.
    edit: std::sync::Mutex<Option<Edit>>,
    approved_edit: OnceLock<String>,
    applied: OnceLock<()>,
    superseded: OnceLock<()>,
}

struct Edit {
    opened: u64,
    text: String,
}

fn valid_body(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 4096
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

impl Change {
    fn wording(&self) -> Option<&String> {
        self.approved_edit.get().or(self.body.as_ref())
    }

    fn active(&self) -> bool {
        self.applied.get().is_some() && self.superseded.get().is_none() && self.body.is_some()
    }
}

pub(super) struct Scope {
    turn: u64,
    anchor: Anchor,
    items: Vec<Arc<Change>>,
}

impl super::ChatAndNoteState {
    pub(super) fn review_scope(
        &self,
        chat: usize,
        key: u64,
        id: u64,
        model: usize,
    ) -> Option<Scope> {
        let note = self.notes.iter().find(|n| n.key == key && !n.dismissed)?;
        let anchor = note.review.clone()?;
        let prior = self.tool_tabs.chats[chat]
            .turns
            .iter()
            .filter(|m| m.id < id && m.note_key == Some(key) && m.model == model);
        Some(Scope::capture(id, anchor, prior))
    }
}

impl Scope {
    pub(super) fn capture<'a>(
        turn: u64,
        anchor: Anchor,
        prior: impl Iterator<Item = &'a ChatTurn>,
    ) -> Self {
        let items = prior
            .filter_map(|m| m.activity.as_ref())
            .flat_map(|a| a.iter())
            .filter_map(|slot| slot.get()?.review.get())
            .filter(|change| change.active())
            .cloned()
            .collect();
        Self {
            turn,
            anchor,
            items,
        }
    }

    pub(super) fn definitions(tools: &mut Vec<Value>) {
        let string = json!({"type":"string"});
        tools.push(definition("propose_review_comment", "Propose local review wording for these lines. Set reply_to to an empty string for a new comment, 'here' for the sole overlapping thread, or its root GitHub comment ID. Never publishes.", &json!({"body":string,"reply_to":string})));
        tools.push(definition(
            "list_review_proposals",
            "List active local proposals for this annotation, chat and model. Long bodies are previewed.",
            &json!({}),
        ));
        tools.push(definition(
            "update_review_proposal",
            "Replace a local proposal's body by ID, keeping its target.",
            &json!({"id":string,"body":string}),
        ));
        tools.push(definition(
            "delete_review_proposal",
            "Remove a local proposal by ID. Does not affect comments or drafts.",
            &json!({"id":string}),
        ));
    }

    fn prepare(
        &self,
        name: &str,
        args: &Value,
        index: usize,
    ) -> Result<(Arc<Change>, Option<usize>)> {
        let (id, root, previous, position) = if name == "propose_review_comment" {
            if self.items.len() >= 6 {
                return Err("Six active proposals already exist.");
            }
            let root = match args["reply_to"].as_str().ok_or(INVALID)? {
                "" => None,
                "here" if self.anchor.roots.len() == 1 => Some(self.anchor.roots[0]),
                id => Some(
                    self.anchor
                        .roots
                        .iter()
                        .copied()
                        .find(|r| r.to_string() == id)
                        .ok_or("Select one review thread or specify its root comment ID.")?,
                ),
            };
            (format!("p{}-{index}", self.turn), root, None, None)
        } else {
            let id = field(args, "id")?;
            let pos = self
                .items
                .iter()
                .position(|item| item.id == id && item.active())
                .ok_or(DENIED)?;
            let old = &self.items[pos];
            (old.id.clone(), old.root, old.wording().cloned(), Some(pos))
        };
        let body = if name == "delete_review_proposal" {
            None
        } else {
            let text = field(args, "body")?;
            if !valid_body(text) || previous.as_deref() == Some(text) {
                return Err(INVALID);
            }
            Some(text.to_owned())
        };
        Ok((
            Arc::new(Change {
                id,
                root,
                previous,
                body,
                edit: std::sync::Mutex::default(),
                approved_edit: OnceLock::new(),
                applied: OnceLock::new(),
                superseded: OnceLock::new(),
            }),
            position,
        ))
    }
}

impl Actions {
    pub(super) fn review_allowed(&self) -> bool {
        self.reviews.is_some()
            && !self.explain
            && self.current.is_none()
            && self.access.is_some_and(|a| a.reviews != Permission::Off)
    }

    pub(super) fn review(
        &mut self,
        name: &str,
        args: &Value,
        call: &ToolCall,
        cancel: &AtomicBool,
    ) -> Result<Outcome> {
        if !self.review_allowed() || cancel.load(Ordering::Relaxed) {
            return Err(DENIED);
        }
        let permission = self.access.ok_or(DENIED)?.reviews;
        let scope = self.reviews.as_ref().ok_or(DENIED)?;
        if name == "list_review_proposals" {
            if !self.authorize(
                permission,
                "Share local review proposals from this annotation with the model?",
                call,
                cancel,
            )? {
                return Ok(Outcome::Evidence("User declined.".into()));
            }
            let items: Vec<_> = scope
                .items
                .iter()
                // Keep every ID and target available even with six 4 KiB bodies.
                .map(|p| {
                    let body = p.wording().map_or("", String::as_str);
                    let preview = &body[..body.floor_char_boundary(256)];
                    json!({"id":p.id,"reply_to":p.root.map(|r|r.to_string()),"body":preview,"truncated":preview.len()<body.len()})
                })
                .collect();
            return Ok(Outcome::Evidence(json!(items).to_string()));
        }
        let (change, position) = scope.prepare(
            name,
            args,
            self.activity.iter().filter(|s| s.get().is_some()).count(),
        )?;
        call.review.set(Arc::clone(&change)).map_err(|_| DENIED)?;
        if !self.authorize(permission, "Local review proposal", call, cancel)? {
            return Ok(Outcome::Evidence(
                "User rejected the change. Do not retry.".into(),
            ));
        }
        let scope = self.reviews.as_mut().ok_or(DENIED)?;
        if let Some(pos) = position {
            scope
                .items
                .remove(pos)
                .superseded
                .set(())
                .map_err(|()| DENIED)?;
        }
        let _ = change.applied.set(());
        if change.body.is_some() {
            scope.items.push(Arc::clone(&change));
        }
        Ok(Outcome::Evidence(format!(
            "Applied locally: {}. Nothing was posted.",
            change.id
        )))
    }
}

enum Event {
    Decide(bool),
    Draft,
    Copy,
}

enum Handoff {
    Draft,
    Copy,
}

impl Change {
    fn confirm(&self, ui: &mut egui::Ui) -> Option<Event> {
        let mut edit = self.edit.try_lock().ok()?;
        let mut valid = true;
        let mut changed = false;
        let mut cancel = false;
        let event = thread::composer_frame(ui, |ui| {
            if let Some(original) = &self.body {
                let draft = edit.get_or_insert_with(|| Edit {
                    opened: ui.ctx().cumulative_frame_nr(),
                    text: original.clone(),
                });
                let id = ui.make_persistent_id(("proposal", draft.opened));
                let focused = ui.is_enabled() && ui.memory(|m| m.has_focus(id));
                cancel = focused
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                inline_annotations::text_field(
                    ui,
                    &mut draft.text,
                    id,
                    "Edit comment…",
                    inline_annotations::FieldMode::Proposal,
                );
                changed = &draft.text != original;
                valid = valid_body(&draft.text);
                if !valid {
                    ui.colored_label(ui.visuals().warn_fg_color,
                        "Enter a comment of up to 4096 bytes without unsupported control characters.");
                }
            }
            ui.horizontal_wrapped(|ui| {
                thread::action_row(ui, |ui| {
                    let label = if changed { "Approve edit" } else { "Approve" };
                    let ready = if valid {
                        kit::Readiness::Ready
                    } else {
                        kit::Readiness::Empty
                    };
                    if kit::primary(ui, "check", label, ready) {
                        if changed && let Some(draft) = edit.take() {
                            let _ = self.approved_edit.set(draft.text);
                        }
                        return Some(Event::Decide(true));
                    }
                    if ui
                        .add(kit::button(kit::action_label(
                            ui,
                            "x",
                            "Reject",
                            ui.visuals().text_color(),
                        )))
                        .clicked()
                    {
                        return Some(Event::Decide(false));
                    }
                    if changed && ui.add(kit::button("Cancel edit")).clicked() {
                        cancel = true;
                    }
                    None
                })
            })
            .inner
        });
        if cancel || event.is_some() {
            *edit = None;
            ui.ctx().request_repaint();
        }
        ui.weak("Approval saves locally. Nothing is posted.");
        event
    }

    fn card(
        &self,
        ui: &mut egui::Ui,
        decision: Option<&super::Approval>,
        status: super::RequestStatus,
        editor: Option<Handoff>,
    ) -> Option<Event> {
        let pending = status == super::RequestStatus::Pending;
        thread::annotation(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let title = if self.body.is_none() {
                    "Delete proposal?"
                } else if self.root.is_some() {
                    "Reply"
                } else {
                    crate::shell::ComposerMode::ReviewComment.label()
                };
                AnnotationKind::Review.heading(ui, title);
                if let Some(root) = self.root {
                    ui.weak(format!("#{root}"));
                }
                AnnotationKind::Ai.heading(
                    ui,
                    if self.previous.is_some() && self.body.is_some() {
                        "AI revision"
                    } else {
                        "AI proposal"
                    },
                );
            });
            if let Some(old) = &self.previous {
                if self.body.is_some() {
                    ui.weak("Current");
                }
                thread::review_text(ui, old);
                if self.body.is_some() {
                    ui.strong("Proposed");
                }
            }
            if pending && decision.is_some_and(|a| a.decision.get().is_none()) {
                return self.confirm(ui);
            }
            // An approval may expire while the reviewer is still typing.
            if !pending
                && let Ok(edit) = self.edit.try_lock()
                && let Some(draft) = edit.as_ref()
                && self.body.as_ref() != Some(&draft.text)
            {
                ui.weak("Edit not applied");
                thread::review_text(ui, &draft.text);
                if ui.add(kit::button("Copy edit")).clicked() {
                    ui.ctx().copy_text(draft.text.clone());
                }
                return None;
            }
            if let Some(text) = self.wording() {
                thread::review_text(ui, text);
            }
            if self.active() {
                ui.weak("Saved locally · Not posted");
                if let Some(handoff) = editor {
                    let (label, event) = match handoff {
                        Handoff::Draft => ("Open review draft", Event::Draft),
                        Handoff::Copy => ("Copy wording", Event::Copy),
                    };
                    if ui.add(kit::button(label)).clicked() {
                        return Some(event);
                    }
                }
            } else if self.applied.get().is_some() {
                ui.weak(if self.body.is_none() {
                    "Deleted locally"
                } else {
                    "Superseded"
                });
            } else if let Some(approval) = decision
                && approval.decision.get() == Some(&false)
            {
                ui.weak("Rejected");
            } else {
                ui.weak(if pending { "Saving…" } else { "Not applied" });
            }
            None
        })
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    turn: &ChatTurn,
    inline: Option<(
        &Anchor,
        &crate::ui::inline_annotations::InlineAnnotationUi<'_>,
    )>,
) -> Option<InlineDraft> {
    let activity = turn.activity.as_ref()?;
    for (i, call) in activity.iter().filter_map(OnceLock::get).enumerate() {
        let Some(change) = call.review.get() else {
            continue;
        };
        let approval = call.approval.get();
        let status = if call.status.get().is_some() {
            super::RequestStatus::Complete
        } else {
            turn.status
        };
        let editor = inline.filter(|_| change.active()).map(|(anchor, state)| {
            let available = state.draft.is_none()
                && anchor.draft.delivery == Delivery::Ready
                && !state.threads.read_only
                && !state.threads.writes.submitting
                && (change.root.is_none()
                    || anchor
                        .root(change, state.comments)
                        .is_some_and(|(index, root)| {
                            crate::ui::inline_annotations::saved::reply_available(
                                state.threads,
                                index,
                                root,
                            )
                        }));
            if available {
                Handoff::Draft
            } else {
                Handoff::Copy
            }
        });
        match ui
            .push_id(("review", turn.id, i, inline.is_some()), |ui| {
                change.card(ui, approval, status, editor)
            })
            .inner
        {
            Some(Event::Decide(value)) => {
                if let Some(a) = approval {
                    let _ = a.decision.set(value);
                }
            }
            Some(Event::Copy) => {
                if let Some(text) = change.wording() {
                    ui.ctx().copy_text(text.clone());
                }
            }
            Some(Event::Draft) => {
                let (anchor, state) = inline?;
                return anchor.draft(change, state.comments);
            }
            None => (),
        }
    }
    None
}

#[cfg(feature = "storybook")]
#[derive(Default)]
pub(in crate::ui) struct Sample {
    activity: super::actions::Activity,
}

#[cfg(feature = "storybook")]
impl Sample {
    fn call(&self, root: Option<u64>) -> &ToolCall {
        self.activity[0].get_or_init(|| {
            let body = if root.is_some() {
                "Agreed. Could we also test an empty path so this case stays covered?"
            } else {
                concat!(
                    "Could we check the path before opening the file? ",
                    "An empty path currently skips the fallback."
                )
            };
            let change = Change {
                id: "p1".into(),
                root,
                previous: None,
                body: Some(body.into()),
                edit: std::sync::Mutex::default(),
                approved_edit: OnceLock::new(),
                applied: OnceLock::new(),
                superseded: OnceLock::new(),
            };
            let approval = super::Approval {
                detail: String::new(),
                decision: OnceLock::new(),
            };
            ToolCall {
                approval: OnceLock::from(approval),
                review: OnceLock::from(Arc::new(change)),
                name: "propose_review_comment",
                status: OnceLock::new(),
            }
        })
    }

    fn finish(&mut self, ui: &mut egui::Ui) -> bool {
        let call = self.call(None);
        let decision = call.approval.get().and_then(|a| a.decision.get());
        if decision == Some(&true)
            && let Some(change) = call.review.get()
        {
            let _ = change.applied.set(());
        }
        if decision.is_some() && ui.button("Reset").clicked() {
            *self = Self::default();
            return true;
        }
        false
    }

    pub(in crate::ui) fn example(&mut self, ui: &mut egui::Ui, root: Option<u64>) {
        let call = self.call(root);
        if let Some(change) = call.review.get()
            && let Some(approval) = call.approval.get()
            && let Some(Event::Decide(value)) =
                change.card(ui, Some(approval), super::RequestStatus::Pending, None)
        {
            let _ = approval.decision.set(value);
        }
        self.finish(ui);
    }
}

#[cfg(feature = "storybook")]
pub(in crate::ui) fn linked_example(
    ui: &mut egui::Ui,
    sample: &mut Sample,
    editor: &mut Option<InlineDraft>,
) {
    let mut notes = super::ChatAndNoteState::default();
    notes.tool_tabs.create();
    let question = "Propose a comment about the fallback.";
    let id = notes.submit(
        None,
        super::ComposerDraft {
            text: question.into(),
            ..super::ComposerDraft::default()
        },
    );
    let Some(turn) = notes.turn(id) else { return };
    let mut draft = InlineDraft::from_lines("cache.rs", 43, 43, crate::diff::SourceSide::After);
    draft.delivery = Delivery::Ready;
    let anchor = Anchor::capture(&draft, &[]);
    sample.call(None);
    turn.activity = Some(Arc::clone(&sample.activity));
    turn.status = super::RequestStatus::Pending;
    ui.columns(2, |cols| {
        cols[0].monospace("43  let file = File::open(path)?;");
        AnnotationKind::Ai.frame(&cols[0]).show(&mut cols[0], |ui| {
            AnnotationKind::Ai.heading(ui, question);
            let state = crate::ui::inline_annotations::InlineAnnotationUi {
                threads: &mut crate::ui::inline_annotations::Threads::default(),
                mapped: None,
                avatar: &|_| None,
                comments: &[],
                draft: editor,
                edit_id: &mut None,
                draft_scroll: &mut false,
                draft_focus: &mut false,
            };
            if let Some(draft) = show(ui, turn, Some((&anchor, &state))) {
                *editor = Some(draft);
            }
        });
        cols[1].strong("AI chat");
        super::widgets::ChatAnnotation {
            question,
            source: "cache.rs:43",
            collapsible: false,
        }
        .show(&mut cols[1], |ui, _| {
            show(ui, turn, None);
        });
    });
    if let Some(draft) = editor {
        use crate::ui::inline_annotations::{Posting, RangeStatus, composer};
        if composer(
            ui,
            draft,
            &mut false,
            &mut None,
            RangeStatus::Inline,
            Posting::PendingOrImmediate,
            &[],
        )
        .is_some()
        {
            *editor = None;
        }
    }
    if sample.finish(ui) {
        *editor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reviewable_ai::provider::{Access, tools::Host};

    fn host(permission: Permission, comments: &[ReviewComment]) -> Actions {
        let mut draft = InlineDraft::from_lines("main.rs", 3, 4, crate::diff::SourceSide::After);
        if !comments.is_empty() {
            draft.delivery = crate::shell::Delivery::Ready;
        }
        Actions {
            reviews: Some(Scope::capture(
                12,
                Anchor::capture(&draft, comments),
                std::iter::empty(),
            )),
            access: Some(Access {
                reviews: permission,
                ..Access::default()
            }),
            ..Actions::default()
        }
    }

    fn invoke(host: &mut Actions, name: &str, args: &Value) -> Result<String> {
        match host.invoke(name, args, &AtomicBool::new(false))? {
            Outcome::Evidence(text) => Ok(text),
            _ => Err("Expected tool evidence"),
        }
    }

    #[test]
    fn off_blocks_forged_calls_and_legacy_settings_ask() {
        let access: Access =
            serde_json::from_value(json!({"files":"Allow","web":"Allow"})).unwrap();
        assert_eq!(access.reviews, Permission::Ask);
        let mut h = host(Permission::Off, &[]);
        assert!(
            !json!(h.definitions())
                .to_string()
                .contains("review_proposal")
        );
        assert!(
            invoke(
                &mut h,
                "propose_review_comment",
                &json!({"body":"x","reply_to":""})
            )
            .is_err()
        );
        assert!(invoke(&mut h, "list_review_proposals", &json!({})).is_err());
    }

    #[test]
    fn reply_survives_reordering_but_cannot_be_retargeted_or_resurrected() {
        let mut root = crate::ui::fixtures::note("main.rs", 4, 5, "Question");
        root.database_id = Some(81);
        root.submitted = true;
        let mut h = host(Permission::Allow, std::slice::from_ref(&root));
        assert!(
            invoke(
                &mut h,
                "propose_review_comment",
                &json!({"body":"x","reply_to":"91"})
            )
            .is_err()
        );
        invoke(
            &mut h,
            "propose_review_comment",
            &json!({"body":"Yes","reply_to":"here"}),
        )
        .unwrap();
        let list: Value =
            serde_json::from_str(&invoke(&mut h, "list_review_proposals", &json!({})).unwrap())
                .unwrap();
        assert_eq!(list[0]["reply_to"], "81");
        let id = &list[0]["id"];
        invoke(
            &mut h,
            "update_review_proposal",
            &json!({"id":id,"body":"Yes, thanks!"}),
        )
        .unwrap();
        let scope = h.reviews.as_ref().unwrap();
        let current = Arc::clone(&scope.items[0]);
        let mut other = root.clone();
        other.database_id = Some(91);
        assert!(
            scope
                .anchor
                .draft(&current, std::slice::from_ref(&other))
                .is_none()
        );
        let draft = scope.anchor.draft(&current, &[other, root]).unwrap();
        assert_eq!(draft.root_comment_index, Some(1));
        assert_eq!(draft.body, "Yes, thanks!");
        invoke(&mut h, "delete_review_proposal", &json!({"id":id})).unwrap();
        assert_eq!(
            invoke(&mut h, "list_review_proposals", &json!({})).unwrap(),
            "[]"
        );
        assert!(!current.active());
        assert!(
            invoke(
                &mut h,
                "update_review_proposal",
                &json!({"id":id,"body":"stale"})
            )
            .is_err()
        );
    }

    fn editor_frame(ctx: &egui::Context, events: Vec<egui::Event>) {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 640.),
                )),
                predicted_dt: 2.0,
                events,
                ..Default::default()
            },
            |ui| {
                super::super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
            },
        )
        .drop_without_applying_deltas();
    }

    fn shortcut(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }
    }

    fn replace_text(ctx: &egui::Context, text: &str) {
        editor_frame(
            ctx,
            vec![shortcut(egui::Key::A), egui::Event::Paste(text.into())],
        );
    }

    #[test]
    fn rejected_update_preserves_the_user_edit_approved_in_chat() {
        let mut draft = InlineDraft::from_lines("main.rs", 3, 4, crate::diff::SourceSide::Before);
        draft.delivery = Delivery::Ready;
        let mut host = Actions {
            reviews: Some(Scope::capture(
                1,
                Anchor::capture(&draft, &[]),
                std::iter::empty(),
            )),
            access: Some(Access::default()),
            ..Actions::default()
        };
        let activity = Arc::clone(&host.activity);
        let ctx = egui::Context::default();
        kit::install_fonts(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let key = super::super::with(&ctx, |s| {
            let key = s.chat_and_notes.note(super::super::Location {
                document: super::super::tests::document(),
                lines: Some(super::super::Range {
                    source_side: Some(draft.source_side),
                    start: 3,
                    end: 4,
                }),
            });
            s.chat_and_notes.notes[0].review = Some(Anchor::capture(&draft, &[]));
            let id = s.chat_and_notes.submit(
                Some(key),
                super::super::ComposerDraft {
                    text: "Propose a comment".into(),
                    ..Default::default()
                },
            );
            s.chat_and_notes.turn(id).unwrap().activity = Some(Arc::clone(&activity));
            key
        });
        let worker = std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            host.invoke(
                "propose_review_comment",
                &json!({"body":"Original","reply_to":""}),
                &cancel,
            )
            .unwrap();
            let id = host.reviews.as_ref().unwrap().items[0].id.clone();
            host.invoke(
                "update_review_proposal",
                &json!({"body":"Edited","id":id}),
                &cancel,
            )
            .unwrap();
            host
        });
        for (index, decision) in [true, false].into_iter().enumerate() {
            let start = std::time::Instant::now();
            loop {
                if let Some(call) = activity[index].get()
                    && let Some(a) = call.approval.get()
                {
                    assert!(call.review.get().unwrap().applied.get().is_none());
                    if decision {
                        super::super::tests::click(&ctx, "Original");
                        replace_text(&ctx, "Discard this");
                        editor_frame(&ctx, vec![]);
                        super::super::tests::click(&ctx, "Cancel edit");
                        assert!(a.decision.get().is_none());
                        super::super::tests::click(&ctx, "Original");
                        editor_frame(&ctx, vec![shortcut(egui::Key::Z)]);
                        {
                            let edit = call.review.get().unwrap().edit.lock().unwrap();
                            assert_eq!(edit.as_ref().unwrap().text, "Original");
                        }
                        replace_text(&ctx, "Reviewer wording\nSecond line");
                        assert!(a.decision.get().is_none());
                        let press = |key| {
                            editor_frame(
                                &ctx,
                                vec![egui::Event::Key {
                                    key,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers::NONE,
                                }],
                            );
                        };
                        press(egui::Key::Tab);
                        editor_frame(&ctx, vec![]);
                        {
                            let edit = call.review.get().unwrap().edit.lock().unwrap();
                            assert_eq!(
                                edit.as_ref().unwrap().text,
                                "Reviewer wording\nSecond line"
                            );
                        }
                        press(egui::Key::Enter);
                    } else {
                        assert_eq!(
                            call.review.get().unwrap().previous.as_deref(),
                            Some("Reviewer wording\nSecond line")
                        );
                        super::super::tests::click(&ctx, "Edited");
                        replace_text(&ctx, "Reject this change");
                        let glyph = kit::phosphor_icon("x").unwrap().0;
                        super::super::tests::click(&ctx, &format!("{glyph}Reject"));
                    }
                    assert_eq!(a.decision.get(), Some(&decision));
                    break;
                }
                assert!(start.elapsed().as_secs() < 5);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let scope = worker.join().unwrap().reviews.unwrap();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let state = crate::ui::inline_annotations::InlineAnnotationUi {
                threads: &mut crate::ui::inline_annotations::Threads::default(),
                mapped: None,
                avatar: &|_| None,
                comments: &[],
                draft: &mut None,
                edit_id: &mut None,
                draft_scroll: &mut false,
                draft_focus: &mut false,
            };
            super::super::inline(ui, key, &state);
        });
        output.textures_delta.clear();
        for label in ["Open review draft", "Rejected"] {
            assert!(
                output.shapes.iter().any(
                    |shape| matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()==label)
                ),
                "missing {label} inline"
            );
        }
        let opened = scope.anchor.draft(&scope.items[0], &[]).unwrap();
        assert_eq!(opened.body, "Reviewer wording\nSecond line");
        assert_eq!(opened.source_side, crate::diff::SourceSide::Before);
        assert_eq!(opened.delivery, Delivery::Ready);
    }

    #[test]
    fn local_comment_does_not_offer_an_invisible_editor() {
        let mut h = host(Permission::Allow, &[]);
        invoke(
            &mut h,
            "propose_review_comment",
            &json!({"body":"Local","reply_to":""}),
        )
        .unwrap();
        assert_copy_only(
            &h,
            &[],
            &mut crate::ui::inline_annotations::Threads::default(),
        );
    }

    #[test]
    fn proposed_reply_cannot_displace_a_paused_reply() {
        let mut root = crate::ui::fixtures::note("main.rs", 3, 4, "Question");
        root.database_id = Some(34);
        root.github_thread_id = "thread".into();
        root.submitted = true;
        let comments = [root];
        let mut h = host(Permission::Allow, &comments);
        invoke(
            &mut h,
            "propose_review_comment",
            &json!({"body":"Answer","reply_to":"here"}),
        )
        .unwrap();
        let mut threads = crate::ui::inline_annotations::Threads::default();
        threads.pause_fixture(&comments[0], "User wording");
        assert_copy_only(&h, &comments, &mut threads);
    }

    fn assert_copy_only(
        h: &Actions,
        comments: &[ReviewComment],
        threads: &mut crate::ui::inline_annotations::Threads,
    ) {
        let mut notes = super::super::ChatAndNoteState::default();
        let id = notes.submit(None, super::super::ComposerDraft::default());
        let turn = notes.turn(id).unwrap();
        turn.activity = Some(Arc::clone(&h.activity));
        let ctx = egui::Context::default();
        kit::install_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let state = crate::ui::inline_annotations::InlineAnnotationUi {
                threads,
                mapped: None,
                avatar: &|_| None,
                comments,
                draft: &mut None,
                edit_id: &mut None,
                draft_focus: &mut false,
                draft_scroll: &mut false,
            };
            show(
                ui,
                turn,
                Some((&h.reviews.as_ref().unwrap().anchor, &state)),
            );
        });
        out.textures_delta.clear();
        let labels: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(!labels.contains(&"Open review draft"), "{labels:?}");
        assert!(labels.contains(&"Copy wording"), "{labels:?}");
    }

    #[test]
    fn listing_keeps_all_six_ids_in_a_bounded_result_across_turns() {
        let mut h = host(Permission::Allow, &[]);
        let mut notes = super::super::ChatAndNoteState::default();
        let key = notes.note(super::super::Location {
            document: super::super::tests::document(),
            lines: None,
        });
        notes.notes[0].review = Some(h.reviews.as_ref().unwrap().anchor.clone());
        let id = notes.submit(Some(key), super::super::ComposerDraft::default());
        let turn = notes.turn(id).unwrap();
        turn.model = 7;
        turn.activity = Some(Arc::clone(&h.activity));
        for i in 0..6 {
            let text = format!("{i}{}", "🦀".repeat(1023));
            invoke(
                &mut h,
                "propose_review_comment",
                &json!({"body":text,"reply_to":""}),
            )
            .unwrap();
        }
        let mut next = host(Permission::Allow, &[]);
        next.reviews = notes.review_scope(0, key, id + 1, 8);
        assert_eq!(
            invoke(&mut next, "list_review_proposals", &json!({})).unwrap(),
            "[]"
        );
        next.reviews = notes.review_scope(0, key, id + 1, 7);
        let result = invoke(&mut next, "list_review_proposals", &json!({})).unwrap();
        assert!(result.len() <= 4096, "list used {} bytes", result.len());
        let items: Vec<Value> = serde_json::from_str(&result).unwrap();
        assert_eq!(items.len(), 6);
        for (item, change) in items.iter().zip(&h.reviews.unwrap().items) {
            assert_eq!(item["id"], change.id);
            assert_eq!(item["truncated"], true);
        }
    }
}
