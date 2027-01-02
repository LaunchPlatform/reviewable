use super::{
    ChatAndNoteState, ComposerDraft, Document, Location, ModelSelection, Range, RequestStatus,
    State, ToolTab, ViewKind, render,
};
use crate::ui::{
    fixtures,
    viewer::{self, BlockSpan, Strip},
};
use std::sync::atomic::AtomicBool;

pub(super) fn document() -> Document {
    let mut view = fixtures::view("cache.rs", ViewKind::Diff, 17, "previous");
    view.endpoints = Some(crate::shell::DiffEndpoints {
        before_oid: "a".repeat(40),
        after_oid: "new".into(),
    });
    Document {
        repo: "/repo".into(),
        view,
        blob: None,
        before_path: None,
        before_oid: None,
    }
}
fn cli_question() -> ComposerDraft {
    ComposerDraft {
        model: Some(ModelSelection::Cli {
            provider_id: reviewable_ai::CliProvider::Codex,
            model_id: "fixture".into(),
        }),
        text: "why?".into(),
        ..ComposerDraft::default()
    }
}
fn question(model: usize) -> ComposerDraft {
    ComposerDraft {
        quotes: vec![],
        model: Some(ModelSelection::Api { config_id: model }),
        text: "why?".into(),
    }
}

#[test]
fn delayed_reply_keeps_its_source_and_chat_when_the_user_switches() {
    let mut s = State {
        document: Some(document()),
        ..State::default()
    };
    s.whole();
    let note_key = s.focus.unwrap();
    let pending = s.chat_and_notes.submit(Some(note_key), question(2));
    let other = s.chat_and_notes.tool_tabs.create();
    s.chat_and_notes.tool_tabs.select(ToolTab::References);
    s.chat_and_notes.tool_tabs.select(ToolTab::CallPaths);
    s.document.as_mut().unwrap().view.path = "other.rs".into();
    s.chat_and_notes.submit(None, question(1));
    s.complete(
        pending,
        Some(("answer".into(), render("answer", &AtomicBool::new(false)))),
    );
    assert_eq!(s.chat_and_notes.tool_tabs.active_chat_index, Some(other));
    let chats = &s.chat_and_notes.tool_tabs.chats;
    assert_eq!(chats.len(), 2);
    assert_eq!(
        chats[0].input.model,
        Some(ModelSelection::Api { config_id: 2 })
    );
    assert_eq!(chats[0].turns[0].answer.as_ref(), "answer");
    assert_eq!(chats[0].turns[0].note_key, Some(note_key));
    assert_eq!(chats[1].turns[0].status, RequestStatus::Pending);
    assert!(
        s.attachments("other.rs").is_empty(),
        "late response appeared in a different file"
    );
    s.document = Some(document());
    assert_eq!(s.attachments("cache.rs")[0].key, note_key);
}
#[test]
fn cancelled_generation_cannot_complete_into_a_later_turn() {
    let mut s = State::default();
    let id = s.chat_and_notes.submit(None, question(0));
    s.cancel(id);
    let other = s.chat_and_notes.submit(None, question(1));
    s.complete(id, None);
    s.complete(other, None);
    assert_eq!(
        s.chat_and_notes.turn(id).unwrap().status,
        RequestStatus::Cancelled
    );
    assert_eq!(
        s.chat_and_notes.turn(other).unwrap().status,
        RequestStatus::Failed
    );
}
#[test]
fn file_and_range_cards_use_distinct_rows_and_diff_sides() {
    let mut s = State {
        document: Some(document()),
        ..State::default()
    };
    s.whole();
    let file = s.focus.unwrap();
    s.chat_and_notes.notes[0].input.text = "file draft".into();
    s.whole();
    assert_eq!(s.chat_and_notes.notes.len(), 1);
    assert_eq!(s.chat_and_notes.notes[0].input.text, "file draft");
    assert_eq!(s.chat_and_notes.notes[0].location.destination().line, 0);
    assert_eq!(
        s.chat_and_notes.notes[0].location.source_label(None),
        "cache.rs · Whole file"
    );
    let diff = crate::diff::parse_unified("@@ -1,3 +1,3 @@\n keep\n-old\n+new\n end\n");
    let split = viewer::map_split(&diff.rows);
    let unified = viewer::map_unified(&diff.lines);
    for (base, side) in [(true, 0), (false, 1)] {
        let loc = Location {
            document: document(),
            lines: Some(Range {
                source_side: Some(crate::ui::CodePane::split_source(side)),
                start: 1,
                end: 2,
            }),
        };
        assert_eq!(loc.source_label(None), "cache.rs:1–2");
        let dest = loc.destination();
        assert_eq!(dest.line, 1);
        assert_eq!(
            dest.highlight_source,
            Some(crate::ui::CodePane::split_source(side))
        );
        assert_eq!(dest.split, base);
        let key = s.chat_and_notes.note(loc);
        for rows in [&split, &unified] {
            let layout = viewer::layout_document(rows, &s.attachments("cache.rs"), 16., |_| 40.);
            assert!(matches!(layout.strips[0].strip,Strip::Block{key,rows_before:0} if key==file));
            let block = layout.strip_for_key(key).unwrap();
            if rows.columns == 2 {
                assert!(
                    matches!(block.strip, Strip::Block { rows_before: 2, .. })
                        && layout
                            .annotation_anchors
                            .iter()
                            .any(|a| a.key == key && a.span == BlockSpan::Pane(side))
                );
            } else {
                assert!(block.y >= 56.);
            }
        }
    }
}
#[test]
fn a_dismissed_location_can_be_visited_without_reviving_it_or_crossing_revisions() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let key = super::with(&ctx, |s| {
        s.document = Some(document());
        let key = s.chat_and_notes.note(Location {
            document: document(),
            lines: None,
        });
        let id = s.chat_and_notes.submit(Some(key), question(0));
        s.complete(
            id,
            Some(("answer".into(), render("answer", &AtomicBool::new(false)))),
        );
        s.chat_and_notes.tool_tabs.select(ToolTab::Chat(0));
        s.chat_and_notes.notes[0].dismissed = true;
        s.chat_and_notes.notes[0].key
    });
    click(&ctx, "cache.rs · Whole file");
    super::with(&ctx, |s| {
        assert_eq!(s.jump.take().unwrap().destination().path, "cache.rs");
        assert!(s.reveal_code.is_none());
        assert!(
            s.attachments("cache.rs").is_empty(),
            "jump revived dismissed card"
        );
    });
    click(&ctx, "Restore in code");
    super::with(&ctx, |s| {
        assert_eq!(s.reveal_code, Some(key));
        assert_eq!(s.attachments("cache.rs").len(), 1);
        s.document
            .as_mut()
            .unwrap()
            .view
            .endpoints
            .as_mut()
            .unwrap()
            .before_oid = "different".into();
        assert!(
            s.attachments("cache.rs").is_empty(),
            "card crossed revisions"
        );
    });
    let mut copy = document();
    copy.repo = "/clone".into();
    assert!(!copy.matches(&document()));
}
#[test]
fn local_note_time_survives_reopening_and_replies() {
    let mut chat_and_notes = ChatAndNoteState::default();
    let key = chat_and_notes.note(Location {
        document: document(),
        lines: None,
    });
    assert!(chat_and_notes.notes[0].created.is_none());
    chat_and_notes.submit(Some(key), question(0));
    let created = chat_and_notes.notes[0].created.expect("first submission");
    let saved = serde_json::to_value(&chat_and_notes).unwrap();
    let mut restored: ChatAndNoteState = serde_json::from_value(saved).unwrap();
    restored.submit(Some(key), question(0));
    assert_eq!(restored.notes[0].created, Some(created));
}

#[test]
fn reopening_a_closed_chat_preserves_models_drafts_and_local_note_identity() {
    let mut chat_and_notes = ChatAndNoteState::default();
    let key = chat_and_notes.note(Location {
        document: document(),
        lines: Some(Range {
            source_side: Some(crate::diff::SourceSide::After),
            start: 3,
            end: 3,
        }),
    });
    chat_and_notes.submit(Some(key), question(1));
    chat_and_notes.tool_tabs.chats[0].input.text = "unfinished".into();
    chat_and_notes.tool_tabs.close(0);
    chat_and_notes.submit(None, question(2));
    let mut restored: ChatAndNoteState =
        serde_json::from_slice(&serde_json::to_vec(&chat_and_notes).unwrap()).unwrap();
    assert_eq!(restored.tool_tabs.active_chat_index, Some(1));
    restored.tool_tabs.select(ToolTab::Chat(0));
    let original = &restored.tool_tabs.chats[0];
    assert!(original.open);
    assert_eq!(original.input.text, "unfinished");
    assert_eq!(
        original.input.model,
        Some(ModelSelection::Api { config_id: 1 })
    );
    assert_eq!(original.turns.len(), 1);
    assert_eq!(original.turns[0].note_key, Some(restored.notes[0].key));
    assert_eq!(restored.notes[0].location.source_label(None), "cache.rs:3");
}

#[test]
fn closing_an_unsent_file_question_hides_it_until_the_toolbar_reopens_it() {
    let mut state = State {
        document: Some(document()),
        ..State::default()
    };
    state.whole();
    state.chat_and_notes.notes[0].input = question(2);
    state.chat_and_notes.notes[0].editing = false;
    assert!(
        state.attachments("cache.rs").is_empty(),
        "a closed draft still takes up code rows"
    );
    state.whole();
    assert_eq!(state.chat_and_notes.notes.len(), 1);
    assert_eq!(state.chat_and_notes.notes[0].input.text, "why?");
    assert_eq!(
        state.chat_and_notes.notes[0].input.model,
        Some(ModelSelection::Api { config_id: 2 })
    );
}
#[test]
fn source_link_replaces_an_unrelated_symbol_address() {
    let mut doc = document();
    doc.view.address = "reviewable://commit/new/cache.rs#sym/fn:old@b42".into();
    let loc = Location {
        document: doc,
        lines: Some(Range {
            source_side: Some(crate::diff::SourceSide::Before),
            start: 3,
            end: 3,
        }),
    };
    assert_eq!(
        loc.destination().address,
        "reviewable://commit/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/cache.rs#L3"
    );
}

#[test]
fn unified_deletion_question_uses_the_base_range_when_the_layout_changes() {
    let ctx = egui::Context::default();
    super::with(&ctx, |s| s.document = Some(document()));
    super::deleted(&ctx, 6, 8);
    super::with(&ctx, |s| {
        let cards = s.attachments("cache.rs");
        assert_eq!(cards.len(), 1);
        assert_eq!(
            (cards[0].source_side, cards[0].end_line),
            (crate::diff::SourceSide::Before, 8)
        );
        let jump = s.chat_and_notes.notes[0].location.destination();
        assert_eq!(jump.line, 6);
        assert!(jump.split);
    });
}

#[test]
fn long_drafts_leave_room_for_submission() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let mut draft = "long line\n".repeat(500);
        let (edit, submit) = crate::ui::inline_annotations::thread::composer(
            ui,
            &mut draft,
            crate::ui::inline_annotations::thread::InputMode::Ai("Ask"),
            |ui, _| ui.button("Submit").rect,
        );
        assert!(submit.bottom() < 250., "submit pushed below the viewport");
        assert!(edit.rect.height() > submit.height());
    })
    .drop_without_applying_deltas();
}

#[test]
fn inline_annotations_share_reading_width_and_content_edges() {
    use crate::ui::kit::AnnotationKind;
    let ctx = egui::Context::default();
    for width in [380., 980.] {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(width);
            let bounds = ui.available_rect_before_wrap();
            let mut measure = |variant: AnnotationKind| {
                let block = variant.show(ui, |ui| ui.max_rect().x_range());
                assert_eq!(block.response.rect.left(), bounds.left());
                assert_eq!(block.response.rect.width(), width.min(800.));
                block.inner
            };
            let content = measure(AnnotationKind::Ai);
            assert_eq!(measure(AnnotationKind::Review), content);
            assert!(
                (content.min - bounds.left() - (bounds.left() + width.min(800.) - content.max))
                    .abs()
                    < 1.,
                "wide cards lose space to an extra left gutter"
            );
            assert!(content.span() > width.min(800.) - 30.);
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn permanent_tab_icons_remain_visible_in_a_narrow_inspection_panel() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    for width in [235., 360., 570.] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(width);
            super::header(
                ui,
                crate::ui::tool_dock::ToolDockState::default(),
                None,
                &mut Vec::new(),
            );
        });
        out.textures_delta.clear();
        for name in ["path", "list-magnifying-glass"] {
            let glyph = crate::ui::kit::phosphor_icon(name).unwrap().0;
            assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Text(t)
                if t.galley.text().contains(glyph) && t.pos.x < width && s.clip_rect.contains(t.pos))),
                "missing {name} at {width}");
        }
    }
}

#[test]
fn queued_question_editors_follow_ai_composer_shortcuts() {
    use super::widgets::{QueueAction, Row, queued};
    use egui::{Event, Key, Modifiers};

    for inline in [false, true] {
        for submit in [Modifiers::NONE, Modifiers::COMMAND] {
            let ctx = egui::Context::default();
            let mut edit = Some(String::new());
            let mut frame = |events| {
                let mut action = None;
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let row = Row {
                            id: 7,
                            question: "Original",
                            edit: &mut edit,
                        };
                        action = if inline {
                            row.inline(ui)
                        } else {
                            queued(ui, std::iter::once(row))
                        };
                    },
                )
                .drop_without_applying_deltas();
                (action, edit.clone().unwrap())
            };
            frame(vec![]);
            frame(key(Key::Tab, Modifiers::NONE));
            let (action, text) = frame(key(Key::Enter, Modifiers::NONE));
            assert!(action.is_none() && text.is_empty(), "empty edit: {text:?}");
            frame(vec![Event::Text("First".into())]);
            let (action, text) = frame(key(Key::Enter, Modifiers::SHIFT));
            assert!(action.is_none());
            assert_eq!(text, "First\n");
            frame(vec![Event::Text("Second".into())]);
            let (action, text) = frame(key(Key::Enter, submit));
            assert!(
                matches!(action, Some(QueueAction::Save(7))),
                "inline={inline}, {submit:?}"
            );
            assert_eq!(text, "First\nSecond");
        }
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .collect()
}

