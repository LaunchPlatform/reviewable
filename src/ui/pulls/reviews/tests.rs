use super::{
    Action, Delivery, InlineDraft, Repositories, ReviewWrite, State, Verdict, load, pending_count,
};
use crate::diff::SourceSide;
use crate::ui::pulls::Event;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicBool};

type Calls = Arc<Mutex<Vec<(String, Value)>>>;
struct GitHub {
    calls: Calls,
    replies: Mutex<std::collections::VecDeque<Value>>,
}

impl ureq::middleware::Middleware for GitHub {
    fn handle(
        &self,
        req: ureq::http::Request<ureq::SendBody<'_>>,
        _: ureq::middleware::MiddlewareNext<'_>,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        if req.method() != "POST" {
            return Err(ureq::Error::StatusCode(405));
        }
        let (parts, body) = req.into_parts();
        let payload = serde_json::from_reader(body.into_reader()).unwrap();
        self.calls
            .lock()
            .unwrap()
            .push((parts.uri.path().into(), payload));
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected network call");
        Ok(ureq::http::Response::builder()
            .status(
                next["status"]
                    .as_str()
                    .unwrap_or("200")
                    .parse::<u16>()
                    .unwrap(),
            )
            .body(ureq::Body::builder().data(next.to_string()))
            .unwrap())
    }
}

fn fixture(replies: Vec<Value>) -> (Repositories, Calls) {
    let calls = Calls::default();
    (
        Repositories::fixture(GitHub {
            calls: Arc::clone(&calls),
            replies: Mutex::new(replies.into()),
        }),
        calls,
    )
}

fn wait_for_review(state: &mut State, ctx: &egui::Context) {
    for _ in 0..200 {
        state.poll_review(ctx, &[]);
        if !state.writing {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("review worker timed out");
}

fn snapshot(pending: &[Value]) -> Value {
    json!({"data":{"repository":{"pullRequest":{"number":248,"id":"pr","state":"OPEN","isDraft":false,"headRefOid":"head","baseRefOid":"base","baseRefName":"main","pending":{"nodes":pending}}}}})
}

fn pending() -> Value {
    json!({"id":"pending","viewerDidAuthor":true,"comments":{"totalCount":1,"nodes":[{"id":"c1","path":"lib.rs","line":3,"body":"first"}]}})
}

fn write(delivery: Delivery) -> ReviewWrite {
    let mut draft = InlineDraft::from_lines("lib.rs", 8, 3, SourceSide::Before);
    draft.body = "Why?".into();
    draft.delivery = delivery;
    ReviewWrite {
        repo: "org/main".into(),
        number: 248,
        head: "head".into(),
        base: "base".into(),
        pull_id: "pr".into(),
        pending_review_id: None,
        snapshot: Arc::default(),
        action: Action::Line(draft, None),
    }
}

fn ok() -> Value {
    json!({"data":{"result":{"item":{"id":"created"}}}})
}

#[test]
fn direct_comments_and_replies_publish_when_no_review_is_pending() {
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        json!({"id":1}),
        snapshot(&[]),
        json!({"id":2}),
    ]);
    let mut request = write(Delivery::PublishNow);
    request.send(&api, &AtomicBool::default()).unwrap();
    if let Action::Line(_, reply) = &mut request.action {
        *reply = Some(("thread".into(), Some(9_876_543_210)));
    }
    request.send(&api, &AtomicBool::default()).unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(calls[1].0, "/repos/org/main/pulls/248/comments");
    assert_eq!(
        calls[1].1,
        json!({"body":"Why?","path":"lib.rs","commit_id":"head","line":8,"side":"LEFT","start_line":3,"start_side":"LEFT"})
    );
    assert_eq!(
        calls[3].1,
        json!({"body":"Why?","in_reply_to":9_876_543_210_u64})
    );
}

#[test]
fn pending_lines_create_or_extend_the_github_review_and_replies_use_thread_ids() {
    let existing = snapshot(&[pending()]);
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        ok(),
        existing.clone(),
        ok(),
        existing,
        ok(),
    ]);
    let mut request = write(Delivery::AddToPendingReview);
    for _ in 0..2 {
        request.send(&api, &AtomicBool::default()).unwrap();
    }
    if let Action::Line(_, reply) = &mut request.action {
        *reply = Some(("thread".into(), None));
    }
    request.send(&api, &AtomicBool::default()).unwrap();
    let calls = calls.lock().unwrap();
    let create = &calls[1].1["variables"]["input"];
    assert_eq!(create["threads"][0]["startLine"], 3);
    assert_eq!(create["commitOID"], "head");
    assert!(create.get("event").is_none());
    assert_eq!(
        calls[3].1["variables"]["input"]["pullRequestReviewId"],
        "pending"
    );
    assert_eq!(
        calls[5].1["variables"]["input"],
        json!({"pullRequestReviewId":"pending","pullRequestReviewThreadId":"thread","body":"Why?"})
    );
}

#[test]
fn pending_pages_include_replies_and_outdated_comments() {
    let mut node = pending();
    node["comments"]["totalCount"] = json!(2);
    node["comments"]["pageInfo"] = json!({"hasNextPage":true,"endCursor":"next"});
    let pr = snapshot(&[node]);
    let pr = &pr["data"]["repository"]["pullRequest"];
    let (api, calls) = fixture(vec![
        json!({"data":{"node":{"comments":{"nodes":[{"id":"c2","path":"a","originalLine":9,"body":"second","replyTo":{"id":"root"},"outdated":true,"viewerCanUpdate":true,"lastEditedAt":"2026-01-01T00:00:00Z"}]}}}}),
    ]);
    assert_eq!(pending_count(pr), 2);
    let review = load(&api, "org/main", pr, &AtomicBool::default(), None).unwrap();
    assert_eq!(
        (
            review.pending_comments[1].label.as_str(),
            review.pending_comments[1].body.as_str()
        ),
        ("a · L9 · Reply · Outdated · edited", "second")
    );
    assert_eq!(review.edit_id(1), Some("c2"));
    assert_eq!(review.delete_id(1), None);
    assert_eq!(review.edit_id(0), None);
    assert_eq!(calls.lock().unwrap()[0].1["variables"]["after"], "next");
}

