use super::{Book, Document, Input, Location, Range, State, Status, Tab, ViewKind, render};
use crate::ui::{
    fixtures,
    viewer::{self, BlockSpan, Strip},
};
use std::sync::atomic::AtomicBool;

fn document() -> Document {
    let mut view = fixtures::view("cache.rs", ViewKind::Diff, 17, "previous");
    view.endpoints = Some(crate::shell::DiffEndpoints {
        before: "old".into(),
        review: "new".into(),
    });
    Document {
        repo: "/repo".into(),
        view,
        blob: None,
    }
}
fn question(model: usize) -> Input {
    Input {
        model,
        draft: "why?".into(),
    }
}

#[test]
fn delayed_reply_keeps_its_source_and_chat_when_the_user_switches() {
    let mut s = State {
        document: Some(document()),
        ..State::default()
    };
    s.whole();
    let thread = s.focus.unwrap();
    let pending = s.book.submit(Some(thread), question(2));
    let other = s.book.sessions.create();
    s.book.sessions.select(Tab::References);
    s.book.sessions.select(Tab::Paths);
    s.document.as_mut().unwrap().view.path = "other.rs".into();
    s.book.submit(None, question(1));
    s.complete(
        pending,
        Some(("answer".into(), render("answer", &AtomicBool::new(false)))),
    );
    assert_eq!(s.book.sessions.active, Some(other));
    let chats = &s.book.sessions.chats;
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].input.model, 2);
    assert_eq!(chats[0].messages[0].answer, "answer");
    assert_eq!(chats[0].messages[0].thread, Some(thread));
    assert_eq!(chats[1].messages[0].status, Status::Pending);
    assert!(
        s.attachments("other.rs").is_empty(),
        "late response appeared in a different file"
    );
    s.document = Some(document());
    assert_eq!(s.attachments("cache.rs")[0].key, thread);
}
#[test]
fn cancelled_generation_cannot_complete_into_a_later_turn() {
    let mut s = State::default();
    let id = s.book.submit(None, question(0));
    s.cancel(id);
    let other = s.book.submit(None, question(1));
    s.complete(id, None);
    s.complete(other, None);
    assert_eq!(s.book.message(id).unwrap().status, Status::Cancelled);
    assert_eq!(s.book.message(other).unwrap().status, Status::Failed);
}
#[test]
fn file_and_range_cards_use_distinct_rows_and_diff_sides() {
    let mut s = State {
        document: Some(document()),
        ..State::default()
    };
    s.whole();
    let file = s.focus.unwrap();
    s.book.notes[0].input.draft = "file draft".into();
    s.whole();
    assert_eq!(s.book.notes.len(), 1);
    assert_eq!(s.book.notes[0].input.draft, "file draft");
    assert_eq!(s.book.notes[0].location.destination().line, 0);
    assert_eq!(s.book.notes[0].location.label(), "cache.rs · Whole file");
    let diff = crate::diff::parse_unified("@@ -1,3 +1,3 @@\n keep\n-old\n+new\n end\n");
    let split = viewer::map_split(&diff.rows);
    let unified = viewer::map_unified(&diff.lines);
    for (base, side) in [(true, 0), (false, 1)] {
        let loc = Location {
            document: document(),
            lines: Some(Range {
                base,
                start: 1,
                end: 2,
            }),
        };
        assert_eq!(loc.label(), "cache.rs:1–2");
        let dest = loc.destination();
        assert_eq!(dest.line, 1);
        assert_eq!(dest.highlight_side, Some(side));
        assert_eq!(dest.split, base);
        let key = s.book.note(loc);
        for rows in [&split, &unified] {
            let layout = viewer::layout_document(rows, &s.attachments("cache.rs"), 16., |_| 40.);
            assert!(
                matches!(layout.strips[0].strip,Strip::Block{key,rows_before:0,span:BlockSpan::Full} if key==file)
            );
            let block = layout.strip_for_key(key).unwrap();
            if rows.columns == 2 {
                assert!(
                    matches!(block.strip,Strip::Block{rows_before:2,span:BlockSpan::Pane(p),..} if p==side)
                );
            } else {
                assert!(block.y >= 56.);
            }
        }
    }
}
#[test]
fn a_dismissed_location_can_be_visited_without_reviving_it_or_crossing_revisions() {
    let mut s = State {
        document: Some(document()),
        ..State::default()
    };
    s.whole();
    let id = s.book.submit(s.focus, question(0));
    s.book.notes[0].dismissed = true;
    let dest = s.book.notes[0].location.destination();
    assert_eq!(dest.path, "cache.rs");
    assert!(
        s.attachments("cache.rs").is_empty(),
        "jump revived dismissed card"
    );
    assert_eq!(s.book.message(id).unwrap().question, "why?");
    s.book.notes[0].dismissed = false;
    assert_eq!(s.attachments("cache.rs").len(), 1);
    s.document
        .as_mut()
        .unwrap()
        .view
        .endpoints
        .as_mut()
        .unwrap()
        .before = "different".into();
    assert!(
        s.attachments("cache.rs").is_empty(),
        "card crossed revisions"
    );
    let mut copy = document();
    copy.repo = "/clone".into();
    assert!(!copy.matches(&document()));
}
#[test]
fn reopening_a_closed_chat_preserves_models_drafts_and_thread_identity() {
    let mut book = Book::default();
    let key = book.note(Location {
        document: document(),
        lines: Some(Range {
            base: false,
            start: 3,
            end: 3,
        }),
    });
    book.submit(Some(key), question(1));
    book.sessions.chats[0].input.draft = "unfinished".into();
    book.sessions.close(0);
    book.submit(None, question(2));
    let mut restored: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
    assert_eq!(restored.sessions.active, Some(1));
    restored.sessions.select(Tab::Chat(0));
    let original = &restored.sessions.chats[0];
    assert!(original.open);
    assert_eq!(original.input.draft, "unfinished");
    assert_eq!(original.input.model, 1);
    assert_eq!(original.messages.len(), 1);
    assert_eq!(original.messages[0].thread, Some(restored.notes[0].key));
    assert_eq!(restored.notes[0].location.label(), "cache.rs:3");
}