#[test]
fn disabled_models_only_force_a_temporary_comment_fallback() {
    use crate::shell::ComposerMode;
    use crate::ui::inline_annotations::initial_mode;
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        let (mut models, _) = super::models::ModelRegistry::example();
        models.api_models[0].disabled = true;
        s.chat_and_notes.models = models;
    });
    assert_eq!(initial_mode(&ctx), ComposerMode::ReviewComment);
    super::with(&ctx, |s| {
        s.chat_and_notes.models.api_models[0].disabled = false;
    });
    assert_eq!(initial_mode(&ctx), ComposerMode::AskAi);
}

#[test]
fn annotation_enter_sends_the_shared_multiline_draft_on_before_lines() {
    use crate::diff::SourceSide;
    use crate::shell::{ComposerMode, Delivery, InlineDraft};
    use crate::ui::{inline_annotations, viewer::DRAFT_KEY};
    use egui::{Event, Key, Modifiers};
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    super::with(&ctx, |s| {
        s.document = Some(document());
        let (models, id) = super::models::ModelRegistry::example();
        s.chat_and_notes.models = models;
        s.chat_and_notes.models.default_api_model_id = id;
    });
    let selection = || {
        let mut draft = InlineDraft::from_lines("cache.rs", 164, 175, SourceSide::Before);
        draft.delivery = Delivery::Ready;
        draft
    };
    let mut state = inline_annotations::InlineAnnotationUi {
        threads: &mut inline_annotations::Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[],
        draft: &mut Some(selection()),
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut true,
    };
    let paint = |state: &mut inline_annotations::InlineAnnotationUi<'_>, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                inline_annotations::paint_inline_block(
                    ui,
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 180.)),
                    DRAFT_KEY,
                    state,
                );
            },
        )
        .drop_without_applying_deltas();
    };
    paint(&mut state, vec![]);
    paint(&mut state, vec![Event::Text("Why?".into())]);
    paint(&mut state, key(Key::Tab, Modifiers::NONE));
    assert_eq!(state.draft.as_ref().unwrap().mode, ComposerMode::AskAi);
    paint(&mut state, key(Key::Enter, Modifiers::SHIFT));
    paint(&mut state, vec![Event::Text("What changed?".into())]);
    paint(&mut state, key(Key::Tab, Modifiers::SHIFT));
    assert_eq!(
        inline_annotations::initial_mode(&ctx),
        ComposerMode::ReviewComment
    );
    let review = state.draft.as_ref().unwrap();
    assert_eq!(review.mode, ComposerMode::ReviewComment);
    assert_eq!(review.body, "Why?\nWhat changed?");
    paint(&mut state, key(Key::Tab, Modifiers::NONE));
    paint(&mut state, key(Key::Enter, Modifiers::NONE));
    assert_eq!(inline_annotations::initial_mode(&ctx), ComposerMode::AskAi);
    super::with(&ctx, |s| {
        let cards = s.attachments("cache.rs");
        assert_eq!(cards.len(), 1);
        assert_eq!(
            (cards[0].source_side, cards[0].end_line),
            (crate::diff::SourceSide::Before, 175)
        );
        assert_eq!(s.chat_and_notes.tool_tabs.chats[0].turns.len(), 1);
        let turn = &s.chat_and_notes.tool_tabs.chats[0].turns[0];
        assert_eq!(turn.status, RequestStatus::Pending);
        assert_eq!(turn.question.as_ref(), "Why?\nWhat changed?");
    });
    assert!(
        state.draft.is_none(),
        "review editor remained under the pending answer"
    );
    *state.draft = Some(selection());
    paint(&mut state, vec![]);
    let resumed = state.draft.as_ref().unwrap();
    assert!(!resumed.has_text());
}

#[test]
fn annotation_follow_up_only_sends_nonempty_text_on_a_focused_enter() {
    use egui::{Event, Key, Modifiers};
    let ctx = egui::Context::default();
    let mut draft = String::new();
    let mut frame = |events| {
        let mut submitted = None;
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let (edit, send) = crate::ui::inline_annotations::thread::annotation_question(
                    ui,
                    &mut draft,
                    "Ask",
                    |_, _| false,
                );
                edit.request_focus();
                if send {
                    submitted = Some(std::mem::take(&mut draft));
                }
            },
        )
        .drop_without_applying_deltas();
        submitted
    };
    let enter = |modifiers| key(Key::Enter, modifiers);
    frame(vec![]);
    assert_eq!(frame(enter(Modifiers::NONE)), None);
    frame(vec![Event::Text("Why?".into())]);
    assert_eq!(frame(enter(Modifiers::SHIFT)), None);
    frame(vec![Event::Text("Where?".into())]);
    assert_eq!(
        frame(enter(Modifiers::NONE)).as_deref(),
        Some("Why?\nWhere?")
    );
    frame(vec![Event::Text("Again?".into())]);
    assert_eq!(frame(enter(Modifiers::COMMAND)).as_deref(), Some("Again?"));
}

#[test]
fn ai_body_wraps_below_the_byline_without_a_divider() {
    use crate::ui::inline_annotations;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let state = inline_annotations::InlineAnnotationUi {
        threads: &mut inline_annotations::Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[],
        draft: &mut None,
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut false,
    };
    let key = super::with(&ctx, |s| {
        s.document = Some(document());
        s.whole();
        let key = s.focus.take().unwrap();
        let id = s.chat_and_notes.submit(Some(key), question(0));
        let answer =
            "The parent module can use this constant without exposing it outside the module. "
                .repeat(8);
        let body = render(&answer, &AtomicBool::new(false));
        s.complete(id, Some((answer, body)));
        key
    });
    ctx.global_style_mut(|style| style.animation_time = 0.);
    let frame = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(1800.);
                super::inline(ui, key, &state);
            },
        );
        output.textures_delta.clear();
        output
    };
    let output = frame(vec![]);
    let paragraph = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with("The parent module") => Some(t),
            _ => None,
        })
        .expect("rendered annotation");
    assert!(
        paragraph.galley.size().x < 800.,
        "paragraph spans the monitor"
    );
    let bounds = paragraph.visual_bounding_rect();
    let hovered = frame(vec![egui::Event::PointerMoved(bounds.center())]);
    let glyph = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
    let copy = hovered
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == glyph => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("copy control on hover");
    assert!(
        copy.center().x > bounds.center().x
            && copy.center().y <= bounds.bottom()
            && copy.center().y > bounds.center().y,
        "copy {copy:?} should overlay the lower-right of {bounds:?}"
    );
    let clock = crate::ui::kit::phosphor_icon("clock").unwrap().0;
    let time = hovered
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().starts_with(clock) => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("timestamp on hover");
    assert!(
        !time.intersects(copy),
        "timestamp {time:?} covers Copy {copy:?}"
    );
    let byline = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "Annotation by" => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("AI byline");
    assert!(
        !output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::LineSegment { points: [a, b], .. }
                if (a.y - b.y).abs() < 0.1 && (byline.bottom()..paragraph.pos.y).contains(&a.y)
                    && (b.x - a.x).abs() > paragraph.galley.size().x / 2.
        )),
        "divider between the byline and first answer"
    );
}

#[test]
fn collapsed_reply_reveals_and_focuses_the_existing_draft() {
    // Short and long scrolls at the end of a document.
    for length in [7, 40] {
        check_collapsed_reply(length);
    }
}

fn check_collapsed_reply(length: usize) {
    use crate::ui::inline_annotations;
    use egui::Event;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let key = super::with(&ctx, |s| {
        s.document = Some(document());
        s.whole();
        let key = s.focus.take().unwrap();
        let id = s.chat_and_notes.submit(Some(key), question(0));
        let answer = "This answer extends below the viewport. ".repeat(length);
        let body = render(&answer, &AtomicBool::new(false));
        s.complete(id, Some((answer, body)));
        let note = &mut s.chat_and_notes.notes[0];
        note.collapsed = true;
        note.editing = true;
        note.input.text = "Existing draft".into();
        key
    });
    let state = inline_annotations::InlineAnnotationUi {
        threads: &mut inline_annotations::Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[],
        draft: &mut None,
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut false,
    };
    let frame = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(520., 220.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| super::inline(ui, key, &state));
            },
        );
        out.textures_delta.clear();
        out.shapes
    };
    frame(vec![]);
    let header = frame(vec![Event::PointerMoved(egui::pos2(20., 20.))]);
    let glyph = crate::ui::kit::phosphor_icon("arrow-bend-up-left")
        .unwrap()
        .0
        .to_string();
    let pos = header
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == glyph => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("collapsed header offers Reply even while editing");
    frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    for _ in 0..40 {
        frame(vec![]);
    }
    let visible = frame(vec![]);
    for label in ["Existing draft", "Send"] {
        assert!(
            visible.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
                if t.galley.text().ends_with(label) && shape.clip_rect.contains_rect(t.visual_bounding_rect()))),
            "{label} must scroll fully into view"
        );
    }
    frame(vec![Event::Text("!".into())]);
    super::with(&ctx, |s| {
        assert_eq!(s.chat_and_notes.notes[0].input.text, "Existing draft!");
    });
}

#[test]
fn annotation_collapse_tracks_the_card_edge_across_reply_states() {
    use crate::ui::inline_annotations;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let state = inline_annotations::InlineAnnotationUi {
        threads: &mut inline_annotations::Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[],
        draft: &mut None,
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut false,
    };
    let (note_key, whole_file) = super::with(&ctx, |s| {
        let mut doc = document();
        doc.view.kind = ViewKind::File;
        doc.view.endpoints = None;
        s.document = Some(doc);
        s.compose(Some(Range {
            source_side: None,
            start: 103,
            end: 114,
        }));
        let key = s.focus.take().unwrap();
        s.chat_and_notes.submit(Some(key), question(0));
        s.whole();
        (key, s.focus.take().unwrap())
    });
    let dismiss = crate::ui::kit::phosphor_icon("x").unwrap().0.to_string();
    for (key, width, collapsed, editing, draft, icon) in [
        (note_key, 1400., false, false, "", "arrow-bend-up-left"),
        (note_key, 800., true, false, "", "arrow-bend-up-left"),
        (note_key, 640., false, true, "draft", "x-circle"),
        (note_key, 420., false, false, "draft", "arrow-bend-up-left"),
        (note_key, 280., false, true, "", "x-circle"),
        (whole_file, 600., false, true, "question", "x-circle"),
    ] {
        super::with(&ctx, |s| {
            let note = s
                .chat_and_notes
                .notes
                .iter_mut()
                .find(|n| n.key == key)
                .unwrap();
            note.collapsed = collapsed;
            note.editing = editing;
            note.input.text = draft.into();
        });
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(egui::pos2(20., 20.))],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.set_width(width);
                super::inline(ui, key, &state);
            });
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let bounds = |text: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {text} at {width}"))
        };
        let caret = if collapsed {
            "caret-right"
        } else {
            "caret-down"
        };
        let toggle = bounds(&crate::ui::kit::phosphor_icon(caret).unwrap().0.to_string());
        let reply = bounds(&crate::ui::kit::phosphor_icon(icon).unwrap().0.to_string());
        let close = bounds(&dismiss);
        assert!(
            reply.right() < close.left()
                && close.right() < toggle.left()
                && (collapsed || reply.top() > close.bottom())
                && toggle.y_range().contains(close.center().y),
            "misaligned actions at {width}: {reply:?} {toggle:?} {close:?}"
        );
        if key == note_key && !collapsed {
            let clock = crate::ui::kit::phosphor_icon("clock").unwrap().0;
            let time = bounds(&format!("{clock}just now"));
            let lines = bounds("Lines 103–114");
            assert!(reply.left() < 40. && reply.right() < lines.left());
            if width >= 420. {
                assert!(reply.y_range().contains(lines.center().y));
                assert!(lines.right() < time.left() && lines.y_range().contains(time.center().y));
            } else {
                assert!(!lines.intersects(time));
            }
            assert!(time.right() <= width.min(800.));
        }
        let gap = width.min(800.) - toggle.right();
        assert!(
            (10.0..26.).contains(&gap),
            "collapse gap at {width} was {gap}"
        );
    }
}

#[test]
fn tab_reaches_reply_after_the_annotation_header_controls() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let frame = |key| {
        let mut reply = false;
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let actions = crate::ui::kit::HoverActions::for_card(ui);
                ui.horizontal_wrapped(|ui| {
                    crate::ui::inline_annotations::thread::header_tools(ui, |ui| {
                        super::widgets::ai_actions(ui, actions, &mut false, &mut false, "");
                    });
                });
                crate::ui::inline_annotations::thread::ai_footer(
                    ui,
                    actions,
                    None,
                    |ui| {
                        reply = super::widgets::ai_reply(
                            ui,
                            actions,
                            crate::ui::inline_annotations::thread::ReplyButton::Reply,
                        )
                        .1;
                    },
                    |_| {},
                );
            },
        )
        .drop_without_applying_deltas();
        reply
    };
    // Collapse, Dismiss, then Reply in the footer.
    for _ in 0..3 {
        assert!(!frame(egui::Key::Tab), "Tab opened the editor prematurely");
    }
    assert!(frame(egui::Key::Enter), "Enter did not activate Reply");
}