#[test]
fn changed_head_or_pending_batch_prevents_verdict() {
    let (api, calls) = fixture(vec![snapshot(&[]), snapshot(&[pending()])]);
    let mut request = write(Delivery::AddToPendingReview);
    request.action = Action::Submit(Verdict::Approve, String::new());
    request.head = "old".into();
    assert!(request.send(&api, &AtomicBool::default()).is_err());
    request.head = "head".into();
    assert!(request.send(&api, &AtomicBool::default()).is_err());
    assert_eq!(calls.lock().unwrap().len(), 2);
}

#[test]
fn only_feedback_edits_clear_a_review_error() {
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    for event in [
        Event::Summary("Needs work".into()),
        Event::SetVerdict(Verdict::RequestChanges),
    ] {
        let mut state = State::sample();
        state.details.as_mut().unwrap().review.error = Some("Submission failed".into());

        state.handle(Event::SetAttribution(false), &ctx, root);
        let review = &state.details.as_ref().unwrap().review;
        assert_eq!(review.attribution, Some(false));
        assert!(!review.edited);
        assert_eq!(review.error.as_deref(), Some("Submission failed"));

        state.handle(event, &ctx, root);
        let review = &state.details.as_ref().unwrap().review;
        assert!(review.edited);
        assert!(review.error.is_none());
    }
}

#[test]
fn attribution_is_optional_per_review_and_never_counts_as_feedback() {
    let mut state = State::sample();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    let review = |s: &State| s.details.as_ref().unwrap().review.can_submit();
    assert!(!review(&state));
    state.handle(Event::SetVerdict(Verdict::RequestChanges), &ctx, root);
    assert!(!review(&state));
    state.handle(Event::SetVerdict(Verdict::Comment), &ctx, root);
    state.handle(Event::Summary("Looks good".into()), &ctx, root);
    let body = |s: &State| s.submission_body(&s.details.as_ref().unwrap().review);
    state.handle(Event::SetAttribution(false), &ctx, root);
    assert_eq!(body(&state), "Looks good");
    state.sync_pull_settings(&crate::settings::UserSettings {
        github_review_attribution: crate::settings::GithubReviewAttribution::Omit,
        ..Default::default()
    });
    state.handle(Event::SetAttribution(true), &ctx, root);
    assert!(body(&state).starts_with("Looks good\n\n---\n\nReviewed with"));
    assert_eq!(state.submission_body(&super::PrReviewState::default()), "");
}

#[test]
fn a_replaced_pending_review_does_not_inherit_a_one_time_opt_in() {
    let mut state = State::sample();
    state.sync_pull_settings(&crate::settings::UserSettings {
        github_review_attribution: crate::settings::GithubReviewAttribution::Omit,
        ..Default::default()
    });
    let mut old = super::PrReviewState {
        pending_review_id: Some("old".into()),
        attribution: Some(true),
        ..Default::default()
    };
    for id in [None, Some("replacement".into())] {
        let mut next = super::PrReviewState {
            pending_review_id: id,
            ..Default::default()
        };
        next.restore_edits(&mut old);
        assert!(!state.includes_attribution(&next));
    }
}

#[test]
fn failed_verdict_preserves_content_for_retry_then_refreshes() {
    let (api, calls) = fixture(vec![
        snapshot(&[pending()]),
        json!({"errors":[{"message":"denied"}]}),
        snapshot(&[pending()]),
        ok(),
        snapshot(&[]),
    ]);
    let mut state = State::sample();
    state.repo = "org/main".into();
    state.repositories = Some(Arc::new(api));
    state.list[0].head_oid = "head".into();
    state.list[0].base_oid = "base".into();
    state.list[0].pending_count = 1;
    let review = &mut state.details.as_mut().unwrap().review;
    review.pull_id = "pr".into();
    review.pending_review_id = Some("pending".into());
    review.pending_comments.push(super::PendingComment {
        label: "lib.rs · L3".into(),
        body: "first".into(),
        ..Default::default()
    });
    review.snapshot = original_snapshot();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    state.handle(Event::SetVerdict(Verdict::RequestChanges), &ctx, root);
    state.handle(Event::Summary("needs work".into()), &ctx, root);
    state.handle(Event::SubmitReview, &ctx, root);
    assert!(state.writing);
    state.handle(Event::SubmitReview, &ctx, root);
    wait_for_review(&mut state, &ctx);
    let review = &state.details.as_ref().unwrap().review;
    assert!(review.error.is_some());
    assert_eq!(review.summary, "needs work");
    state.handle(Event::SubmitReview, &ctx, root);
    wait_for_review(&mut state, &ctx);
    assert_eq!(state.list[0].pending_count, 0);
    assert_eq!(state.details.unwrap().review.pending_comments.len(), 0);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls[3].1["variables"]["input"],
        json!({"pullRequestReviewId":"pending","body":"needs work\n\n---\n\nReviewed with [Reviewable](https://github.com/LaunchPlatform/reviewable)","event":"REQUEST_CHANGES"})
    );
}

#[test]
fn stale_direct_comment_never_reaches_the_public_endpoint() {
    let (api, calls) = fixture(vec![snapshot(&[])]);
    let mut request = write(Delivery::PublishNow);
    request.head = "old".into();
    assert!(request.send(&api, &AtomicBool::default()).is_err());
    assert_eq!(calls.lock().unwrap()[0].0, "/graphql");
}

#[test]
fn edited_pending_text_blocks_submission_even_when_count_matches() {
    let mut edited = pending();
    edited["comments"]["nodes"][0]["body"] = json!("changed elsewhere");
    let (api, calls) = fixture(vec![snapshot(&[edited]), ok()]);
    let mut request = write(Delivery::AddToPendingReview);
    request.pending_review_id = Some("pending".into());
    request.snapshot = original_snapshot();
    request.action = Action::Submit(Verdict::Approve, String::new());
    assert!(request.send(&api, &AtomicBool::default()).is_err());
    assert_eq!(calls.lock().unwrap().len(), 1);
}

fn original_snapshot() -> Arc<super::PendingReviewSnapshot> {
    Arc::new(super::PendingReviewSnapshot {
        summary: String::new(),
        comments: vec![("c1".into(), "first".into())],
    })
}

#[test]
fn saved_verdict_with_failed_refresh_disables_resubmission() {
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        ok(),
        json!({"errors":[{"message":"unavailable"}]}),
        snapshot(&[]),
    ]);
    let mut state = State::sample();
    state.repo = "org/main".into();
    state.repositories = Some(Arc::new(api));
    state.list[0].head_oid = "head".into();
    state.list[0].base_oid = "base".into();
    state.details.as_mut().unwrap().review.pull_id = "pr".into();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    let wait = |state: &mut State| wait_for_review(state, &ctx);
    state.handle(Event::SetVerdict(Verdict::Approve), &ctx, root);
    state.handle(Event::SubmitReview, &ctx, root);
    wait(&mut state);
    assert!(state.details.as_ref().unwrap().review.stale);
    assert_eq!(
        calls.lock().unwrap()[1].1["variables"]["input"]["body"],
        "Reviewed with [Reviewable](https://github.com/LaunchPlatform/reviewable)"
    );
    state.handle(Event::SetVerdict(Verdict::Approve), &ctx, root);
    state.handle(Event::SubmitReview, &ctx, root);
    assert!(!state.writing);
    state.handle(Event::ReloadReview, &ctx, root);
    wait(&mut state);
    assert!(!state.details.as_ref().unwrap().review.stale);
    assert_eq!(calls.lock().unwrap().len(), 4);
}

#[test]
fn resolution_changes_the_github_thread_without_submitting_the_review() {
    let (api, calls) = fixture(vec![
        snapshot(&[pending()]),
        ok(),
        snapshot(&[pending()]),
        ok(),
    ]);
    let mut request = write(Delivery::AddToPendingReview);
    request.action = Action::Resolve("thread".into());
    request.send(&api, &AtomicBool::default()).unwrap();
    request.action = Action::Reopen("thread".into());
    request.send(&api, &AtomicBool::default()).unwrap();
    let calls = calls.lock().unwrap();
    for (i, method) in [(1, "resolveReviewThread"), (3, "unresolveReviewThread")] {
        assert!(calls[i].1["query"].as_str().unwrap().contains(method));
        assert_eq!(
            calls[i].1["variables"]["input"],
            json!({"threadId":"thread"})
        );
    }
}

#[test]
fn comment_errors_preserve_github_validation_and_graphql_details() {
    let (api, _) = fixture(vec![
        snapshot(&[]),
        json!({"status":"422","message":"Validation Failed","errors":[{"message":"Line must be part of the diff"}]}),
        snapshot(&[]),
        json!({"errors":[{"type":"UNPROCESSABLE","message":"A pending review already exists"}]}),
    ]);
    for (delivery, expected) in [
        (Delivery::PublishNow, "Line must be part of the diff"),
        (
            Delivery::AddToPendingReview,
            "A pending review already exists",
        ),
    ] {
        let Err(super::Failure::Message(msg)) = write(delivery).send(&api, &AtomicBool::default())
        else {
            panic!("expected a review error");
        };
        assert!(msg.contains(expected), "{msg}");
    }
}

#[test]
fn own_pull_request_accepts_a_comment_without_a_summary() {
    let mut pr = snapshot(&[pending()])["data"]["repository"]["pullRequest"].take();
    pr["viewerDidAuthor"] = json!(true);
    let (api, calls) = fixture(vec![snapshot(&[pending()]), ok()]);
    let cancel = AtomicBool::default();
    let mut review = load(&api, "org/main", &pr, &cancel, None).unwrap();
    assert!(review.can_submit());
    for verdict in [Verdict::Approve, Verdict::RequestChanges] {
        review.verdict = verdict;
        review.summary = "feedback".into();
        assert!(!review.can_submit());
    }
    let mut request = write(Delivery::AddToPendingReview);
    request.pending_review_id = review.pending_review_id;
    request.snapshot = review.snapshot;
    request.action = Action::Submit(Verdict::Comment, String::new());
    request.send(&api, &cancel).unwrap();
    assert_eq!(
        calls.lock().unwrap()[1].1["variables"]["input"],
        json!({"event":"COMMENT","pullRequestReviewId":"pending"})
    );
}

#[test]
fn edits_recheck_the_exact_comment_and_update_only_its_body() {
    for state in ["PENDING", "SUBMITTED"] {
        let current = json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanUpdate":true,"body":"first","state":state}}});
        let mut request = write(Delivery::AddToPendingReview);
        request.action = Action::Edit {
            id: "c1".into(),
            body: "first".into(),
            state,
            replacement: "revised".into(),
        };
        for (key, value) in [
            ("body", json!("concurrent edit")),
            (
                "state",
                json!(if state == "PENDING" {
                    "SUBMITTED"
                } else {
                    "PENDING"
                }),
            ),
            ("viewerCanUpdate", json!(false)),
            ("pullRequest", json!({"id":"other"})),
        ] {
            let mut changed = current.clone();
            changed["data"]["node"][key] = value;
            let (api, calls) = fixture(vec![snapshot(&[]), changed]);
            assert!(request.send(&api, &AtomicBool::default()).is_err());
            assert_eq!(calls.lock().unwrap().len(), 2);
        }
        for id in ["other", "c1"] {
            let (api, calls) = fixture(vec![
                snapshot(&[]),
                current.clone(),
                json!({"data":{"result":{"item":{"id":id}}}}),
            ]);
            assert_eq!(
                request.send(&api, &AtomicBool::default()).is_ok(),
                id == "c1"
            );
            let calls = calls.lock().unwrap();
            assert_eq!(calls[1].1["variables"]["id"], "c1");
            assert_eq!(calls[2].1["query"], super::EDIT);
            assert_eq!(
                calls[2].1["variables"]["input"],
                json!({"pullRequestReviewCommentId":"c1", "body":"revised"})
            );
        }
    }
}

#[test]
fn delete_rechecks_permission_body_and_publication_before_mutating_only_one_comment() {
    for state in ["PENDING", "SUBMITTED"] {
        let current = json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanDelete":true,"body":"first","state":state}}});
        let mut request = write(Delivery::AddToPendingReview);
        request.action = Action::Delete {
            id: "c1".into(),
            body: "first".into(),
            state,
        };
        for (key, value) in [
            ("body", json!("edited")),
            (
                "state",
                json!(if state == "PENDING" {
                    "SUBMITTED"
                } else {
                    "PENDING"
                }),
            ),
            ("viewerCanDelete", json!(false)),
            ("pullRequest", json!({"id":"other"})),
        ] {
            let mut changed = current.clone();
            changed["data"]["node"][key] = value;
            let (api, calls) = fixture(vec![snapshot(&[]), changed]);
            assert!(request.send(&api, &AtomicBool::default()).is_err());
            assert_eq!(calls.lock().unwrap().len(), 2);
        }
        let (api, calls) = fixture(vec![
            snapshot(&[]),
            current,
            json!({"data":{"result":{"clientMutationId":"c1"}}}),
        ]);
        request.send(&api, &AtomicBool::default()).unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls[2].1["query"], super::DELETE);
        assert_eq!(calls[2].1["variables"]["input"]["id"], "c1");
    }
}