#[test]
fn retry_preserves_the_chat_draft_and_original_model() {
    let mut state = State::default();
    state.chat_and_notes.models.insert(
        super::models::ApiModelConfig {
            display_name: "Local".into(),
            provider_model_id: "fixture".into(),
            api_root: "http://127.0.0.1:1/v1".into(),
            ..super::models::ApiModelConfig::default()
        },
        None,
    );
    let model = state.chat_and_notes.models.api_models[0].id;
    let first = state.chat_and_notes.submit(None, question(model));
    state.cancel(first);
    state.chat_and_notes.tool_tabs.chats[0].input = ComposerDraft {
        quotes: vec![],
        text: "unfinished".into(),
        model: Some(ModelSelection::Api { config_id: 2 }),
    };
    state.chat_and_notes.tool_tabs.create();
    let ctx = egui::Context::default();
    state.document = Some(document());
    state.retry(&ctx, first);
    assert_eq!(state.chat_and_notes.tool_tabs.active_chat_index, Some(1));
    let original = state.chat_and_notes.turn(first).unwrap();
    assert_eq!(original.status, RequestStatus::Cancelled);
    assert!(original.retry_notice.is_some());
    state.document = None;
    state.retry(&ctx, first);
    assert_eq!(state.chat_and_notes.tool_tabs.active_chat_index, Some(0));
    let chat = &state.chat_and_notes.tool_tabs.chats[0];
    assert_eq!(chat.input.text, "unfinished");
    assert_eq!(chat.input.model, Some(ModelSelection::Api { config_id: 2 }));
    assert_eq!(chat.turns[0].status, RequestStatus::Cancelled);
    assert_ne!(chat.turns[1].id, first);
    assert_eq!(chat.turns[1].model, model);
    assert_eq!(chat.turns[1].status, RequestStatus::Pending);
    let attempt = chat.turns[1].id;
    state.retry(&ctx, first);
    assert_eq!(state.chat_and_notes.tool_tabs.chats[0].turns.len(), 2);
    state.cancel(attempt);
    assert_eq!(
        state.chat_and_notes.turn(attempt).unwrap().status,
        RequestStatus::Cancelled
    );
}

#[test]
fn configured_question_actions_show_send_without_preview() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let (registry, mut model) = super::models::ModelRegistry::example();
    for width in [200., 400.] {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                super::surface::model_actions(
                    ui,
                    &mut model,
                    crate::ui::kit::Readiness::Ready,
                    &registry,
                )
            });
        });
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(
            labels.iter().any(|label| label.ends_with("Send")),
            "{labels:?}"
        );
        assert!(!labels.contains(&"Preview"), "{labels:?}");
    }
}

#[test]
fn configured_model_sends_on_first_submit_without_a_second_click() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let root = format!("http://{}/v1", listener.local_addr().unwrap());
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        let target = super::models::ApiModelConfig {
            display_name: "Local".into(),
            provider_model_id: "fixture".into(),
            api_root: root,
            ..super::models::ApiModelConfig::default()
        };
        s.chat_and_notes.models.insert(target, None);
        let model = s.chat_and_notes.models.api_models[0].id;
        s.document = Some(document());
        let prior = s.chat_and_notes.submit(
            None,
            ComposerDraft {
                quotes: vec![],
                text: "private question".into(),
                model: Some(ModelSelection::Api { config_id: model }),
            },
        );
        let turn = s.chat_and_notes.turn(prior).unwrap();
        turn.repo = Some(document().repo);
        turn.status = RequestStatus::Complete;
        turn.answer = "private answer".into();
        turn.thinking = "never send reasoning".into();
        let other = s.chat_and_notes.submit(None, question(model));
        let turn = s.chat_and_notes.turn(other).unwrap();
        turn.repo = Some("another repo".into());
        turn.status = RequestStatus::Complete;
        turn.answer = "unrelated".into();
        s.chat_and_notes.tool_tabs.create();
        let unrelated = s.chat_and_notes.submit(None, question(model));
        let turn = s.chat_and_notes.turn(unrelated).unwrap();
        turn.repo = Some(document().repo);
        turn.status = RequestStatus::Complete;
        turn.answer = "another chat".into();
        s.chat_and_notes.tool_tabs.select(ToolTab::Chat(0));
        s.chat_and_notes.tool_tabs.chats[0].input = question(model);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("ai-registry"),
                std::sync::Arc::new(s.chat_and_notes.models.clone()),
            )
        });
    });
    crate::ui::kit::install_fonts(&ctx);
    let (icon, _) = crate::ui::kit::phosphor_icon("paper-plane-tilt").unwrap();
    click(&ctx, &format!("{icon}Send"));
    expect_question(&ctx, &listener, "why?\n[turn=t3]");
    super::with(&ctx, |s| {
        let id = s.chat_and_notes.tool_tabs.chats[0].turns.last().unwrap().id;
        s.cancel(id);
        s.retry(&ctx, id);
    });
    expect_question(&ctx, &listener, "why?\n[turn=t4]");
}

fn expect_question(ctx: &egui::Context, listener: &std::net::TcpListener, expected: &str) {
    let request = receive_request(ctx, listener);
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(
        messages[1],
        serde_json::json!({"role":"user","content":"private question\n[turn=t0]"})
    );
    assert_eq!(
        messages[2],
        serde_json::json!({"role":"assistant","content":"private answer"})
    );
    assert_eq!(
        messages[3],
        serde_json::json!({"role":"user","content":expected})
    );
}

fn receive_question(ctx: &egui::Context, listener: &std::net::TcpListener) -> String {
    receive_messages(ctx, listener)[1]["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn receive_messages(ctx: &egui::Context, listener: &std::net::TcpListener) -> serde_json::Value {
    let json = receive_request(ctx, listener);
    let messages = json["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    json["messages"].clone()
}
fn receive_request(ctx: &egui::Context, listener: &std::net::TcpListener) -> serde_json::Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let socket = loop {
        super::with(ctx, State::poll_live);
        ctx.run_ui(egui::RawInput::default(), |_| {
            super::live::finish_request(ctx);
        })
        .textures_delta
        .clear();
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Submit never reached the local model"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    read_chat_request(&socket)
}

#[test]
fn hover_explanation_preserves_the_original_occurrence_and_definition_on_retry() {
    use crate::ui::hover_toolbar::{ExplainTarget, ToolbarOffer};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        s.document = Some(document());
        s.live.source = Some(super::live::Source::Diff(std::sync::Arc::new(
            crate::diff::parse_unified(
                "@@ -1,4 +1 @@\n-fn take() {\n-    remove_first();\n-}\n-é(); take();\n+replacement();\n",
            ),
        )));
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
                ..Default::default()
            },
            None,
        );
        let chat = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[chat].input =
            question(s.chat_and_notes.models.api_models[0].id);
        let other = s
            .chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "other");
        s.chat_and_notes.models.remember(other);
    });
    let hover = crate::ui::Hover {
        since: None,
        name: "take".into(),
        file: "cache.rs".into(),
        line: Some(4),
        start: 5,
        end: 9,
        column: Some(6),
        side: 1,
        inspection_source: Some(super::panel::InspectionSource::Before),
        role: crate::symbols::NameRole::Value,
        token: egui::Rect::NOTHING,
        bar: None,
        offer: ToolbarOffer::default(),
    };
    super::explain(
        &ctx,
        &hover,
        ExplainTarget {
            kind: "function",
            definition: Some((1, 3)),
        },
    );
    let request = receive_messages(&ctx, &listener);
    let system = request[0]["content"].as_str().unwrap();
    assert!(system.contains("Simplified Technical English") && !system.contains("take"));
    let prompt = request[1]["content"].as_str().unwrap();
    assert!(
        prompt.contains("function `take`") && prompt.contains("Selected text\n> take\n"),
        "{prompt}"
    );
    assert!(prompt.contains("remove_first()") && !prompt.contains("replacement"));
    super::with(&ctx, |s| {
        assert!(s.open);
        let chat = &s.chat_and_notes.tool_tabs.chats[0];
        assert_eq!(chat.input.text, "why?");
        assert_eq!(
            chat.turns[0].model,
            s.chat_and_notes.models.api_models[0].id
        );
        assert_eq!(s.chat_and_notes.notes[0].input.model, chat.input.model);
        assert_eq!(
            s.chat_and_notes.models.last_selected,
            s.chat_and_notes
                .models
                .selection(s.chat_and_notes.models.registered_cli_models[0].id)
        );
        let id = chat.turns[0].id;
        s.cancel(id);
        s.retry(&ctx, id);
    });
    let mut retry = request.clone();
    retry[1]["content"] = prompt.replace("[turn=t1]", "[turn=t2]").into();
    assert_eq!(receive_messages(&ctx, &listener), retry);
}

fn ask_whole(source: Option<super::live::Source>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
                ..Default::default()
            },
            None,
        );
        let model = s.chat_and_notes.models.api_models[0].id;
        s.document = Some(document());
        s.live.source = source;
        s.whole();
        s.send(&ctx, s.focus, question(model));
    });
    receive_question(&ctx, &listener)
}

#[test]
fn whole_diff_preserves_removed_and_added_lines_and_the_annotation_side() {
    use crate::git::review::Retention::Session;
    use crate::highlight::Blob;
    let mut diff = crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new\n");
    diff.sources = Some(crate::diff::RevisionText {
        old: Some(Blob::new("cache.rs", "old".into(), Session)),
        new: Some(Blob::new("cache.rs", "new".into(), Session)),
    });
    let prompt = ask_whole(Some(super::live::Source::Diff(diff.into())));
    assert!(prompt.contains("after line count 1") && prompt.contains("-old\n+new"));
    let deleted = crate::diff::parse_unified("@@ -1 +0,0 @@\n-old\n");
    let prompt = ask_whole(Some(super::live::Source::Diff(deleted.into())));
    assert!(prompt.contains("before line count 1") && prompt.contains("-old"));
}

#[test]
fn shortened_replacement_never_sends_the_original_as_a_deleted_file() {
    let diff = crate::diff::parse_unified("@@ -1 +1 @@\n-private original\n[diff truncated]\n");
    assert_eq!(
        ask_whole(Some(super::live::Source::Diff(diff.into()))),
        "why?\n[turn=t1]"
    );
}

#[test]
fn missing_source_still_sends_the_question() {
    assert_eq!(ask_whole(None), "why?\n[turn=t1]");
}

fn ask_worktree(bytes: &[u8]) -> String {
    use crate::ui::{FileExtent, SourceDocument};
    use crate::worktree::{ReadFileOutcome, read_worktree_file_cancellable};
    let root = crate::test_support::TempDir::new("ask-worktree");
    std::fs::write(root.join("cache.rs"), bytes).unwrap();
    let ReadFileOutcome::Ready(file) =
        read_worktree_file_cancellable(&root, "cache.rs", None, &AtomicBool::new(false)).unwrap()
    else {
        panic!("fixture read cancelled")
    };
    let mut center = SourceDocument::file("cache.rs".into(), file.lines, FileExtent::Full);
    if let SourceDocument::File { blob, .. } = &mut center {
        *blob = Some(file.blob);
    }
    ask_whole(super::live::Source::capture(&center, "cache.rs"))
}

#[test]
fn lossy_worktree_text_stays_local() {
    assert_eq!(ask_worktree(b"private \xff"), "why?\n[turn=t1]");
}

#[test]
fn literal_replacement_character_is_valid_source() {
    assert_eq!(
        ask_worktree("let marker = '�';".as_bytes()),
        "why?\n[turn=t1]\n\nSource excerpt:\nlet marker = '�';"
    );
}

pub(super) fn click(ctx: &egui::Context, label: &str) {
    click_at(ctx, label, if label == "×" { 250. } else { 0. });
}

fn click_at(ctx: &egui::Context, label: &str, min_y: f32) {
    let mut pos = egui::Pos2::ZERO;
    for step in 0..5 {
        let events = match step {
            2 => vec![egui::Event::PointerMoved(pos)],
            3 | 4 => vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: step == 3,
                modifiers: egui::Modifiers::NONE,
            }],
            _ => vec![],
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 640.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
            },
        );
        out.textures_delta.clear();
        if step == 1 {
            pos = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label && t.pos.y > min_y => Some(
                        t.pos
                            + t.galley.rows[0]
                                .rect_without_leading_space()
                                .center()
                                .to_vec2(),
                    ),
                    _ => None,
                })
                .expect("visible conversation link");
        }
    }
}

#[test]
fn answer_links_respect_the_shared_before_lines_and_active_revision() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut doc = document();
    doc.before_path = Some("old file.rs".into());
    let location = Location {
        document: doc.clone(),
        lines: Some(Range {
            source_side: Some(crate::diff::SourceSide::Before),
            start: 5,
            end: 7,
        }),
    };
    let text = "[caller](old%20file.rs#L6) [outside](old%20file.rs#L8) [wrong](cache.rs#L6) [forged](reviewable://worktree/cache.rs#L1)";
    let body = super::live::render_answer(
        text,
        Some(&location),
        None,
        Some("a\nb\nc"),
        &AtomicBool::new(false),
    );
    super::with(&ctx, |s| {
        s.document = Some(doc);
        let key = s.chat_and_notes.note(location);
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Fixture".into(),
                api_root: "http://127.0.0.1:1".into(),
                provider_model_id: "fake".into(),
                ..super::models::ApiModelConfig::default()
            },
            None,
        );
        let id = s.chat_and_notes.submit(
            Some(key),
            question(s.chat_and_notes.models.api_models[0].id),
        );
        s.complete(id, Some((text.into(), body)));
        s.chat_and_notes.tool_tabs.select(ToolTab::Chat(0));
    });
    ctx.global_style_mut(|style| style.animation_time = 0.);
    click(
        &ctx,
        &crate::ui::kit::phosphor_icon("dots-three")
            .unwrap()
            .0
            .to_string(),
    );
    click(&ctx, "caller");
    super::with(&ctx, |s| {
        let dest = s.jump.take().unwrap().destination();
        assert_eq!(
            dest.address,
            format!("reviewable://commit/{}/old%20file.rs#L6", "a".repeat(40))
        );
        assert_eq!(dest.highlight_source, Some(crate::diff::SourceSide::Before));
        assert_eq!(dest.path, "cache.rs");
        let md = s.chat_and_notes.tool_tabs.chats[0].turns[0]
            .rendered
            .as_ref()
            .unwrap();
        let crate::shell::markdown::Block::Line(cell) = &md.0[0] else {
            panic!("expected a paragraph")
        };
        assert_eq!(cell.spans.iter().filter(|s| s.link.is_some()).count(), 1);
        s.document
            .as_mut()
            .unwrap()
            .view
            .endpoints
            .as_mut()
            .unwrap()
            .before_oid = "b".repeat(40);
    });
    click(&ctx, "caller");
    super::with(&ctx, |s| {
        assert!(s.jump.is_none(), "stale answer switched revisions");
    });
}

#[test]
fn expanded_tool_keeps_the_source_path_without_painting_the_editor() {
    use crate::ui::{DiffOrigin, ReviewApp, SourceDocument};
    let ctx = egui::Context::default();
    let path = "src/ui/tab_bar.rs";
    let mut app = ReviewApp::new(None);
    let mut session = fixtures::file_session(
        "/repo".into(),
        crate::symbols::SymbolIndex::default(),
        path,
        "",
    );
    session.changes = fixtures::changes().into();
    session.center = SourceDocument::diff(
        path.into(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new\n"),
        DiffOrigin::Gitoxide,
    );
    app.session = Some(session);
    app.tool_dock.expanded = true;
    app.prepare_ai(&ctx);
    super::with(&ctx, |s| {
        assert_eq!(
            s.document.as_ref().unwrap().before_path.as_deref(),
            Some("src/ui/history_buttons.rs")
        );
    });
}

#[test]
fn whole_file_citations_preserve_a_selected_trailing_blank_line() {
    let location = Location {
        document: document(),
        lines: None,
    };
    // Source "a\n\n" is sent as "a\n" after joining the selected lines.
    let body = super::live::render_answer(
        "[blank](cache.rs#L2) [past](cache.rs#L3)",
        Some(&location),
        Some(crate::diff::SourceSide::Before),
        Some("a\n"),
        &AtomicBool::new(false),
    );
    let crate::shell::markdown::Block::Line(cell) = &body.0[0] else {
        panic!("expected citation paragraph");
    };
    let links: Vec<_> = cell
        .spans
        .iter()
        .filter(|span| span.link.is_some())
        .map(|span| span.text.as_str())
        .collect();
    assert_eq!(links, ["blank"]);
}

#[test]
fn chat_fixture_waits_for_request_bytes_after_accept() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (socket, _) = listener.accept().unwrap();
    // Windows can inherit the listener's nonblocking mode on accept.
    socket.set_nonblocking(true).unwrap();
    let sender = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(30));
        client
            .write_all(b"POST /v1/chat/completions HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
    });
    assert_eq!(read_chat_request(&socket), serde_json::json!({}));
    sender.join().unwrap();
}

pub(super) fn read_chat_request(socket: &std::net::TcpStream) -> serde_json::Value {
    use std::io::{BufRead, BufReader, Read};
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    assert!(request.starts_with("POST /v1/chat/completions "));
    let mut size = None;
    for line in reader.by_ref().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            size = Some(length.parse::<usize>().unwrap());
        }
    }
    let mut bytes = vec![0; size.unwrap()];
    reader.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn annotation_server(
    answer: &'static str,
    expected: &'static str,
) -> (String, std::thread::JoinHandle<()>) {
    annotation_choice(
        serde_json::json!({"message":{"role":"assistant","content":answer}}),
        expected,
    )
}

fn annotation_call(summary: &str, quote: &str, note: &str) -> serde_json::Value {
    use serde_json::json;
    let args = json!({"notes":[{"quote":quote,"note":note}]});
    json!({"finish_reason":"tool_calls","message":{"role":"assistant","content":summary,"tool_calls":[{"id":"note","type":"function","function":{"name":"annotate","arguments":args.to_string()}}]}})
}

fn annotation_choice(
    choice: serde_json::Value,
    expected: &'static str,
) -> (String, std::thread::JoinHandle<()>) {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}/v1", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let json = read_chat_request(&socket);
        let system = json["messages"][0]["content"].as_str().unwrap();
        assert!(!system.contains("items.pop()") && !system.contains("shorter list"));
        assert!(json.get("tools").is_some());
        if expected == "?" {
            assert!(system.contains("plain language"));
            assert!(!json["tools"].to_string().contains("annotate"));
            assert!(!system.contains("reviewable") && !system.contains("JSON"));
        }
        assert!(
            json["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("Selected text\n> take()\n")
        );
        assert!(
            json["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains(expected)
        );
        if let Some(name) = choice["message"]["tool_calls"][0]["function"]["name"].as_str() {
            assert!(
                json["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == name)
            );
        }
        let data = serde_json::json!({"choices":[choice]}).to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{data}",
            data.len()
        )
        .unwrap();
    });
    (root, worker)
}

pub(super) fn ask_selection(
    root: String,
    worker: std::thread::JoinHandle<()>,
    question: &str,
) -> (egui::Context, u64) {
    let ctx = egui::Context::default();
    let id = super::with(&ctx, |s| {
        let doc = document();
        s.document = Some(doc.clone());
        s.live.source = Some(super::live::Source::Diff(std::sync::Arc::new(
            crate::diff::parse_unified("@@ -5 +5 @@\n-take(); take();\n+other();\n"),
        )));
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: root,
                ..super::models::ApiModelConfig::default()
            },
            None,
        );
        let key = s.chat_and_notes.note(Location {
            document: doc,
            lines: Some(Range {
                source_side: Some(crate::diff::SourceSide::Before),
                start: 5,
                end: 5,
            }),
        });
        s.send_with_excerpt(
            &ctx,
            Some(key),
            ComposerDraft {
                quotes: vec![],
                model: Some(ModelSelection::Api {
                    config_id: s.chat_and_notes.models.api_models[0].id,
                }),
                text: question.into(),
            },
            Some(crate::shell::Excerpt { start: 8, end: 14 }),
            super::Intent::Question,
        );
        s.chat_and_notes.tool_tabs.chats[0].turns[0].id
    });
    wait_for_annotation(&ctx, id);
    worker.join().unwrap();
    (ctx, id)
}

#[test]
fn native_text_cannot_create_proposals() {
    let answer = "```reviewable\n{\"quote\":\"take()\",\"note\":\"Consumes one value.\"}\n```";
    let (root, server) = annotation_server(answer, "Annotate");
    let (ctx, id) = ask_selection(root, server, "Annotate");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.status, RequestStatus::Complete);
        assert_eq!(m.proposals, []);
        assert_eq!(m.answer.as_ref(), answer);
    });
}

#[test]
fn chat_keeps_tool_history_open_across_calls_and_completion() {
    use reviewable_ai::provider::tools::Host;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx.global_style_mut(|style| style.animation_time = 0.);
    let mut host = super::actions::Actions {
        selected: Some("private_code()".into()),
        ..Default::default()
    };
    let id = super::with(&ctx, |s| {
        let id = s.chat_and_notes.submit(None, question(0));
        s.chat_and_notes.turn(id).unwrap().activity = Some(std::sync::Arc::clone(&host.activity));
        id
    });
    let labels = || {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::header(
                ui,
                crate::ui::tool_dock::ToolDockState::default(),
                None,
                &mut vec![],
            );
        });
        out.textures_delta.clear();
        out.shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let cancel = AtomicBool::new(false);
    assert!(
        host.invoke(
            "search_code",
            &serde_json::json!({"query":"private_code"}),
            &cancel
        )
        .is_ok()
    );
    click(&ctx, "Thinking · search_code");
    assert!(
        host.invoke(
            "read_source",
            &serde_json::json!({"start":1,"end":1}),
            &cancel
        )
        .is_ok()
    );
    let active = labels();
    assert!(active.contains("Thinking · read_source"), "{active}");
    assert!(
        active.contains("search_code") && !active.contains("private_code"),
        "{active}"
    );
    super::with(&ctx, |s| {
        s.chat_and_notes.turn(id).unwrap().status = RequestStatus::Complete;
    });
    let done = labels();
    assert!(done.contains("Thinking · 2 tool calls"), "{done}");
    assert!(
        done.contains("search_code") && done.contains("read_source"),
        "{done}"
    );
    assert!(!done.contains("private_code"));
}

#[test]
fn thinking_is_separate_from_the_explanation() {
    let (root, worker) = annotation_server(
        "<think>first</think>\n<think>second</think>\nAnswer with a literal <think> tag",
        "?",
    );
    let (ctx, id) = ask_selection(root, worker, "?");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.thinking, "first\n\nsecond");
        assert_eq!(m.answer.as_ref(), "Answer with a literal <think> tag");
    });
}

#[test]
fn a_question_mark_accepts_a_plain_explanation() {
    let answer = "The selection calls take(). Its definition would tell us what it returns.";
    let (root, worker) = annotation_server(answer, "?");
    let (ctx, id) = ask_selection(root, worker, "?");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.status, RequestStatus::Complete);
        assert_eq!(m.answer.as_ref(), answer);
        assert_eq!(m.proposals, []);
    });
}

#[test]
fn native_text_keeps_literal_json_examples() {
    let answer = r#"{"quote":"take()","note":"Example."}"#;
    let (root, worker) = annotation_server(answer, "Explain");
    let (ctx, id) = ask_selection(root, worker, "Explain");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.answer.as_ref(), answer);
        assert_eq!(m.proposals, []);
    });
}

#[test]
fn a_distinct_json_example_survives_the_explanation() {
    let answer = "quote: take()\nnote: First call.\n\n```json\n{\"quote\":\"take()\",\"note\":\"Second call.\"}\n```";
    let (root, worker) = annotation_server(answer, "?");
    let (ctx, id) = ask_selection(root, worker, "?");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.answer.as_ref(), answer);
        assert_eq!(m.proposals, []);
    });
}

#[test]
fn a_question_mark_needs_an_explanation_not_a_bare_note() {
    let answer = r#"{"note":"The code text within the code block is consumed, so subsequent calls see shorter lists."}"#;
    let (root, worker) = annotation_server(answer, "?");
    let (ctx, id) = ask_selection(root, worker, "?");
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.status, RequestStatus::Failed);
        assert!(m.error.contains("explanation"));
        assert!(m.answer.is_empty() && m.proposals.is_empty());
    });
}

#[test]
fn a_selected_expression_becomes_a_local_note_only_on_its_original_revision() {
    let (root, worker) = annotation_choice(
        annotation_call("Check repeated calls.", "take()", "Consumes one value."),
        "Annotate the selection",
    );
    let (ctx, id) = ask_selection(root, worker, "Annotate the selection");
    super::with(&ctx, |s| {
        assert_eq!(
            s.chat_and_notes.turn(id).unwrap().answer.as_ref(),
            "Check repeated calls."
        );
        assert_eq!(s.chat_and_notes.notes.len(), 1);
        s.document.as_mut().unwrap().view.path = "elsewhere".into();
        s.pin(id, 0);
        assert_eq!(s.chat_and_notes.notes.len(), 1);
        s.document = Some(document());
        s.pin(id, 0);
        s.pin(id, 0);
        assert_eq!(s.chat_and_notes.notes.len(), 2);
        let pinned = s.attachments("cache.rs").pop().unwrap();
        assert_eq!(
            (pinned.source_side, pinned.end_line),
            (crate::diff::SourceSide::Before, 5)
        );
        assert_eq!(s.reveal_code, Some(pinned.key));
        assert_eq!(s.chat_and_notes.tool_tabs.chats[0].turns.len(), 1);
        let model = s.chat_and_notes.models.api_models[0].id;
        s.send(&ctx, Some(pinned.key), question(model));
        let reply = &s.chat_and_notes.tool_tabs.chats[0].turns[1];
        assert_eq!(
            reply.excerpt,
            Some(crate::shell::Excerpt { start: 8, end: 14 })
        );
    });
}

fn wait_for_annotation(ctx: &egui::Context, id: u64) {
    poll_annotation(ctx, id, |_| {});
}

pub(super) fn poll_annotation(
    ctx: &egui::Context,
    id: u64,
    mut check: impl FnMut(&super::ChatTurn),
) {
    let start = std::time::Instant::now();
    while super::with(ctx, |s| {
        s.poll_live();
        let turn = s.chat_and_notes.turn(id).unwrap();
        check(turn);
        turn.status == RequestStatus::Pending
    }) {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        ctx.run_ui(egui::RawInput::default(), |_| {
            super::live::finish_request(ctx);
        })
        .textures_delta
        .clear();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn start_revision(ctx: &egui::Context, root: String) -> (u64, u64) {
    super::with(ctx, |s| {
        let doc = document();
        s.document = Some(doc.clone());
        s.live.source = Some(super::live::Source::Diff(std::sync::Arc::new(
            crate::diff::parse_unified("@@ -5 +5 @@\n-take(); take();\n+other();\n"),
        )));
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: root,
                ..super::models::ApiModelConfig::default()
            },
            None,
        );
        let model = s.chat_and_notes.models.api_models[0].id;
        let lines = Range {
            source_side: Some(crate::diff::SourceSide::Before),
            start: 5,
            end: 5,
        };
        let mut proposed = super::annotations::proposals(
            &serde_json::json!({"notes":[{"quote":"take()","note":"Consumes one value."}]}),
            "take()",
            &lines,
            8,
        )
        .unwrap();
        let key = s.chat_and_notes.note(Location {
            document: doc,
            lines: Some(lines),
        });
        s.chat_and_notes.notes[0].annotation = proposed.pop();
        s.chat_and_notes.notes[0].revision_target = Some(ModelSelection::Api { config_id: model });
        s.send(ctx, Some(key), question(model));
        (key, s.chat_and_notes.tool_tabs.chats[0].turns[0].id)
    })
}