#[test]
fn deleting_then_editing_a_pending_comment_preserves_the_review() {
    let mut remaining = pending();
    remaining["comments"]["nodes"][0]["viewerCanUpdate"] = json!(true);
    let mut edited = remaining.clone();
    edited["comments"]["nodes"][0]["body"] = json!("revised");
    edited["comments"]["nodes"][0]["lastEditedAt"] = json!("2026-01-01T00:00:00Z");
    let mut batch = pending();
    batch["comments"]["totalCount"] = json!(2);
    batch["comments"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"c2","viewerCanDelete":true,"path":"lib.rs","line":4,"body":"second"}));
    let before = snapshot(&[batch]);
    let remaining = snapshot(&[remaining]);
    let (api, calls) = fixture(vec![
        before.clone(),
        json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanDelete":true,"body":"second","state":"PENDING"}}}),
        json!({"data":{"result":{"clientMutationId":"c2"}}}),
        remaining.clone(),
        remaining,
        json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanUpdate":true,"body":"first","state":"PENDING"}}}),
        json!({"data":{"result":{"item":{"id":"c1"}}}}),
        snapshot(&[edited]),
    ]);
    let mut state = State::sample();
    state.list[0].head_oid = "head".into();
    state.list[0].base_oid = "base".into();
    state.list[0].pending_count = 2;
    state.repo = "org/main".into();
    state.details.as_mut().unwrap().review = load(
        &api,
        &state.repo,
        &before["data"]["repository"]["pullRequest"],
        &AtomicBool::default(),
        None,
    )
    .unwrap();
    state.repositories = Some(Arc::new(api));
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    state.handle(Event::Summary("keep me".into()), &ctx, root);
    state.handle(Event::SetAttribution(false), &ctx, root);
    state.handle(Event::EditPending(1, "no permission".into()), &ctx, root);
    assert!(!state.writing);
    state.handle(Event::DeletePending(0), &ctx, root);
    assert!(!state.writing);
    state.handle(Event::DeletePending(1), &ctx, root);
    assert!(state.writing);
    wait_for_review(&mut state, &ctx);
    assert_eq!(calls.lock().unwrap().len(), 4);
    assert_eq!(state.list[0].pending_count, 1);
    assert_eq!(
        state.details.as_ref().unwrap().review.pending_comments[0].body,
        "first"
    );
    state.handle(Event::EditPending(0, "revised".into()), &ctx, root);
    assert!(state.writing);
    wait_for_review(&mut state, &ctx);
    assert_eq!(calls.lock().unwrap().len(), 8);
    assert_eq!(state.list[0].pending_count, 1);
    let review = state.details.unwrap().review;
    assert_eq!(review.pending_comments[0].label, "lib.rs · L3 · edited");
    assert_eq!(review.pending_comments[0].body, "revised");
    assert_eq!(review.snapshot.comments[0].1, "revised");
    assert_eq!(review.summary, "keep me");
    assert_eq!(review.attribution, Some(false));
}

#[test]
fn github_patch_translates_only_contiguous_unchanged_lines() {
    // PR #130, src/ui/app/nav.rs. The full file also displays old lines 818–819.
    let patch = "@@ -820,12 +820,7 @@ impl ReviewApp
 context
 context
 context
-old
-old
-old
-old
-old
-old
+new
 context
 context
 context
@@ -834,2 +829,2 @@
-old
+new
 context";
    let mut changes = super::super::Changes::default();
    changes
        .files
        .push(State::sample().details.as_ref().unwrap().changes.files[0].clone());
    changes.index_file(Some(patch));
    let select = |a, b, origin| {
        let mut d = InlineDraft::from_lines("src/ui/app/nav.rs", a, b, origin);
        changes.remap_unchanged_lines_to_after(0, &mut d);
        d
    };
    let removed = select(828, 823, SourceSide::Before);
    let direct = super::direct_input(&removed, "head", None).unwrap();
    assert_eq!(
        (direct["start_line"].as_u64(), direct["line"].as_u64()),
        (Some(823), Some(828))
    );
    assert_eq!(direct["side"], "LEFT");
    assert_eq!(direct["start_side"], "LEFT");
    let context = select(829, 831, SourceSide::Before);
    let pending = super::line_input(&context);
    assert_eq!(pending["startLine"], 824);
    assert_eq!(pending["line"], 826);
    assert_eq!(pending["side"], "RIGHT");
    assert_eq!(pending["startSide"], "RIGHT");
    assert_eq!(
        pending,
        super::line_input(&select(824, 826, SourceSide::After))
    );
    let added = select(823, 823, SourceSide::After);
    assert!(super::line_input(&added).get("startLine").is_none());
}

#[test]
fn replies_use_thread_identity_even_outside_the_current_patch() {
    let mut state = State::sample();
    state.viewer.get_mut().pull = state.list[0].number;
    state.file = Some(0);
    let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    changes.patches.clear();
    changes.index_file(Some("@@ -1 +1 @@\n-old\n+new"));
    let mut draft = InlineDraft::from_lines(&changes.files[0].path, 50, 50, SourceSide::After);
    let mut root = draft.take_comment();
    draft.body = "Question".into();
    root.github_thread_id = "thread".into();
    root.database_id = Some(42);
    draft.root_comment_index = Some(0);
    assert!(matches!(
        state.line_action(draft, Some(&root)),
        Ok(Action::Line(_, Some((_, Some(42)))))
    ));
}

#[test]
fn native_ranges_keep_mixed_lines_on_each_side() {
    // PR #122, nav.rs. The same numbers in the two screenshots select different text.
    let patch = "@@ -1893,13 +1898,13 @@ impl ReviewApp
 side
 origin
 draft
-NoteDraft
+InlineDraft
 source
-mode
-pin
+mode
+pin
 assign
-scroll
-focus
+scroll
+focus
 close
 blank
 docs";
    let mut state = State::sample();
    state.viewer.get_mut().pull = state.list[0].number;
    state.file = Some(0);
    let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    changes.patches.clear();
    changes.index_file(Some(patch));
    let filename = changes.files[0].path.clone();
    for (origin, side, start, end) in [
        (SourceSide::Before, "LEFT", 1894, 1905),
        (SourceSide::After, "RIGHT", 1899, 1910),
    ] {
        let mut draft = InlineDraft::from_lines(&filename, end, start, origin);
        draft.body = "test".into();
        let Action::Line(target, None) = state.line_action(draft, None).unwrap() else {
            panic!("expected line comment")
        };
        let direct = super::direct_input(&target, "head", None).unwrap();
        let pending = super::line_input(&target);
        for (payload, first, first_side) in [
            (direct, "start_line", "start_side"),
            (pending, "startLine", "startSide"),
        ] {
            assert_eq!(payload[first], start);
            assert_eq!(payload[first_side], side);
            assert_eq!(payload["line"], end);
            assert_eq!(payload["side"], side);
        }
    }
}