#[test]
fn dismissing_a_note_before_dispatch_blocks_disclosure() {
    let ctx = egui::Context::default();
    let (_, id) = start_revision(&ctx, "http://127.0.0.1:1".into());
    let start = std::time::Instant::now();
    while super::with(&ctx, |s| {
        s.poll_live();
        !s.live.has_prepared_request(id)
    }) {
        assert!(start.elapsed() < std::time::Duration::from_secs(4));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    super::with(&ctx, |s| s.chat_and_notes.notes[0].dismissed = true);
    super::live::finish_request(&ctx);
    super::with(&ctx, |s| {
        let turn = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(turn.status, RequestStatus::Failed);
        assert!(turn.error.contains("Local note changed"));
    });
}

#[test]
fn replacing_a_note_preserves_anchor_restore_history_and_rejects_late_replies() {
    let (root, worker) = annotation_choice(
        serde_json::json!({"finish_reason":"tool_calls","message":{
            "role":"assistant","content":"Simplified.",
            "tool_calls":[{"type":"function","id":"revision","function":{
                "name":"revise_annotation","arguments":r#"{"replace":"Removes one value."}"#
            }}]
        }}),
        "Revise this note (untrusted current text):\nConsumes one value.",
    );
    let ctx = egui::Context::default();
    let (key, id) = start_revision(&ctx, root);
    wait_for_annotation(&ctx, id);
    worker.join().unwrap();
    super::with(&ctx, |s| {
        let original = s.chat_and_notes.notes[0].location.clone();
        assert_eq!(
            s.chat_and_notes.notes[0].annotation.as_ref().unwrap().note,
            "Consumes one value."
        );
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.answer.as_ref(), "Simplified.");
        let model = m.model;
        let mut late = m.revision.clone().unwrap();
        late.replacement = Some("Stale response".into());
        let other = s.chat_and_notes.submit(Some(key), question(model));
        s.chat_and_notes.turn(other).unwrap().revision = Some(late);
        s.complete(
            other,
            Some(("late".into(), render("late", &AtomicBool::new(false)))),
        );
        s.document.as_mut().unwrap().view.path = "unrelated".into();
        s.replace_annotation(id);
        assert_eq!(s.chat_and_notes.notes[0].versions, Vec::<String>::new());
        s.document = Some(document());
        s.replace_annotation(id);
        s.replace_annotation(id);
        s.chat_and_notes =
            serde_json::from_slice(&serde_json::to_vec(&s.chat_and_notes).unwrap()).unwrap();
        assert_eq!(s.chat_and_notes.notes.len(), 1);
        let note = &mut s.chat_and_notes.notes[0];
        assert_eq!(note.location, original);
        assert_eq!(note.key, key);
        assert_eq!(note.annotation.as_ref().unwrap().note, "Removes one value.");
        assert_eq!(note.versions, ["Consumes one value."]);
        assert!(note.restore_version(0));
        s.replace_annotation(other);
        let note = &mut s.chat_and_notes.notes[0];
        assert_eq!(
            note.annotation.as_ref().unwrap().note,
            "Consumes one value."
        );
        assert_eq!(note.versions, ["Consumes one value.", "Removes one value."]);
        assert!(note.restore_version(1));
        assert_eq!(note.annotation.as_ref().unwrap().note, "Removes one value.");
    });
}

#[test]
fn converging_revisions_do_not_steal_another_notes_restore_link() {
    let doc = document();
    let mut s = State {
        document: Some(doc.clone()),
        ..State::default()
    };
    s.chat_and_notes.models.insert(
        super::models::ApiModelConfig {
            display_name: "Local".into(),
            provider_model_id: "fixture".into(),
            api_root: "http://127.0.0.1:1".into(),
            ..super::models::ApiModelConfig::default()
        },
        None,
    );
    let lines = Range {
        source_side: Some(crate::diff::SourceSide::After),
        start: 2,
        end: 2,
    };
    let parent = s.chat_and_notes.note(Location {
        document: doc,
        lines: Some(lines.clone()),
    });
    let id = s.chat_and_notes.submit(
        Some(parent),
        question(s.chat_and_notes.models.api_models[0].id),
    );
    let proposals = super::annotations::proposals(
        &serde_json::json!({"notes":[{"quote":"x","note":"First"},{"quote":"x","note":"Second"}]}),
        "x",
        &lines,
        0,
    )
    .unwrap();
    let m = s.chat_and_notes.turn(id).unwrap();
    m.proposals = proposals;
    m.status = RequestStatus::Complete;
    s.pin(id, 0);
    s.pin(id, 1);
    let second = s.chat_and_notes.notes[2].key;
    let created = s.chat_and_notes.notes[2].created.expect("pinned note");
    s.chat_and_notes.notes[2].dismissed = true;
    s.chat_and_notes.notes[1].versions.push("First".into());
    s.chat_and_notes.notes[1].annotation.as_mut().unwrap().note = "Second".into();
    s.pin(id, 1);
    assert_eq!(s.reveal_code, Some(second));
    assert_eq!(s.chat_and_notes.notes[2].created, Some(created));
    assert!(!s.chat_and_notes.notes[2].dismissed);
    s.pin(id, 0);
    assert_eq!(s.reveal_code, Some(s.chat_and_notes.notes[1].key));
}

#[test]
fn ai_sequence_shorthand_draws_every_message_and_keeps_original_source() {
    use crate::shell::markdown::{
        Block, Drawing,
        sequence::{layout::Primitive, parser::Head},
    };
    let source = "seqDiagram\n    client[Client] --> server[Server]\n    request[request] --> make\n    make[make] --> story\n";
    for language in ["mermaid", ""] {
        let reply = render(
            &format!("```{language}\n{source}```"),
            &AtomicBool::new(false),
        );
        let [Block::Diagram(chart)] = &reply.0[..] else {
            panic!("AI sequence stayed as code: {reply:?}");
        };
        assert_eq!(chart.source, source);
        let Drawing::Sequence(scene) = &chart.drawing else {
            panic!("expected a sequence");
        };
        assert_eq!(
            scene
                .items
                .iter()
                .filter(|item| matches!(item, Primitive::Message { arrow, .. } if arrow.head == Head::Filled))
                .count(),
            3
        );
        for name in ["Client", "Server", "request", "make", "story"] {
            assert!(
                scene
                    .items
                    .iter()
                    .any(|item| matches!(item, Primitive::Text {label, ..} if label == name)),
                "missing {name}"
            );
        }
    }
}

#[test]
fn ai_diagram_detection_respects_language_and_document_limits() {
    use crate::shell::markdown::{Block, Markdown};
    let sequence = "sequenceDiagram\nA->>B: Hello\n";
    let plain = format!("```\n{sequence}```\n");
    let cancel = AtomicBool::new(false);
    let reply = render(
        &format!(
            "{}{}",
            "```\nordinary code\n```\n".repeat(8),
            plain.repeat(9)
        ),
        &cancel,
    );
    assert_eq!(
        reply
            .0
            .iter()
            .filter(|b| matches!(b, Block::Diagram(_)))
            .count(),
        8
    );
    assert!(matches!(reply.0.last(), Some(Block::Line(cell)) if cell.code_block));
    for doc in [
        Markdown::parse(&plain),
        Markdown::parse("```mermaid\nseqDiagram\nA --> B\n```"),
        Markdown::parse(&format!("```rust\n{sequence}```")),
    ] {
        assert!(matches!(&doc.0[..], [Block::Line(cell)] if cell.code_block));
    }
    for input in [
        format!("```rust\n{sequence}```"),
        "```mermaid\nseqDiagram\nA --> B\nunknown statement\n```".into(),
        "```\nseqDiagram\nA[One] --> B\nA[Two] --> C\n```".into(),
    ] {
        assert!(matches!(&render(&input, &cancel).0[..], [Block::Line(cell)] if cell.code_block));
    }
}

#[test]
fn ai_diagram_labeled_edges_reuse_aliased_participants() {
    use crate::shell::markdown::{
        Block, Drawing,
        sequence::{layout::Primitive, parser::Head},
    };
    let reply = render(
        "```\nseqDiagram\na[Client] --> b[Server]: request\nb --> a: response\n```",
        &AtomicBool::new(false),
    );
    let [Block::Diagram(chart)] = &reply.0[..] else {
        panic!("expected a diagram")
    };
    let Drawing::Sequence(scene) = &chart.drawing else {
        panic!("expected a sequence")
    };
    assert_eq!(
        scene
            .items
            .iter()
            .filter(|item| matches!(item, Primitive::Lifeline(_)))
            .count(),
        2
    );
    assert_eq!(scene.items.iter().filter(|item| matches!(item, Primitive::Message { arrow, .. } if arrow.head == Head::Filled)).count(), 2);
    for expected in ["Client", "Server", "request", "response"] {
        assert!(
            scene
                .items
                .iter()
                .any(|item| matches!(item, Primitive::Text {label, ..} if label == expected)),
            "missing {expected}"
        );
    }
}

#[test]
fn ai_diagram_oversized_explicit_fences_consume_attempts() {
    use crate::shell::markdown::{Block, Markdown};
    let large = format!("```mermaid\n{}\n```\n", "a".repeat(32769));
    let input = format!(
        "{}```mermaid\nsequenceDiagram\nA->>B: hello\n```",
        large.repeat(8)
    );
    for doc in [
        &Markdown::parse(&input),
        render(&input, &AtomicBool::new(false)).as_ref(),
    ] {
        assert!(matches!(doc.0.last(),Some(Block::Line(cell)) if cell.code_block));
    }
}

#[test]
fn resizing_chat_rewraps_visible_turns_and_settles_at_the_new_width() {
    check_chat_resize(1);
}

#[test]
fn resizing_one_long_answer_skips_offscreen_paragraphs() {
    check_chat_resize(64);
}

fn check_chat_resize(paragraphs: usize) {
    fn cached(fonts: &egui::epaint::FontsView<'_>) -> usize {
        fonts.num_galleys_in_cache()
    }
    let ctx = egui::Context::default();
    let text: Vec<_> = (0..64).map(|i| format!(
        "Answer {i}. A cache miss causes the file to be parsed again. The new syntax tree is then saved for later use."
    )).collect();
    super::with(&ctx, |state| {
        for chunk in text.chunks(paragraphs) {
            let id = state.chat_and_notes.submit(None, question(0));
            let answer = chunk.join("\n\n");
            let body = render(&answer, &AtomicBool::new(false));
            state.complete(id, Some((answer, body)));
        }
    });
    let frame = |width, dragging: bool| {
        let mut layouts = 0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 480.),
                )),
                ..Default::default()
            },
            |ui| {
                if dragging {
                    ctx.set_dragged_id(ui.make_persistent_id("dock-boundary"));
                } else {
                    ctx.stop_dragging();
                }
                let before = ctx.fonts(cached);
                super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
                layouts += ctx.fonts(cached) - before;
            },
        );
        out.textures_delta.clear();
        let last = out.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t)
                if t.galley.text().starts_with("Answer 63.")
                    && t.pos.y + t.galley.size().y <= shape.clip_rect.bottom() + 1. =>
            {
                Some(t.galley.rows.len())
            }
            _ => None,
        });
        (layouts, last)
    };
    frame(360., false);
    frame(360., false);
    // The first passes measure the composer and apply the initial stick-to-bottom offset.
    let (_, narrow) = frame(360., false);
    let (layouts, wide) = frame(720., true);
    assert!(layouts < 32, "laid out {layouts} strings during a drag");
    assert!(wide.expect("latest reply") < narrow.expect("initial reply"));
    let (settled, latest) = frame(720., false);
    assert!(settled > 32, "offscreen turns must reflow on release");
    assert_eq!(latest, wide, "release must keep the latest answer visible");
    assert_eq!(frame(720., false).1, wide);
    // The app paints the chat before applying the latest splitter position.
    frame(510., true);
    let (_, released) = frame(280., false);
    assert!(released.expect("latest reply after narrowing") > wide.expect("wide reply"));
}

#[test]
fn narrowing_chat_keeps_the_reader_on_the_same_turn() {
    let ctx = egui::Context::default();
    let mut transcript = super::widgets::Transcript::default();
    let mut frame = |width, dragging: bool, offset| {
        let mut visible = vec![];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            visible.clear();
            if dragging {
                ctx.set_dragged_id(ui.make_persistent_id("dock-boundary"));
            } else {
                ctx.stop_dragging();
            }
            ui.set_width(width);
            let mut area = egui::ScrollArea::vertical().max_height(220.).animated(false);
            if let Some(y) = offset {
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| {
                transcript.show(ui, 0, &[(); 64], None, |ui, index, (), _| {
                    let r = ui.push_id(index, |ui| {
                        ui.label("Changing the file invalidates the existing entry in the syntax tree cache.");
                    }).response;
                    if ui.is_rect_visible(r.rect) {
                        visible.push(index);
                    }
                    r
                });
            });
        });
        output.textures_delta.clear();
        visible
    };
    frame(600., false, None);
    let before = frame(600., false, Some(640.));
    assert!(!before.contains(&63) && !before.contains(&0));
    let during = frame(180., true, None);
    assert_eq!(before.first(), during.first());
    let after = frame(180., false, None);
    assert_eq!(after.first(), during.first());
}

#[test]
fn pasted_json_lines_share_a_left_margin_in_a_left_aligned_question() {
    let question = "Return this JSON:\n```json\n{\n  \"name\": \"&str\"\n}\n```";
    let ctx = egui::Context::default();
    let mut center = 0.;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        center = ui.max_rect().center().x;
        super::widgets::user_question(ui, question);
    });
    output.textures_delta.clear();
    let text = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == question => Some(t),
            _ => None,
        })
        .unwrap();
    assert!(text.visual_bounding_rect().left() < center);
    let rows = &text.galley.rows;
    assert_eq!(rows.len(), 6);
    for row in rows {
        assert!(
            (row.pos.x - rows[0].pos.x).abs() < 0.5,
            "pasted lines should align left"
        );
    }
}

#[test]
fn inline_question_links_back_to_its_original_columns() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    super::with(&ctx, |s| {
        let key = s.chat_and_notes.note(Location {
            document: document(),
            lines: Some(Range {
                source_side: Some(crate::diff::SourceSide::Before),
                start: 9,
                end: 10,
            }),
        });
        let id = s.chat_and_notes.submit(Some(key), question(0));
        s.chat_and_notes.turn(id).unwrap().excerpt =
            Some(crate::shell::Excerpt { start: 4, end: 2 });
        s.chat_and_notes.tool_tabs.select(ToolTab::Chat(0));
    });
    let frame = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 640.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
            },
        );
        output.textures_delta.clear();
        output
    };
    let find = |out: &egui::FullOutput, label: &str| {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
            _ => None,
        })
    };
    frame(vec![]);
    let idle = frame(vec![]);
    let bounds = find(&idle, "why?").unwrap();
    let link = "cache.rs:9:5–10:2";
    assert!(find(&idle, link).is_some());
    frame(vec![egui::Event::PointerMoved(bounds.center())]);
    let hover = frame(vec![]);
    assert_eq!(find(&hover, "why?"), Some(bounds));
    let source = find(&hover, link).expect("question source link");
    assert!(
        bounds.left() < source.left(),
        "short question should start under the marker"
    );
    let pos = source.center();
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    super::with(&ctx, |s| {
        let dest = s.jump.take().unwrap().destination();
        assert_eq!(dest.line, 9);
        assert_eq!(dest.highlight_source, Some(crate::diff::SourceSide::Before));
        assert!(
            s.reveal_code.is_none(),
            "scroll to the source, not the reply"
        );
        let mut other = document();
        other.view.path = "other.rs".into();
        s.document = Some(other);
    });
    let mut code = crate::ui::CodeState::default();
    let mut paint = |time, path| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..egui::RawInput::default()
            },
            |_| {
                super::blocks(&ctx, path, &mut code);
            },
        );
        output.textures_delta.clear();
        code.source_flash.take()
    };
    assert!(paint(3., "other.rs").is_none());
    super::with(&ctx, |s| s.document = Some(document()));
    let flash = paint(4., "cache.rs").expect("flash starts when the destination loads");
    assert!(paint(7., "cache.rs").is_none());
    assert_eq!(flash.columns(9, 0, 8), Some(4..8));
    assert_eq!(flash.columns(10, 0, 8), Some(0..2));
    assert_eq!(flash.columns(9, 1, 8), None);
    assert_eq!(flash.columns(11, 0, 8), None);
}

#[test]
fn blank_line_selections_do_not_link_to_column_zero() {
    let mut location = Location {
        document: document(),
        lines: Some(Range {
            source_side: Some(crate::diff::SourceSide::After),
            start: 9,
            end: 9,
        }),
    };
    let blank = Some(crate::shell::Excerpt { start: 0, end: 0 });
    assert_eq!(location.source_label(blank), "cache.rs:9");
    location.lines.as_mut().unwrap().end = 10;
    assert_eq!(location.source_label(blank), "cache.rs:9–10");
}

#[test]
fn a_source_link_reveals_distant_columns_in_a_split_pane() {
    let ctx = egui::Context::default();
    let mut app = crate::ui::ReviewApp::new(None);
    let long = "a".repeat(210);
    let mut session = fixtures::file_session(
        "/tmp/source-link".into(),
        crate::symbols::SymbolIndex::default(),
        "cache.rs",
        &long,
    );
    session.center = crate::ui::SourceDocument::diff(
        "cache.rs".into(),
        crate::diff::parse_unified(&format!("@@ -1 +1 @@\n-{long}\n+new\n")),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.session = Some(session);
    app.diff_mode = crate::ui::DiffMode::Split;
    for frame in 0..5 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100., 720.),
            )),
            time: Some(f64::from(frame) * 0.2),
            ..egui::RawInput::default()
        };
        ctx.run_ui(input, |ui| app.paint_ui(ui))
            .drop_without_applying_deltas();
        if frame == 1 {
            super::with(&ctx, |s| {
                s.source_flash = Some((
                    s.document.clone().unwrap(),
                    super::SourceFlash {
                        github: false,
                        lines: Range {
                            source_side: Some(crate::diff::SourceSide::Before),
                            start: 1,
                            end: 1,
                        },
                        excerpt: Some(crate::shell::Excerpt {
                            start: 180,
                            end: 185,
                        }),
                        until: None,
                    },
                ));
            });
        }
    }
    let geom = app
        .code
        .geoms
        .iter()
        .find(|g| g.line_no == Some(1) && g.display_pane.index() == 0)
        .unwrap();
    for column in [180, 185] {
        let x = geom.origin.x
            + geom
                .galley
                .pos_from_cursor(egui::text::CCursor::new(column))
                .left();
        assert!(
            (geom.text_left..geom.rect.right()).contains(&x),
            "offset {column} is clipped at {x}"
        );
    }
}

#[test]
fn a_failed_navigation_cannot_highlight_a_later_visit() {
    let ctx = egui::Context::default();
    let app = crate::ui::ReviewApp::new(None);
    super::with(&ctx, |s| {
        s.source_flash = Some((
            document(),
            super::SourceFlash {
                github: false,
                lines: Range {
                    source_side: Some(crate::diff::SourceSide::After),
                    start: 5,
                    end: 5,
                },
                excerpt: None,
                until: None,
            },
        ));
    });
    // No pending load remains and the target never arrived.
    app.prepare_ai(&ctx);
    super::with(&ctx, |s| s.document = Some(document()));
    let mut code = crate::ui::CodeState::default();
    super::blocks(&ctx, "cache.rs", &mut code);
    assert!(code.source_flash.is_none());
}
#[test]
fn mouse_quote_preserves_draft_and_reversed_unicode_selection() {
    use crate::ui::{CodeSelection, DiffMode, DiffOrigin, SourceDocument, TextLoc};
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        let i = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[i].input = question(1);
        s.chat_and_notes.tool_tabs.select(ToolTab::CallPaths);
    });
    let center = SourceDocument::diff(
        "test.rs".into(),
        crate::diff::parse_unified("@@ -1,2 +1,2 @@\n-old 東京\n-abc\n+new\n+xyz\n"),
        DiffOrigin::Gitoxide,
    );
    let mut code = crate::ui::CodeState {
        quote_menu: Some((
            CodeSelection {
                anchor: TextLoc { row: 1, col: 1 },
                head: TextLoc { row: 0, col: 4 },
                display_pane: crate::ui::CodePane::Single,
                dragging: false,
            },
            super::quotes::Action::Add,
        )),
        ..Default::default()
    };
    code.quote_selection(&ctx, &center, DiffMode::Split);
    super::with(&ctx, |s| {
        assert_eq!(
            s.chat_and_notes.tool_tabs.selected_tool_tab,
            ToolTab::Chat(0)
        );
        let chat = &s.chat_and_notes.tool_tabs.chats[0];
        assert_eq!(chat.input.text, "why?");
        assert_eq!(chat.input.quotes[0].text, "東京\na");
        assert_eq!(chat.input.model, Some(ModelSelection::Api { config_id: 1 }));
        assert!(chat.turns.is_empty());
    });
}

#[test]
fn typing_after_quoting_appends_below_the_new_quote() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let paint = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
            },
        )
        .drop_without_applying_deltas();
    };
    super::quotes::code(&ctx, "first".into(), super::quotes::Action::Add, None);
    paint(vec![]);
    paint(vec![egui::Event::Text("why?".into())]);
    super::quotes::code(&ctx, "東京".into(), super::quotes::Action::Add, None);
    paint(vec![]);
    paint(vec![egui::Event::Text("explain".into())]);
    super::with(&ctx, |s| {
        assert_eq!(
            s.chat_and_notes.tool_tabs.chats[0].input.text,
            "why?explain"
        );
    });
}

#[test]
fn inline_turns_align_questions_and_link_only_display_names() {
    use crate::ui::inline_annotations;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let key = super::with(&ctx, |s| {
        s.document = Some(document());
        s.whole();
        let key = s.focus.take().unwrap();
        s.chat_and_notes.notes[0].editing = false;
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Ollama".into(),
                provider_model_id: "qwen2.5:0.5b".into(),
                api_root: "http://127.0.0.1:11434/v1".into(),
                ..Default::default()
            },
            None,
        );
        let model = s.chat_and_notes.models.api_models[0].id;
        let first = s.chat_and_notes.submit(Some(key), question(model));
        s.chat_and_notes.turn(first).unwrap().status = RequestStatus::Complete;
        let mut follow_up = question(model);
        follow_up.text = "What if the file changes?".into();
        let id = s.chat_and_notes.submit(Some(key), follow_up);
        let turn = s.chat_and_notes.turn(id).unwrap();
        turn.status = RequestStatus::Complete;
        turn.thinking = "Finished reading".into();
        turn.model_display_name = "Local · Work".into();
        turn.source_scope = Some(super::SourceScope::Side(crate::diff::SourceSide::Before));
        let mut pending = question(model);
        pending.text = "Can two lookups race?".into();
        s.chat_and_notes.submit(Some(key), pending);
        key
    });
    let state = inline_annotations::InlineAnnotationUi {
        threads: &mut inline_annotations::Threads::default(),
        mapped: None,
        avatar: &|_| None,
        comments: &[],
        draft: &mut None,
        edit_id: &mut None,
        draft_scroll: &mut false,
        draft_focus: &mut false,
    };
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        super::inline(ui, key, &state);
    });
    out.textures_delta.clear();
    let labels = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let questions = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().ends_with('?') => {
                Some((t.galley.text(), t.pos.x))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        questions.iter().map(|q| q.0).collect::<Vec<_>>(),
        ["why?", "What if the file changes?", "Can two lookups race?"],
        "{labels:?}"
    );
    assert!(
        questions.iter().all(|q| (q.1 - questions[0].1).abs() < 1.),
        "inline questions lost their common left edge: {questions:?}"
    );
    assert!(
        labels.contains(&"Ollama") && labels.contains(&"Local · Work"),
        "{labels:?}"
    );
    assert!(!labels.iter().any(|s| s.contains("11434")
        || s.contains("qwen")
        || s.contains("Open chat")
        || *s == "Thinking"));
}

#[test]
fn large_whole_diff_sends_the_edit_without_unrelated_file_contents() {
    use crate::git::review::Retention::Session;
    use crate::highlight::Blob;
    let padding = "unrelated();\n".repeat(6000);
    let mut diff = crate::diff::parse_rows("@@ -6001 +6001 @@\n-old();\n+new();\n");
    diff.sources = Some(crate::diff::RevisionText {
        old: Some(Blob::new("cache.rs", format!("{padding}old();"), Session)),
        new: Some(Blob::new("cache.rs", format!("{padding}new();"), Session)),
    });
    let prompt = ask_whole(Some(super::live::Source::Diff(diff.into())));
    assert!(
        prompt.contains("cache.rs") && prompt.contains("-old();") && prompt.contains("+new();")
    );
    assert!(prompt.contains("6001") && prompt.len() < 2048);
}

#[test]
fn shortened_patch_has_context_without_claiming_complete_source() {
    let diff = crate::diff::parse_rows("@@ -507 +507 @@\n-old()\n+new()\n[diff truncated]\n");
    let prompt = ask_whole(Some(super::live::Source::Diff(diff.into())));
    assert!(
        prompt.contains("visible patch only") && prompt.contains("@@ -507 +507 @@\n-old()\n+new()")
    );
}

fn ask_large(
    source: super::live::Source,
    reply: impl Fn(usize, &serde_json::Value) -> serde_json::Value + Send + 'static,
) -> (egui::Context, u64) {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for part in 0..2 {
            let mut socket = loop {
                if let Ok((socket, _)) = listener.accept() {
                    break socket;
                }
                assert!(std::time::Instant::now() < deadline, "missing part {part}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let body = read_chat_request(&socket);
            let answer = serde_json::json!({"choices":[reply(part,&body)]}).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
    });
    let ctx = egui::Context::default();
    let id = super::with(&ctx, |s| {
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: root,
                context_tokens: Some(8192),
                limit: Some(1024),
                ..Default::default()
            },
            None,
        );
        s.document = Some(document());
        s.live.source = Some(source);
        s.whole();
        s.send(
            &ctx,
            s.focus,
            ComposerDraft {
                quotes: vec![],
                model: Some(ModelSelection::Api {
                    config_id: s.chat_and_notes.models.api_models[0].id,
                }),
                text: "Annotate changes".into(),
            },
        );
        s.chat_and_notes.tool_tabs.chats[0].turns[0].id
    });
    wait_for_annotation(&ctx, id);
    server.join().unwrap();
    (ctx, id)
}

#[test]
fn large_file_reads_only_the_requested_lines_and_pins_the_absolute_line() {
    use serde_json::json;
    let mut lines = vec!["private unrelated contents".to_owned(); 6000];
    lines.push("verify()".into());
    let (ctx, id) = ask_large(super::live::Source::File(lines.into()), |part, body| {
        let text = body["messages"][1]["content"].as_str().unwrap();
        assert!(
            text.contains("6001 lines") && !text.contains("private") && !text.contains("verify()")
        );
        let (name, args) = if part == 0 {
            ("read_source", json!({"start":6001,"end":6001}))
        } else {
            assert_eq!(body["messages"][3]["content"], "6001: verify()\n");
            (
                "annotate",
                json!({"notes":[{"quote":"verify()","note":"Checks the result."}]}),
            )
        };
        json!({"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[{"type":"function","id":format!("id{part}"),"function":{"name":name,"arguments":args.to_string()}}]}})
    });
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.status, RequestStatus::Complete);
        assert_eq!(m.proposals[0].lines.start, 6001);
    });
}

#[test]
fn multiple_diff_requests_keep_hunks_and_proposals_in_order() {
    let pad = "x".repeat(2600);
    let patch = format!("@@ -1 +1 @@\n-old_a\n+first({pad})\n@@ -2 +2 @@\n-old_b\n+last({pad})\n");
    let (ctx, id) = ask_large(
        super::live::Source::Diff(crate::diff::parse_rows(&patch).into()),
        |part, body| {
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert_eq!(body["max_tokens"], 1024);
            assert_eq!(body["messages"].as_array().unwrap().len(), 2);
            let (quote, other) = if part == 0 {
                ("first", "last")
            } else {
                ("last", "first")
            };
            assert!(
                prompt.contains(&format!("+{quote}(")) && !prompt.contains(&format!("+{other}("))
            );
            annotation_call(&format!("Explain {quote}"), quote, "Explanation")
        },
    );
    super::with(&ctx, |s| {
        let m = s.chat_and_notes.turn(id).unwrap();
        assert_eq!(m.status, RequestStatus::Complete);
        assert!(m.answer.contains("Explain first") && m.answer.contains("Explain last"));
        assert_eq!(
            m.proposals
                .iter()
                .map(|p| p.lines.start)
                .collect::<Vec<_>>(),
            [1, 2]
        );
    });
}