#[test]
fn unresolved_review_range_identifies_both_rejected_fields() {
    let (api, _) = fixture(vec![
        snapshot(&[]),
        json!({"status":"422","message":"Validation Failed","errors":[
            {"field":"line","code":"custom","message":"could not be resolved"},
            {"field":"start_line","code":"custom","message":"could not be resolved"}
        ]}),
    ]);
    let mut request = write(Delivery::PublishNow);
    let mut draft = InlineDraft::from_lines("src/ui/app/nav.rs", 1943, 1955, SourceSide::After);
    draft.body = "abc".into();
    draft.delivery = Delivery::PublishNow;
    request.action = Action::Line(draft, None);
    let Err(super::Failure::Message(error)) = request.send(&api, &AtomicBool::default()) else {
        panic!("expected a failed comment");
    };
    assert!(
        error.contains("start_line") && error.contains("line could not be resolved"),
        "{error}"
    );
}

#[test]
fn direct_comment_with_pending_review_never_posts_or_queues() {
    let (api, calls) = fixture(vec![snapshot(&[pending()]), json!({"id":1})]);
    let request = write(Delivery::PublishNow);
    let Err(super::Failure::Message(reason)) = request.send(&api, &AtomicBool::default()) else {
        panic!("expected a pending review conflict");
    };
    assert!(
        reason.contains("Add to review") && reason.contains("pending GitHub review"),
        "{reason}"
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[test]
fn github_rejected_endpoint_explains_how_to_correct_the_range() {
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        json!({"status":"422","message":"Validation Failed","errors":[{
            "field":"pull_request_review_thread.line","code":"custom",
            "message":"could not be resolved","resource":"PullRequestReviewComment"
        }]}),
    ]);
    let mut request = write(Delivery::PublishNow);
    let mut draft = InlineDraft::from_lines("docs/github.md", 3, 7, SourceSide::After);
    draft.body = "test".into();
    draft.delivery = Delivery::PublishNow;
    request.action = Action::Line(draft, None);
    let Err(super::Failure::Message(reason)) = request.send(&api, &AtomicBool::default()) else {
        panic!("expected GitHub validation failure");
    };
    assert!(
        reason.contains("L7") && reason.contains("patch"),
        "{reason}"
    );
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].1["line"], 7);
}

#[test]
fn review_started_after_check_reports_conflict_instead_of_a_range_error() {
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        json!({"status":"422","errors":[{"message":"can only have one pending review per pull request"}]}),
    ]);
    let Err(super::Failure::Message(reason)) =
        write(Delivery::PublishNow).send(&api, &AtomicBool::default())
    else {
        panic!("expected a conflict")
    };
    assert!(reason.contains("Add to review"), "{reason}");
    assert_eq!(calls.lock().unwrap().len(), 2);
}

#[test]
fn pending_range_error_uses_the_submitted_line() {
    for snapshot in [snapshot(&[]), snapshot(&[pending()])] {
        let (api, _) = fixture(vec![
            snapshot,
            json!({"errors":[{"message":"Line could not be resolved"}]}),
        ]);
        let Err(super::Failure::Message(reason)) =
            write(Delivery::AddToPendingReview).send(&api, &AtomicBool::default())
        else {
            panic!("expected a range error")
        };
        assert!(reason.contains("L8"), "{reason}");
    }
}

#[test]
fn pending_annotation_blocks_direct_replies_too() {
    let mut request = write(Delivery::PublishNow);
    if let Action::Line(_, reply) = &mut request.action {
        *reply = Some(("thread".into(), Some(42)));
    }
    for state in ["OPEN", "MERGED", "CLOSED"] {
        let mut page = snapshot(&[pending()]);
        page["data"]["repository"]["pullRequest"]["state"] = json!(state);
        let (api, calls) = fixture(vec![page, json!({"id":1})]);
        let Err(super::Failure::Message(reason)) = request.send(&api, &AtomicBool::default())
        else {
            panic!("expected a pending review conflict");
        };
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(
            reason.contains("Add to review"),
            state == "OPEN",
            "{reason}"
        );
        if state != "OPEN" {
            assert!(
                reason.contains("GitHub") && reason.contains("reload"),
                "{reason}"
            );
        }
    }
}

fn expanded() -> State {
    let mut state = State::sample();
    state.viewer.get_mut().pull = state.list[0].number;
    state.file = Some(0);
    let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
    changes.patches.clear();
    changes.review_ranges = Arc::default();
    changes.files[0].path = "src/a #.rs".into();
    changes.files[0].old_path = Some("old a.rs".into());
    changes.revisions.after_oid = "head".into();
    changes.revisions.before_oid = "merge".into();
    changes.index_file(Some("@@ -2,2 +2,2 @@\n-before\n+after\n same"));
    let mut parsed =
        crate::diff::parse_unified("@@ -1,4 +1,4 @@\n first\n-before\n+after\n same\n last");
    let blob = |path, text: &str| {
        Some(crate::highlight::Blob::new(
            path,
            text.into(),
            crate::git::review::Retention::Session,
        ))
    };
    parsed.sources = Some(crate::diff::RevisionText {
        old: blob("old a.rs", "first\nbefore\nsame\nlast\n"),
        new: blob("src/a #.rs", "first\nafter\nsame\nlast\n"),
    });
    changes.patches[0] =
        crate::ui::SourceDocument::diff("src/a #.rs".into(), parsed, crate::ui::DiffOrigin::GitHub);
    state
}

#[test]
fn unverified_ranges_never_convert_a_line_comment_to_a_file_comment() {
    let mut state = expanded();
    Arc::make_mut(&mut state.details.as_mut().unwrap().changes).review_ranges = Arc::default();
    let draft = expanded_draft(SourceSide::After, Delivery::PublishNow);
    assert!(state.line_action(draft, None).is_err());
}