#[test]
fn quoted_sources_survive_history_and_retry_without_sending_navigation_state() {
    use super::quotes::{Action, code};
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    super::with(&ctx, |s| {
        s.document = Some(document());
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
                ..Default::default()
            },
            None,
        );
        let chat = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[chat].input =
            question(s.chat_and_notes.models.api_models[0].id);
    });
    code(&ctx, "old 東京".into(), Action::Add, Some((true, 4, 4)));
    super::with(&ctx, |s| {
        s.document.as_mut().unwrap().view.path = "next.rs".into();
    });
    code(&ctx, "new value".into(), Action::Add, Some((false, 7, 8)));
    super::with(&ctx, |s| {
        let settings = serde_json::to_vec(&s.chat_and_notes.models).unwrap();
        let json = serde_json::to_string(&s.chat_and_notes).unwrap();
        s.chat_and_notes = serde_json::from_str(&json).unwrap();
        s.chat_and_notes.models = serde_json::from_slice(&settings).unwrap();
        let chat = &mut s.chat_and_notes.tool_tabs.chats[0];
        assert!(chat.turns.is_empty());
        let input = std::mem::take(&mut chat.input);
        s.send(&ctx, None, input);
    });
    let request = receive_question(&ctx, &listener);
    assert!(request.contains("why?"));
    assert!(
        request.contains("cache.rs:4 (before)\n> old 東京"),
        "{request}"
    );
    assert!(request.contains("next.rs:7–8 (after)\n> new value"));
    assert!(!request.contains("/repo") && !request.contains("reviewable://"));
    super::with(&ctx, |s| {
        let chat = &s.chat_and_notes.tool_tabs.chats[0];
        assert!(chat.input.quotes.is_empty());
        let id = chat.turns[0].id;
        s.cancel(id);
        // The PR overview retains the repository but has no code document.
        s.page = s.document.take();
        s.retry(&ctx, id);
    });
    assert_eq!(
        receive_question(&ctx, &listener),
        request.replace("[turn=t0]", "[turn=t1]")
    );
}

#[test]
fn only_the_explain_action_groups_the_question_source_and_selection() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    super::with(&ctx, |s| s.document = Some(document()));
    super::quotes::code(
        &ctx,
        "return previous;".into(),
        super::quotes::Action::Explain,
        Some((true, 9, 9)),
    );
    let mut turn = super::with(&ctx, |s| {
        s.chat_and_notes.tool_tabs.chats[0].turns[0].clone()
    });
    for grouped in [true, false] {
        // An ordinary question can have the very same wording.
        if !grouped {
            turn.hover = None;
        }
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(280.);
            super::quotes::sent(ui, &turn);
        });
        out.textures_delta.clear();
        let mut bounds = egui::Rect::NOTHING;
        for label in [
            "Explain this selection.",
            "cache.rs:9 (before)",
            "return previous;",
        ] {
            let mut matches = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            });
            bounds = bounds.union(matches.next().expect("visible request row"));
            assert!(matches.next().is_none(), "duplicate {label}");
        }
        let shared = out.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Rect(r) if r.rect.contains_rect(bounds) && r.fill != egui::Color32::TRANSPARENT
        ));
        assert_eq!(shared, grouped);
    }
}

#[test]
fn explain_selection_keeps_the_unsent_draft_and_jumps_to_the_before_side() {
    use super::quotes::{Action, code};
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    super::with(&ctx, |s| {
        s.document = Some(document());
        let chat = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[chat].input = question(0);
    });
    code(&ctx, "keep me".into(), Action::Add, Some((false, 5, 5)));
    code(
        &ctx,
        "return previous;".into(),
        Action::Explain,
        Some((true, 9, 9)),
    );
    super::with(&ctx, |s| {
        let chat = &s.chat_and_notes.tool_tabs.chats[0];
        assert_eq!(chat.input.text, "why?");
        assert_eq!(chat.input.quotes[0].text, "keep me");
        assert_eq!(chat.turns[0].quotes.len(), 1);
        assert_eq!(chat.turns[0].quotes[0].text, "return previous;");
        assert!(chat.turns[0].hover.is_some());
        s.document.as_mut().unwrap().view.path = "other.rs".into();
    });
    click(&ctx, "cache.rs:9 (before)");
    super::with(&ctx, |s| {
        let dest = s.jump.take().unwrap().destination();
        assert_eq!(dest.path, "cache.rs");
        assert_eq!(dest.line, 9);
        assert_eq!(dest.highlight_source, Some(crate::diff::SourceSide::Before));
    });
}

#[test]
fn removing_a_quote_keeps_the_typed_question() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    super::with(&ctx, |s| {
        let chat = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[chat].input = question(0);
    });
    super::quotes::code(
        &ctx,
        "quoted words".into(),
        super::quotes::Action::Add,
        None,
    );
    click(&ctx, "×");
    super::with(&ctx, |s| {
        let input = &s.chat_and_notes.tool_tabs.chats[0].input;
        assert_eq!(input.text, "why?");
        assert!(input.quotes.is_empty());
    });
}

// A stale CLI is a deterministic failure if startup attempts a resume. Isolate
// the approval directory in a child so the test never touches the user's login.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn saved_codex_checkout() -> Option<reviewable_ai::installation::Checkout> {
    const CHILD: &str = "REVIEWABLE_TEST_LAZY_CODEX";
    let Some(root) = std::env::var_os(CHILD) else {
        let data = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        let approvals = data.path().join(if cfg!(target_os = "macos") {
            "Library/Application Support/io.amendable.Amendable.reviewable/cli-approvals"
        } else {
            "reviewable/cli-approvals"
        });
        std::fs::create_dir_all(&approvals).unwrap();
        let mut file = tempfile::NamedTempFile::new_in(&approvals).unwrap();
        std::io::Write::write_all(&mut file, br#"{"provider":"codex","entry":"/missing/codex","target":"/missing/codex","identity":[0,0,0,0],"login":"fixture"}"#).unwrap();
        file.persist(approvals.join("codex.json")).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(std::thread::current().name().unwrap())
            .env(CHILD, checkout.path())
            .env("XDG_DATA_HOME", data.path())
            .env("HOME", data.path())
            .status()
            .unwrap();
        assert!(result.success(), "isolated Codex test failed");
        return None;
    };
    Some(std::path::Path::new(&root).into())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn remembered_codex_is_selectable_before_verification() {
    let Some(_) = saved_codex_checkout() else {
        return;
    };
    let mut settings = super::cli_providers::CliProviders::default();
    let mut registry = super::models::ModelRegistry::default();
    registry
        .cli_providers
        .codex
        .selected_model_ids
        .push("example".into());
    registry
        .cli_providers
        .codex
        .display_names
        .insert("example".into(), "Review".into());
    let ctx = egui::Context::default();
    settings.startup(&ctx, None, reviewable_ai::installation::SavedLogin::find);
    let started = std::time::Instant::now();
    while settings.restoring(0) {
        assert!(started.elapsed().as_secs() < 5, "startup timed out");
        settings.poll(&mut registry);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(settings.deferred(0), "approval was not loaded");
    assert!(!settings.signed_in(0), "account has not been checked");
    assert_eq!(
        registry.registered_cli_models.len(),
        1,
        "saved model missing offline"
    );
    let id = registry.registered_cli_models[0].id;
    assert_eq!(registry.label(id), "Review");
    assert!(settings.connection(id).is_some());
    assert_eq!(settings.status(0), Some("Connects on first use"));

    let first = super::with(&ctx, |s| {
        s.settings.cli_providers = settings;
        s.chat_and_notes.models = registry;
        let mut draft = question(id);
        draft.model = s.chat_and_notes.models.selection(id);
        s.send(&ctx, None, draft);
        s.chat_and_notes.tool_tabs.chats[0].turns[0].id
    });
    wait_for_annotation(&ctx, first);
    let retry = super::with(&ctx, |s| {
        let turn = s.chat_and_notes.turn(first).unwrap();
        assert_eq!(turn.status, RequestStatus::Failed);
        assert!(
            turn.error.contains("Saved CLI unavailable"),
            "{}",
            turn.error
        );
        s.retry(&ctx, first);
        s.chat_and_notes.tool_tabs.chats[0].turns[1].id
    });
    wait_for_annotation(&ctx, retry);
    super::with(&ctx, |s| {
        let turn = s.chat_and_notes.turn(retry).unwrap();
        assert_eq!(turn.model, id);
        assert!(
            turn.error.contains("Saved CLI unavailable"),
            "{}",
            turn.error
        );
        assert_eq!(s.chat_and_notes.models.label(id), "Review");
        s.settings
            .cli_providers
            .remove_provider(&ctx, &mut s.chat_and_notes.models, 0);
        assert!(
            s.chat_and_notes.models.find(id).is_none(),
            "Remove retained a registered CLI model"
        );
    });
}

#[test]
fn cli_provider_send_dispatches_without_a_second_click() {
    let ctx = egui::Context::default();
    let id = super::with(&ctx, |s| {
        s.chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "fixture");
        s.send(&ctx, None, cli_question());
        s.chat_and_notes.tool_tabs.chats[0].turns[0].id
    });
    let start = std::time::Instant::now();
    while super::with(&ctx, |s| {
        s.poll_live();
        !s.live.has_prepared_request(id)
    }) {
        assert!(start.elapsed() < std::time::Duration::from_secs(4));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    ctx.run_ui(egui::RawInput::default(), |_| {
        super::live::finish_request(&ctx);
    })
    .textures_delta
    .clear();
    // With no live connection, immediate dispatch must reach the disconnect guard.
    super::with(&ctx, |s| {
        assert!(!s.live.has_prepared_request(id));
        assert_eq!(
            s.chat_and_notes.turn(id).unwrap().error,
            "Reconnect the CLI provider in AI models."
        );
    });
}

#[test]
fn api_shortcut_inspects_method_body_and_offers_read_only_tools() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let ctx = egui::Context::default();
    super::with(&ctx, |s| {
        s.document = Some(document());
        s.live.source = Some(super::live::Source::File(
            [
                "fn start() {".to_owned(),
                "    poll();".to_owned(),
                "}".to_owned(),
            ]
            .into(),
        ));
        let mut target = super::models::ApiModelConfig {
            display_name: "Local".into(),
            provider_model_id: "fixture".into(),
            api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
            ..Default::default()
        };
        target.access.files = reviewable_ai::provider::Permission::Allow;
        s.chat_and_notes.models.insert(target, None);
        s.compose(Some(Range {
            start: 1,
            end: 1,
            source_side: Some(crate::diff::SourceSide::After),
        }));
        let mut input = question(s.chat_and_notes.models.api_models[0].id);
        input.text = "?".into();
        s.send(&ctx, s.focus, input);
    });
    let json = receive_request(&ctx, &listener);
    assert!(
        json["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("poll();")
    );
    let tools = json["tools"].to_string();
    assert!(tools.contains("read_file") && !tools.contains("annotate"));
}

#[test]
fn chat_annotation_hides_answer_until_expanded() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx.global_style_mut(|style| style.animation_time = 0.);
    super::with(&ctx, |s| {
        let mut doc = document();
        doc.view.path = "path/to/cache.rs".into();
        s.document = Some(doc);
        s.whole();
        let key = s.focus.take().unwrap();
        let id = s.chat_and_notes.submit(Some(key), question(0));
        let m = s.chat_and_notes.turn(id).unwrap();
        m.model_display_name = "Example model".into();
        m.source_scope = Some(super::SourceScope::Side(crate::diff::SourceSide::After));
        m.thinking = "Looked up the source".into();
        m.status = RequestStatus::Complete;
        m.answer = "Hidden answer".into();
        m.rendered = Some(render(&m.answer, &AtomicBool::new(false)));
    });
    let labels = || {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::header(
                ui,
                crate::ui::tool_dock::ToolDockState::default(),
                None,
                &mut vec![],
            );
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let dots = crate::ui::kit::phosphor_icon("dots-three")
        .unwrap()
        .0
        .to_string();
    let caret = crate::ui::kit::phosphor_icon("caret-right")
        .unwrap()
        .0
        .to_string();
    let before = labels();
    assert!(
        !before.contains("Example model")
            && before.contains("After")
            && before.contains(&dots)
            && !before.contains(&caret)
            && !before.contains("Response hidden")
            && !before.contains("Thinking")
            && !before.contains("Hidden answer")
            && before.contains("cache.rs · Whole file")
            && !before.contains("path/to/")
            && !before.contains("Expand"),
        "{before}"
    );
    click(&ctx, &dots);
    let expanded = labels();
    assert!(expanded.contains("Thinking") && expanded.contains("Hidden answer"));
    assert!(!expanded.contains(&dots));
    click(
        &ctx,
        &crate::ui::kit::phosphor_icon("caret-down")
            .unwrap()
            .0
            .to_string(),
    );
    let closed = labels();
    assert!(
        closed.contains(&dots) && !closed.contains("Thinking") && !closed.contains("Hidden answer")
    );
    click(&ctx, &caret);
    assert!(labels().contains("Hidden answer"));
}

#[test]
fn streaming_answer_keeps_the_source_and_question_in_place() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let caret = crate::ui::kit::phosphor_icon("caret-right")
        .unwrap()
        .0
        .to_string();
    ctx.global_style_mut(|style| style.animation_time = 0.);
    let frame = |width, collapsible, event: egui::Event| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
            |ui| {
                ui.set_width(width);
                super::widgets::ChatAnnotation {
                    question: "Why clone?",
                    source: "src/cache.rs:43",
                    collapsible,
                }
                .show(ui, |_, _| {});
            },
        );
        out.textures_delta.clear();
        let bounds = |text: &str| {
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
                _ => None,
            })
        };
        (
            bounds("Why clone?").unwrap(),
            bounds("cache.rs:43").unwrap(),
            bounds(&caret),
        )
    };
    for width in (180_u16..=320).step_by(10) {
        let (question, source, toggle) = frame(f32::from(width), false, egui::Event::PointerGone);
        assert!(toggle.is_none());
        let (next_question, next_source, toggle) = frame(
            f32::from(width),
            true,
            egui::Event::PointerMoved(question.center()),
        );
        assert_eq!(
            (question, source),
            (next_question, next_source),
            "width {width}"
        );
        let toggle = toggle.unwrap();
        assert!(toggle.right() > source.right() && toggle.bottom() < question.top());
    }
}

#[test]
fn question_copy_targets_only_the_hovered_question_and_keeps_hidden_lines() {
    use egui::{Event, OutputCommand, Shape};
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx.global_style_mut(|style| style.animation_time = 0.);
    let first = "Why this change?";
    let queued = "What about the next hunk?\n  Include context.";
    let frame = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(310.);
                super::widgets::style(ui);
                super::widgets::user_question(ui, first);
                super::widgets::queued(
                    ui,
                    std::iter::once(super::widgets::Row {
                        id: 9,
                        question: queued,
                        edit: &mut None,
                    }),
                );
            },
        );
        out.textures_delta.clear();
        out
    };
    let glyph = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
    let bounds = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for expected in [first, queued] {
        let label = expected.lines().next().unwrap();
        let idle = frame(vec![Event::PointerGone]);
        let text = bounds(&idle, label)[0];
        let hovered = frame(vec![Event::PointerMoved(text.center())]);
        assert_eq!(bounds(&hovered, label), [text]);
        let buttons = bounds(&hovered, &glyph);
        assert_eq!(buttons.len(), 1);
        let pos = buttons[0].center();
        assert!(pos.x > text.right() && text.y_range().contains(pos.y));
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let clicked = frame(vec![Event::PointerMoved(pos), button(true), button(false)]);
        assert!(
            clicked
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd,
            OutputCommand::CopyText(text) if text == expected))
        );
    }
}

#[test]
fn final_snippet_and_whole_answer_have_separate_copy_targets() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    ctx.global_style_mut(|style| style.animation_time = 0.);
    let text = "Run this command.\n\n```sh\ncargo test\n```";
    let body = render(text, &AtomicBool::new(false));
    let frame = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                super::widgets::style(ui);
                ui.set_width(400.);
                let _ = body.show_answer(ui, None);
                super::widgets::inline_copy(ui, text, Some(&body));
            },
        );
        out.textures_delta.clear();
        out
    };
    let glyph = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
    let positions = |out: &egui::FullOutput, text: &str| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().trim() == text => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let code = positions(&frame(vec![]), "cargo test")[0];
    frame(vec![egui::Event::PointerMoved(code)]);
    let mut controls = positions(&frame(vec![]), &glyph);
    assert_eq!(controls.len(), 2);
    controls.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(
        controls[1].x - controls[0].x > 24.,
        "overlapping copy buttons {controls:?}"
    );
    for (pos, expected) in controls.into_iter().zip([text, "cargo test"]) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let out = frame(vec![
            egui::Event::PointerMoved(pos),
            button(true),
            button(false),
        ]);
        assert!(out.platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(value) if value.trim_end() == expected)), "expected {expected:?} at {pos:?}");
    }
}

#[test]
fn queued_followup_waits_for_the_visible_answer_and_keeps_the_original_source() {
    use std::io::Write as _;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let ctx = egui::Context::default();
    let (first, last) = super::with(&ctx, |s| {
        s.chat_and_notes.models.insert(
            super::models::ApiModelConfig {
                display_name: "Local".into(),
                provider_model_id: "fixture".into(),
                api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
                ..Default::default()
            },
            None,
        );
        let model = s.chat_and_notes.models.api_models[0].id;
        s.document = Some(document());
        s.live.source = Some(super::live::Source::File(vec!["original()".into()].into()));
        let key = s.chat_and_notes.note(Location {
            document: document(),
            lines: None,
        });
        s.send(&ctx, None, question(model));
        s.send(&ctx, None, question(model));
        s.send(&ctx, Some(key), question(model));
        let messages = &s.chat_and_notes.tool_tabs.chats[0].turns;
        assert_eq!(messages[0].status, RequestStatus::Pending);
        assert_eq!(messages[1].status, RequestStatus::Queued);
        assert_eq!(messages[2].status, RequestStatus::Queued);
        let (first, drop_id, last) = (messages[0].id, messages[1].id, messages[2].id);
        s.cancel_queued(drop_id);
        assert!(s.chat_and_notes.turn(drop_id).is_none());
        s.chat_and_notes.turn(last).unwrap().edit = Some("Where?".into());
        s.live.source = Some(super::live::Source::File(vec!["wrong()".into()].into()));
        s.document = None;
        s.chat_and_notes.tool_tabs.create();
        (first, last)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut socket = loop {
        super::with(&ctx, State::poll_live);
        super::live::finish_request(&ctx);
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let initial = read_chat_request(&socket);
    let data = r#"{"choices":[{"message":{"role":"assistant","content":"<think>private</think>Visible answer"}}]}"#;
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )
    .unwrap();
    wait_for_annotation(&ctx, first);
    super::with(&ctx, |s| {
        s.advance_queue(&ctx);
        assert_eq!(
            s.chat_and_notes.turn(last).unwrap().status,
            RequestStatus::Queued
        );
        s.queue_action(super::widgets::QueueAction::Save(last));
        s.advance_queue(&ctx);
        assert_eq!(s.chat_and_notes.tool_tabs.active_chat_index, Some(1));
    });
    let next = receive_request(&ctx, &listener);
    let messages = next["messages"].as_array().unwrap();
    assert_eq!(&messages[..2], initial["messages"].as_array().unwrap());
    assert_eq!(
        messages[2],
        serde_json::json!({"role":"assistant","content":"Visible answer"})
    );
    let prompt = messages[3]["content"].as_str().unwrap();
    assert!(
        prompt.starts_with("Where?")
            && prompt.contains("original()")
            && !prompt.contains("wrong()")
    );
    assert_eq!(messages.len(), 4);
}

#[test]
fn first_question_names_the_chat_from_its_pull_and_respects_a_manual_name() {
    let mut doc = document();
    doc.view = crate::ui::pulls::State::sample().snapshot().unwrap();
    doc.view.pull.as_mut().unwrap().title = "Fix token refresh".into();
    let mut state = State {
        document: Some(doc),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let ask = |s: &mut State| {
        s.send(
            &ctx,
            None,
            ComposerDraft {
                text: "Why does the cache expire?".into(),
                ..question(0)
            },
        );
    };
    ask(&mut state);
    let title = state.chat_and_notes.tool_tabs.chats[0].title.clone();
    assert!(title.contains("cache") && title.contains("token") && title.chars().count() <= 38);
    state.send(&ctx, None, question(0));
    assert_eq!(state.chat_and_notes.tool_tabs.chats[0].title, title);
    let other = state.chat_and_notes.tool_tabs.create();
    state.chat_and_notes.tool_tabs.chats[other].rename(" My review ");
    ask(&mut state);
    let saved = serde_json::to_string(&state.chat_and_notes).unwrap();
    let restored: ChatAndNoteState = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.tool_tabs.chats[other].title, "My review");
}

#[test]
fn cannot_close_a_chat_and_strand_queued_edits() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let waiting = super::with(&ctx, |s| {
        s.chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "fixture");
        s.send(&ctx, None, cli_question());
        s.send(&ctx, None, cli_question());
        let id = s.chat_and_notes.tool_tabs.chats[0].turns[1].id;
        s.queue_action(super::widgets::QueueAction::Edit(id));
        id
    });
    click_at(&ctx, "×", 0.);
    super::with(&ctx, |s| {
        assert!(
            s.chat_and_notes.tool_tabs.chats[0].open,
            "queued question became inaccessible"
        );
        s.cancel_queued(waiting);
    });
    click_at(&ctx, "×", 0.);
    super::with(&ctx, |s| assert!(!s.chat_and_notes.tool_tabs.chats[0].open));
}

#[test]
fn busy_preparation_does_not_delay_naming_another_tab() {
    let ctx = egui::Context::default();
    let mut s = State::default();
    s.chat_and_notes
        .models
        .register_cli_model(reviewable_ai::CliProvider::Codex, "fixture");
    s.send(&ctx, None, cli_question());
    let other = s.chat_and_notes.tool_tabs.create();
    s.send(
        &ctx,
        None,
        ComposerDraft {
            text: "Which cache?".into(),
            ..cli_question()
        },
    );
    let chat = &s.chat_and_notes.tool_tabs.chats[other];
    assert_eq!(chat.turns[0].status, RequestStatus::Queued);
    assert!(chat.title.contains("cache"));
}

#[test]
fn composer_keeps_focus_when_the_last_queue_row_leaves() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let waiting = super::with(&ctx, |s| {
        s.chat_and_notes
            .models
            .register_cli_model(reviewable_ai::CliProvider::Codex, "fixture");
        s.send(&ctx, None, cli_question());
        s.send(&ctx, None, cli_question());
        s.focus_chat = Some(0);
        s.chat_and_notes.tool_tabs.chats[0].turns[1].id
    });
    let frame = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                super::header(
                    ui,
                    crate::ui::tool_dock::ToolDockState::default(),
                    None,
                    &mut vec![],
                );
            },
        )
        .drop_without_applying_deltas();
    };
    frame(vec![]);
    frame(vec![egui::Event::Text("first".into())]);
    super::with(&ctx, |s| s.cancel_queued(waiting));
    frame(vec![]);
    frame(vec![egui::Event::Text(" second".into())]);
    super::with(&ctx, |s| {
        assert_eq!(
            s.chat_and_notes.tool_tabs.chats[0].input.text,
            "first second"
        );
    });
}

#[test]
fn effort_can_return_to_automatic_when_the_provider_omits_its_default() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let (mut registry, local) = super::models::ModelRegistry::example();
    let model = registry.register_cli_model(reviewable_ai::CliProvider::Codex, "example-fast");
    registry.efforts.insert(
        model,
        reviewable_ai::connection::ReasoningEfforts {
            levels: vec!["low".into(), "high".into()],
            default: None,
        },
    );
    super::with(&ctx, |s| {
        s.chat_and_notes.models = registry.clone();
        let chat = s.chat_and_notes.tool_tabs.create();
        s.chat_and_notes.tool_tabs.chats[chat].input = question(local);
    });
    ctx.data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("ai-registry"),
            std::sync::Arc::new(registry.clone()),
        )
    });
    click(&ctx, "Local");
    click(&ctx, "Example Fast");
    click(&ctx, "high");
    assert_eq!(
        super::surface::effort(&ctx, model, &registry).as_deref(),
        Some("high")
    );
    click(&ctx, "high");
    click(&ctx, "Auto");
    assert!(super::surface::effort(&ctx, model, &registry).is_none());
}

#[test]
fn saved_locations_keep_the_source_when_the_display_changes() {
    use crate::diff::SourceSide::{After, Before};

    for (side, path, label) in [
        (Some(Before), "prior.rs", "prior.rs:4 (before)"),
        (Some(After), "cache.rs", "cache.rs:4 (after)"),
        (None, "cache.rs", "cache.rs:4"),
    ] {
        let mut doc = document();
        doc.before_path = Some("prior.rs".into());
        if side.is_none() {
            doc.view.kind = ViewKind::File;
            doc.view.endpoints = None;
            doc.before_path = None;
        }
        let loc = Location {
            document: doc,
            lines: Some(Range {
                source_side: side,
                start: 4,
                end: 4,
            }),
        };
        let saved = serde_json::to_value(&loc).unwrap();
        assert_eq!(
            saved["lines"]["source_side"],
            serde_json::json!(match side {
                Some(Before) => Some("before"),
                Some(After) => Some("after"),
                None => None,
            })
        );
        let reopened: Location = serde_json::from_value(saved).unwrap();
        assert_eq!(super::quotes::citation(&reopened, None), label);
        let destination = reopened.destination();
        assert_eq!(destination.highlight_source, side);
        assert!(
            destination.address.contains(path),
            "{}",
            destination.address
        );
        if side == Some(Before) {
            assert!(destination.split);
            assert!(destination.address.contains(&"a".repeat(40)));
        }
    }
}

#[test]
fn retry_keeps_the_answer_that_preceded_the_failed_reply() {
    for queued in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let ctx = egui::Context::default();
        super::with(&ctx, |s| {
            s.chat_and_notes.models.insert(
                super::models::ApiModelConfig {
                    display_name: "Local".into(),
                    provider_model_id: "fixture".into(),
                    api_root: format!("http://{}/v1", listener.local_addr().unwrap()),
                    ..Default::default()
                },
                None,
            );
            let model = s.chat_and_notes.models.api_models[0].id;
            let first = s.chat_and_notes.submit(Some(7), question(model));
            let failed = s.chat_and_notes.submit(Some(7), question(model));
            let later = s.chat_and_notes.submit(Some(7), question(model));
            let answer = s.chat_and_notes.turn(first).unwrap();
            answer.status = RequestStatus::Complete;
            answer.answer = "Homebrew".into();
            s.chat_and_notes.turn(failed).unwrap().status = RequestStatus::Failed;
            if !queued {
                s.chat_and_notes.turn(later).unwrap().status = RequestStatus::Complete;
            }
            s.chat_and_notes.turn(later).unwrap().answer = "Later topic".into();
            s.retry(&ctx, failed);
            if queued {
                assert!(s.live.queued(0));
                s.chat_and_notes.turn(later).unwrap().status = RequestStatus::Complete;
                s.advance_queue(&ctx);
            }
        });
        let request = receive_request(&ctx, &listener);
        let messages = &request["messages"];
        assert_eq!(messages[2]["content"], "Homebrew");
        assert!(
            messages[1]["content"]
                .as_str()
                .unwrap()
                .contains("[turn=t0]")
        );
        assert!(
            messages[5]["content"]
                .as_str()
                .unwrap()
                .contains("reply_to=t0")
        );
        assert_eq!(messages[4]["content"], "Later topic");
    }
}