fn expanded_draft(origin: SourceSide, delivery: Delivery) -> InlineDraft {
    let mut d = InlineDraft::from_lines("src/a #.rs", 4, 2, origin);
    d.delivery = delivery;
    d.body = "Why?".into();
    d
}

#[test]
fn off_patch_direct_quotes_the_selected_revision_and_reloads_as_a_thread() {
    let state = expanded();
    for (origin, url, code) in [
        (SourceSide::After, "head/src/a%20%23.rs#L2-L4", "after"),
        (SourceSide::Before, "merge/old%20a.rs#L2-L4", "before"),
    ] {
        let mut request = write(Delivery::PublishNow);
        request.action = state
            .line_action(expanded_draft(origin, Delivery::PublishNow), None)
            .unwrap();
        let (api, calls) = fixture(vec![snapshot(&[]), json!({"id":1,"status":"201"})]);
        request.send(&api, &AtomicBool::default()).unwrap();
        let calls = calls.lock().unwrap();
        let payload = &calls[1].1;
        assert_eq!(payload["subject_type"], "file");
        assert_eq!(payload["path"], "src/a #.rs");
        assert_eq!(payload["commit_id"], "head");
        assert_eq!(payload.as_object().unwrap().len(), 4);
        let body = payload["body"].as_str().unwrap();
        assert!(body.contains(&format!("https://github.com/org/main/blob/{url}")));
        assert!(body.contains(&format!("    {code}\n    same\n    last")));
        assert!(body.contains("[Reviewable](https://github.com/LaunchPlatform/reviewable)"));
        assert!(body.contains("/issues/140)"));
        let mut pr = json!({"headRefOid":"head","baseRefOid":"base","reviewThreads":{"nodes":[
            {"id":"t","subjectType":"FILE","path":"src/a #.rs","comments":{"nodes":[
              {"id":"root","body":body,"fullDatabaseId":99,"state":"SUBMITTED"},
              {"id":"reply","body":"answer","state":"PENDING","viewerCanUpdate":true,"lastEditedAt":"2026-01-01T00:00:00Z"}]}}
        ]}});
        let read = |pr: &Value| {
            super::super::github::inline_comments(
                pr,
                "org/main",
                state.changes().unwrap(),
                &AtomicBool::default(),
                &mut crate::shell::markdown::DiagramBudget::default(),
            )
        };
        let threads = read(&pr);
        let root = &threads[0].1;
        assert_eq!(
            (root.start_line, root.end_line, root.source_side),
            (2, 4, origin)
        );
        assert_eq!(root.body, "Why?");
        assert_eq!(root.github_body.as_deref(), Some(body));
        assert_eq!(root.database_id, Some(99));
        assert_eq!(threads[1].1.root_comment_index, Some(0));
        assert_eq!(threads[1].1.body, "answer");
        assert_eq!(root.last_edited_at, None);
        assert_eq!(root.edit_id, None);
        assert_eq!(
            threads[1].1.last_edited_at.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(threads[1].1.edit_id.as_deref(), Some("reply"));
        pr["headRefOid"] = json!("new");
        assert_eq!(read(&pr)[0].1.end_line, 0);
        pr["headRefOid"] = json!("head");
        pr["reviewThreads"]["nodes"][0]["comments"]["nodes"][0]["body"] =
            json!("Plain file comment");
        assert_eq!(read(&pr)[0].1.end_line, 0);
    }
}

#[test]
fn off_patch_pending_creates_or_extends_a_file_thread_without_publishing() {
    let state = expanded();
    let mut request = write(Delivery::AddToPendingReview);
    request.action = state
        .line_action(
            expanded_draft(SourceSide::After, Delivery::AddToPendingReview),
            None,
        )
        .unwrap();
    for (responses, id) in [
        (vec![snapshot(&[]), ok(), ok()], "created"),
        (vec![snapshot(&[pending()]), ok()], "pending"),
    ] {
        let (api, calls) = fixture(responses);
        request.send(&api, &AtomicBool::default()).unwrap();
        let calls = calls.lock().unwrap();
        if id == "created" {
            assert_eq!(calls[1].1["query"], super::CREATE);
            assert_eq!(
                calls[1].1["variables"]["input"],
                json!({"pullRequestId":"pr","commitOID":"head"})
            );
        }
        let mutation = &calls.last().unwrap().1;
        assert_eq!(mutation["query"], super::THREAD);
        let input = &mutation["variables"]["input"];
        assert_eq!(input["subjectType"], "FILE");
        assert_eq!(input["pullRequestReviewId"], id);
        assert_eq!(input.as_object().unwrap().len(), 4);
        let mut batch = pending();
        batch["comments"]["nodes"][0] = json!({"path":"src/a #.rs","subjectType":"FILE","body":input["body"],"id":"c","viewerCanUpdate":true});
        let data = snapshot(&[batch]);
        let review = load(
            &api,
            "org/main",
            &data["data"]["repository"]["pullRequest"],
            &AtomicBool::default(),
            state.changes(),
        )
        .unwrap();
        assert_eq!(
            (
                review.pending_comments[0].label.as_str(),
                review.pending_comments[0].body.as_str()
            ),
            ("src/a #.rs · After L2–4", "Why?")
        );
        assert_eq!(review.snapshot.comments[0].1, input["body"]);
        let mut state = State::sample();
        state.details.as_mut().unwrap().review = review;
        for text in ["   ", "Why?"] {
            assert!(
                state
                    .comment_action(&Event::EditPending(0, text.into()))
                    .is_none()
            );
        }
        let (_, Action::Edit { replacement, .. }) = state
            .comment_action(&Event::EditPending(0, "Revised".into()))
            .unwrap()
        else {
            panic!("expected an edit");
        };
        assert_eq!(
            replacement,
            input["body"]
                .as_str()
                .unwrap()
                .replacen("Why?", "Revised", 1)
        );
    }
}

#[test]
fn disabling_file_comments_rejects_unmapped_and_partial_ranges() {
    let mut state = expanded();
    state.sync_pull_settings(&crate::settings::UserSettings {
        allow_outside_diff_file_comments: false,
        ..Default::default()
    });
    let mut draft = expanded_draft(SourceSide::After, Delivery::AddToPendingReview);
    assert!(state.line_action(draft.clone(), None).is_err());
    draft.start_line = 4;
    assert!(state.line_action(draft.clone(), None).is_err());
    draft.start_line = 2;
    draft.end_line = 3;
    assert!(matches!(
        state.line_action(draft, None),
        Ok(Action::Line(_, None))
    ));
}

#[test]
fn failed_file_thread_reuses_the_pending_review_on_retry() {
    let state = expanded();
    let mut request = write(Delivery::AddToPendingReview);
    let mut draft = expanded_draft(SourceSide::After, Delivery::AddToPendingReview);
    draft.start_line = 4;
    request.action = state.line_action(draft, None).unwrap();
    let (api, calls) = fixture(vec![
        snapshot(&[]),
        ok(),
        json!({"errors":[{"message":"Rejected"}]}),
        snapshot(&[pending()]),
        ok(),
    ]);
    assert!(request.send(&api, &AtomicBool::default()).is_err());
    request.send(&api, &AtomicBool::default()).unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 5);
    assert_eq!(calls[4].1["query"], super::THREAD);
    let input = &calls[4].1["variables"]["input"];
    assert_eq!(input["pullRequestReviewId"], "pending");
    assert_eq!(input["body"], calls[2].1["variables"]["input"]["body"]);
    assert!(input["body"].as_str().unwrap().contains("#L4)"));
}

#[test]
fn review_diagnostics_keep_coordinates_and_omit_draft_text() {
    use crate::diagnostics::CAPTURE;
    let (api, _) = fixture(vec![
        snapshot(&[]),
        json!({"status":"422","errors":[{"field":"pull_request_review_thread.line","message":"could not be resolved"}]}),
        snapshot(&[]),
        json!({"data":{"result":null}}),
        snapshot(&[pending()]),
    ]);
    CAPTURE.set(Some(Vec::new()));
    for delivery in [
        Delivery::PublishNow,
        Delivery::AddToPendingReview,
        Delivery::PublishNow,
    ] {
        assert!(write(delivery).send(&api, &AtomicBool::default()).is_err());
    }
    let lines = CAPTURE.take().unwrap();
    assert!(
        lines
            .iter()
            .all(|s| !s.contains("Why?") && !s.contains("lib.rs") && !s.contains("org/main"))
    );
    let records: Vec<Value> = lines
        .iter()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let find = |name: &str| {
        &records
            .iter()
            .find(|r| r["event"] == name)
            .expect("diagnostic")["github"]
    };
    let rejected = find("api_error");
    assert_eq!(rejected["pr"], 248);
    assert_eq!(rejected["comment"]["start_line"], 3);
    assert_eq!(rejected["comment"]["line"], 8);
    assert_eq!(rejected["comment"]["side"], "LEFT");
    assert_eq!(rejected["comment"]["inside_hunk"], true);
    assert_eq!(rejected["validation"]["message"], "unresolvable line");
    assert_eq!(
        find("missing_mutation_result")["endpoint"],
        "addPullRequestReview"
    );
    assert_eq!(
        find("pending_review_conflict")["comment"]["pending_review"],
        true
    );
}

#[test]
fn review_link_keeps_the_one_time_grant_and_summary() {
    let mut state = State::review_sample();
    state.list[0].trusted = false;
    state.one_time_access = true;
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    state.handle(Event::Summary("Unsent feedback".into()), &ctx, root);
    state.handle(Event::File(0), &ctx, root);
    state.handle(Event::OpenReview(0, false), &ctx, root);
    assert!(
        state.request_awaiting_trust.is_none(),
        "repeated the PR access prompt"
    );
    assert_eq!(state.details.unwrap().review.summary, "Unsent feedback");
}

#[test]
fn review_link_includes_file_comments_and_counts_pending_replies_once() {
    let mut batch = pending();
    batch["comments"]["nodes"][0] = json!({"id":"reply","path":"src/nav.rs","body":"agree","replyTo":{"id":"root"},"subjectType":"FILE"});
    let mut data = snapshot(&[batch]);
    data["data"]["repository"]["pullRequest"]["reviewThreads"] = json!({"nodes":[{
        "id":"thread","path":"src/nav.rs","subjectType":"FILE","line":null,
        "comments":{"nodes":[{"id":"root","body":"Whole file","state":"SUBMITTED"},
            {"id":"reply","body":"agree","state":"PENDING"}]}
    }]});
    let (api, _) = fixture(vec![data]);
    let mut state = State::sample();
    state.repo = "org/main".into();
    state.list[0].head_oid = "head".into();
    state.list[0].base_oid = "base".into();
    state.repositories = Some(Arc::new(api));
    let ctx = egui::Context::default();
    state.handle(Event::Open(0), &ctx, std::path::Path::new("."));
    for _ in 0..200 {
        state.poll_review(&ctx, &[]);
        if state.worker.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let d = state.details.unwrap();
    assert_eq!(d.review.pending_comments.len(), 1);
    assert_eq!(d.comment_index.counts.get("src/nav.rs"), Some(&2));
    assert_eq!(d.comment_index.submitted.len(), 1);
    assert_eq!(d.comment_index.submitted[0].0.line, 0);
    assert_eq!(d.comment_index.pending["reply"].file, 0);
}

#[test]
fn independent_pending_edits_start_before_polling_and_duplicates_are_ignored() {
    let mut batch = pending();
    batch["comments"]["nodes"][0]["viewerCanUpdate"] = json!(true);
    batch["comments"]["totalCount"] = json!(2);
    batch["comments"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"c2","viewerCanUpdate":true,"path":"lib.rs","line":4,"body":"second"}));
    let before = snapshot(&[batch]);
    // Both writes fail preflight independently. No refresh can start a third request.
    let (api, calls) = fixture(vec![snapshot(&[]), snapshot(&[]), snapshot(&[])]);
    let mut state = State::sample();
    state.repo = "org/main".into();
    state.list[0].head_oid = "old".into();
    state.details.as_mut().unwrap().review = load(
        &api,
        &state.repo,
        &before["data"]["repository"]["pullRequest"],
        &AtomicBool::default(),
        None,
    )
    .unwrap();
    state.repositories = Some(Arc::new(api));
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    for i in [0, 0, 1] {
        state.handle(Event::EditPending(i, "revision".into()), &ctx, root);
    }
    state.handle(Event::Summary("keep typing".into()), &ctx, root);
    wait_for_review(&mut state, &ctx);
    assert_eq!(calls.lock().unwrap().len(), 2);
    let review = state.details.unwrap().review;
    assert_eq!(review.summary, "keep typing");
    assert!(review.errors.contains_key("c1"));
    assert!(review.errors.contains_key("c2"));
}

#[test]
fn refresh_after_a_success_keeps_the_other_comments_error() {
    let mut batch = pending();
    batch["comments"]["nodes"][0]["viewerCanUpdate"] = json!(true);
    batch["comments"]["totalCount"] = json!(2);
    batch["comments"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"c2","viewerCanUpdate":true,"path":"lib.rs","line":4,"body":"second"}));
    let before = snapshot(&[batch.clone()]);
    batch["comments"]["nodes"][0]["body"] = json!("saved");
    let (api, calls) = fixture(vec![
        before.clone(),
        json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanUpdate":true,"body":"first","state":"PENDING"}}}),
        json!({"data":{"result":{"item":{"id":"c1"}}}}),
        json!({"errors":[{"message":"denied"}]}),
        snapshot(&[batch]),
    ]);
    let mut state = State::sample();
    state.repo = "org/main".into();
    state.list[0].head_oid = "head".into();
    state.list[0].base_oid = "base".into();
    state.details.as_mut().unwrap().review = load(
        &api,
        &state.repo,
        &before["data"]["repository"]["pullRequest"],
        &AtomicBool::default(),
        None,
    )
    .unwrap();
    state.repositories = Some(Arc::new(api));
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    state.handle(Event::EditPending(0, "saved".into()), &ctx, root);
    // Keep both jobs outstanding in the UI while ordering the fixture responses.
    for _ in 0..200 {
        if calls.lock().unwrap().len() == 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(calls.lock().unwrap().len(), 3);
    state.handle(Event::EditPending(1, "rejected".into()), &ctx, root);
    state.handle(Event::SubmitReview, &ctx, root);
    wait_for_review(&mut state, &ctx);
    assert_eq!(calls.lock().unwrap().len(), 5);
    let review = state.details.unwrap().review;
    assert_eq!(review.pending_comments[0].body, "saved");
    assert_eq!(review.pending_comments[1].body, "second");
    assert!(review.errors.contains_key("c2"));
    assert!(!review.errors.contains_key("c1"));
    assert!(!review.stale);
}

#[test]
fn revoking_author_trust_releases_outstanding_review_actions() {
    let mut state = State::review_sample();
    let ctx = egui::Context::default();
    state.handle(
        Event::EditPending(0, "revision".into()),
        &ctx,
        std::path::Path::new("."),
    );
    assert!(state.writing());
    state.sync_trust(&[]);
    assert!(!state.writing());
    assert!(state.number().is_none());
    assert!(!state.write_blocks(&Event::Refresh));
}

#[test]
fn discussion_after_closure() {
    for state in ["MERGED", "CLOSED"] {
        let mut page = snapshot(&[]);
        page["data"]["repository"]["pullRequest"]["state"] = json!(state);
        let cancel = AtomicBool::default();
        let mut request = write(Delivery::PublishNow);
        if let Action::Line(_, reply) = &mut request.action {
            *reply = Some(("thread".into(), Some(42)));
        }
        let (api, calls) = fixture(vec![page.clone(), json!({"id":2})]);
        request.send(&api, &cancel).unwrap();
        assert_eq!(
            calls.lock().unwrap()[1].1,
            json!({"body":"Why?", "in_reply_to":42})
        );

        for (action, query) in [
            (Action::Resolve("thread".into()), super::RESOLVE),
            (Action::Reopen("thread".into()), super::REOPEN),
        ] {
            request.action = action;
            let (api, calls) = fixture(vec![page.clone(), ok()]);
            request.send(&api, &cancel).unwrap();
            assert_eq!(calls.lock().unwrap()[1].1["query"], query);
        }

        let comment = json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanUpdate":true,
            "viewerCanDelete":true,"body":"test","state":"SUBMITTED"}}});
        let (api, calls) = fixture(vec![
            page.clone(),
            comment.clone(),
            json!({"data":{"result":{"item":{"id":"c1"}}}}),
            page.clone(),
            comment,
            json!({"data":{"result":{"clientMutationId":"c1"}}}),
        ]);
        request.action = Action::Edit {
            id: "c1".into(),
            body: "test".into(),
            state: "SUBMITTED",
            replacement: "updated".into(),
        };
        request.send(&api, &cancel).unwrap();
        request.action = Action::Delete {
            id: "c1".into(),
            body: "test".into(),
            state: "SUBMITTED",
        };
        request.send(&api, &cancel).unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls[2].1["query"], super::EDIT);
        assert_eq!(calls[5].1["query"], super::DELETE);

        let mut batch = write(Delivery::AddToPendingReview);
        let (api, calls) = fixture(vec![page.clone(), page]);
        assert!(batch.send(&api, &cancel).is_err());
        batch.action = Action::Submit(Verdict::Approve, String::new());
        assert!(batch.send(&api, &cancel).is_err());
        assert_eq!(calls.lock().unwrap().len(), 2);
    }
}

#[test]
fn discussion_after_closure_allows_pending_cleanup_but_rechecks_permissions() {
    let mut batch = pending();
    batch["comments"]["nodes"][0]["viewerCanUpdate"] = json!(true);
    batch["comments"]["nodes"][0]["viewerCanDelete"] = json!(true);
    let mut page = snapshot(&[batch]);
    page["data"]["repository"]["pullRequest"]["state"] = json!("MERGED");
    for event in [
        Event::EditPending(0, "revision".into()),
        Event::DeletePending(0),
    ] {
        let (api, calls) = fixture(vec![
            page.clone(),
            json!({"data":{"node":{"pullRequest":{"id":"pr"},"viewerCanUpdate":false,"viewerCanDelete":false,"body":"first","state":"PENDING"}}}),
        ]);
        let mut state = State::merged_sample();
        state.repo = "org/main".into();
        state.list[0].head_oid = "head".into();
        state.list[0].base_oid = "base".into();
        state.details.as_mut().unwrap().review = load(
            &api,
            &state.repo,
            &page["data"]["repository"]["pullRequest"],
            &AtomicBool::default(),
            None,
        )
        .unwrap();
        state.repositories = Some(Arc::new(api));
        let ctx = egui::Context::default();
        state.handle(event, &ctx, std::path::Path::new("."));
        wait_for_review(&mut state, &ctx);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].1["variables"]["id"], "c1");
        assert!(state.details.unwrap().review.errors["c1"].contains("permission lost"));
    }
}
