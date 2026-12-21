//! GitHub owns pending reviews. Network and JSON work runs on the PR worker.
use super::{Failure, State};
use crate::diagnostics::github::{Comment, Request as Diagnostic};
use crate::github::{Operation, Repositories};
use crate::shell::{Delivery, ReviewDraft};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum Verdict {
    #[default]
    Comment,
    Approve,
    RequestChanges,
}

impl Verdict {
    fn event(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
            Self::Approve => "APPROVE",
            Self::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

#[derive(Default, PartialEq, Eq)]
struct Snapshot {
    summary: String,
    comments: Vec<(String, String)>,
}

#[derive(Default)]
pub(super) struct Review {
    snapshot: Arc<Snapshot>,
    pub stale: bool,
    deletable: std::collections::HashSet<String>,
    pub own_pr: bool,
    pub pull_id: String,
    pub id: Option<String>,
    pub comments: Vec<(String, String)>,
    pub verdict: Verdict,
    pub summary: String,
    pub edited: bool,
    pub error: Option<String>,
}

impl Review {
    pub(super) fn delete_id(&self, index: usize) -> Option<&str> {
        let (id, _) = self.snapshot.comments.get(index)?;
        self.deletable.get(id).map(String::as_str)
    }

    pub(super) fn can_submit(&self) -> bool {
        if self.stale || (self.own_pr && self.verdict != Verdict::Comment) {
            return false;
        }
        !self.summary.trim().is_empty()
            || self.verdict == Verdict::Approve
            || (self.verdict == Verdict::Comment && !self.comments.is_empty())
    }
}

fn pending(pr: &Value) -> Option<&Value> {
    pr["pending"]["nodes"]
        .as_array()?
        .iter()
        .find(|v| v["viewerDidAuthor"] == true)
}

pub(super) fn pending_count(pr: &Value) -> usize {
    pending(pr)
        .and_then(|v| v["comments"]["totalCount"].as_u64())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_default()
}

const MORE: &str = "query($id:ID!,$after:String!){node(id:$id){... on PullRequestReview{
    comments(first:100,after:$after){pageInfo{hasNextPage endCursor}
    nodes{id viewerCanDelete path subjectType line startLine originalLine body replyTo{id} outdated}}}}}";

fn invalid() -> Failure {
    Failure::Message("Incomplete GitHub response. Refresh the pull request.".into())
}

pub(super) fn load(
    api: &Repositories,
    repo: &str,
    pr: &Value,
    cancel: &AtomicBool,
) -> Result<Review, Failure> {
    let mut review = Review {
        own_pr: pr["viewerDidAuthor"] == true,
        pull_id: pr["id"].as_str().unwrap_or_default().into(),
        ..Review::default()
    };
    let Some(node) = pending(pr) else {
        return Ok(review);
    };
    let id = node["id"].as_str().ok_or_else(invalid)?;
    review.id = Some(id.into());
    review.summary = node["body"].as_str().unwrap_or_default().into();
    let mut snapshot = Snapshot {
        summary: review.summary.clone(),
        comments: Vec::new(),
    };
    let mut page = &node["comments"];
    let mut next;
    let mut cursor = String::new();
    loop {
        for c in page["nodes"].as_array().ok_or_else(invalid)? {
            let mut label = c["path"].as_str().ok_or_else(invalid)?.to_owned();
            if let Some(line) = c["line"].as_u64().or_else(|| c["originalLine"].as_u64()) {
                let start = c["startLine"].as_u64().unwrap_or(line);

                if start == line {
                    let _ = write!(label, " · L{line}");
                } else {
                    let _ = write!(label, " · L{start}–{line}");
                }
            }
            if c["replyTo"].is_object() {
                label.push_str(" · Reply");
            }
            if c["outdated"] == true {
                label.push_str(" · Outdated");
            }
            let body = c["body"].as_str().ok_or_else(invalid)?;
            let id = c["id"].as_str().ok_or_else(invalid)?;
            if c["viewerCanDelete"] == true {
                review.deletable.insert(id.into());
            }
            snapshot.comments.push((id.into(), body.into()));
            if c["subjectType"] == "FILE"
                && let Some(anchor) =
                    super::file_comment::anchor(body, c["path"].as_str().ok_or_else(invalid)?, pr)
            {
                let side = if anchor.origin.is_base() {
                    "Original"
                } else {
                    "Current"
                };
                let _ = write!(label, " · {side} L{}", anchor.start);
                if anchor.start != anchor.end {
                    let _ = write!(label, "–{}", anchor.end);
                }
                review.comments.push((label, anchor.text.into()));
            } else {
                review.comments.push((label, body.into()));
            }
        }
        if page["pageInfo"]["hasNextPage"] != true {
            break;
        }
        let after = page["pageInfo"]["endCursor"].as_str().ok_or_else(invalid)?;
        if after == cursor || review.comments.len() >= pending_count(pr) {
            return Err(invalid());
        }
        after.clone_into(&mut cursor);
        next = api.request(
            repo,
            Operation::GraphInput(MORE, &json!({"id":id,"after":cursor})),
            cancel,
        )?;
        page = &next.data["data"]["node"]["comments"];
    }
    if review.comments.len() != pending_count(pr) {
        return Err(invalid());
    }
    review.snapshot = Arc::new(snapshot);
    Ok(review)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Line(u64),
    Thread(usize),
    DeletePending(usize),
    Verdict,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Sending,
    Refreshing,
}

pub(super) struct Write {
    repo: String,
    number: u64,
    head: String,
    base: String,
    pull_id: String,
    pending: Option<String>,
    snapshot: Arc<Snapshot>,
    action: Action,
}

enum Action {
    File(ReviewDraft, super::file_comment::Source),
    Line(ReviewDraft, Option<(String, Option<u64>)>),
    Submit(Verdict, String),
    Resolve(String),
    Reopen(String),
    Delete {
        id: String,
        body: String,
        state: &'static str,
    },
}

const CHECK_COMMENT: &str = "query($id:ID!){node(id:$id){... on PullRequestReviewComment{
    pullRequest{id} viewerCanDelete body state}}}";
const DELETE: &str = "mutation($input:DeletePullRequestReviewCommentInput!){
    result:deletePullRequestReviewComment(input:$input){clientMutationId}}";
const VERIFY: &str = "query($owner:String!,$name:String!,$number:Int!){
    repository(owner:$owner,name:$name){pullRequest(number:$number){id state headRefOid baseRefOid
    pending:reviews(first:1,states:[PENDING]){nodes{id viewerDidAuthor body comments(first:100){
        totalCount pageInfo{hasNextPage endCursor}
        nodes{id viewerCanDelete path subjectType line startLine originalLine body replyTo{id} outdated}}}}}}}";
const CHECK: &str = "query($owner:String!,$name:String!,$number:Int!){
    repository(owner:$owner,name:$name){pullRequest(number:$number){id state headRefOid baseRefOid
    pending:reviews(first:1,states:[PENDING]){nodes{id viewerDidAuthor comments(first:1){totalCount}}}}}}";
const RESOLVE: &str = "mutation($input:ResolveReviewThreadInput!){result:resolveReviewThread(input:$input){item:thread{id}}}";
const REOPEN: &str = "mutation($input:UnresolveReviewThreadInput!){result:unresolveReviewThread(input:$input){item:thread{id}}}";
const CREATE: &str = "mutation($input:AddPullRequestReviewInput!){result:addPullRequestReview(input:$input){item:pullRequestReview{id}}}";
const THREAD: &str = "mutation($input:AddPullRequestReviewThreadInput!){result:addPullRequestReviewThread(input:$input){item:thread{id}}}";
const REPLY: &str = "mutation($input:AddPullRequestReviewThreadReplyInput!){result:addPullRequestReviewThreadReply(input:$input){item:comment{id}}}";
const SUBMIT: &str = "mutation($input:SubmitPullRequestReviewInput!){result:submitPullRequestReview(input:$input){item:pullRequestReview{id}}}";

fn mutation_name(query: &str) -> &'static str {
    match query {
        CREATE => "addPullRequestReview",
        THREAD => "addPullRequestReviewThread",
        REPLY => "addPullRequestReviewThreadReply",
        SUBMIT => "submitPullRequestReview",
        RESOLVE => "resolveReviewThread",
        REOPEN => "unresolveReviewThread",
        _ => "review",
    }
}

fn line_input(d: &ReviewDraft) -> Value {
    let side = if d.lines.is_base() { "LEFT" } else { "RIGHT" };
    let mut input = json!({"body":d.body,"path":d.path,"line":d.end_line,"side":side});
    if d.start_line != d.end_line {
        input["startLine"] = json!(d.start_line);
        input["startSide"] = json!(side);
    }
    input
}

fn direct_input(
    d: &ReviewDraft,
    head: &str,
    reply: Option<&(String, Option<u64>)>,
) -> Result<Value, Failure> {
    Ok(if let Some((_, root)) = reply {
        json!({"body":d.body,"in_reply_to":root.ok_or_else(invalid)?})
    } else {
        let mut input = line_input(d);
        input["commit_id"] = json!(head);
        input["start_line"] = input["startLine"].take();
        input["start_side"] = input["startSide"].take();
        input
            .as_object_mut()
            .ok_or_else(invalid)?
            .retain(|_, v| !v.is_null());
        input
    })
}

impl Write {
    // line_action has already translated unchanged lines and routed selections
    // outside the original patch to file threads. Replies have no new range.
    fn diagnostic(&self, endpoint: &'static str, pending: Option<&str>) -> Diagnostic {
        let comment = match &self.action {
            Action::Line(d, _) | Action::File(d, _) => {
                let inside = match &self.action {
                    Action::Line(_, None) => Some(true),
                    Action::File(..) => Some(false),
                    _ => None,
                };
                let side = if d.lines.is_base() { "LEFT" } else { "RIGHT" };
                Some(Comment {
                    delivery: if d.delivery == Delivery::Publish {
                        "direct"
                    } else {
                        "queue"
                    },
                    start_line: inside.map(|_| u64::from(d.start_line)),
                    start_side: inside.map(|_| side),
                    line: inside.map(|_| u64::from(d.end_line)),
                    side: inside.map(|_| side),
                    inside_hunk: inside,
                    pending_review: Some(pending.is_some()),
                })
            }
            _ => None,
        };
        Diagnostic::with_comment(endpoint, Some(self.number), Some(&self.head), comment)
    }

    fn delete_comment(
        &self,
        api: &Repositories,
        cancel: &AtomicBool,
        id: &str,
        body: &str,
        state: &str,
    ) -> Result<(), Failure> {
        let page = api.request(
            &self.repo,
            Operation::GraphInput(CHECK_COMMENT, &json!({"id":id})),
            cancel,
        )?;
        let current = &page.data["data"]["node"];
        if current["pullRequest"]["id"] != self.pull_id
            || current["viewerCanDelete"] != true
            || current["state"] != state
            || current["body"] != body
        {
            return Err(Failure::Message(
                "Comment changed or cannot be deleted. Reload the PR.".into(),
            ));
        }
        let input = json!({"input":{"id":id,"clientMutationId":id}});
        let response = api.request(&self.repo, Operation::GraphInput(DELETE, &input), cancel)?;
        if response.data["data"]["result"]["clientMutationId"] != id {
            return Err(invalid());
        }
        Ok(())
    }

    fn checked_pull(&self, api: &Repositories, cancel: &AtomicBool) -> Result<Value, Failure> {
        // Do not approve an unseen head or submit a different pending batch.
        let mut snapshot = api.request(
            &self.repo,
            Operation::Graph(
                if matches!(self.action, Action::Submit(..)) {
                    VERIFY
                } else {
                    CHECK
                },
                Some(self.number),
            ),
            cancel,
        )?;
        let pr = snapshot.data["data"]["repository"]["pullRequest"].take();
        if pr["id"] != self.pull_id
            || pr["state"] != "OPEN"
            || pr["headRefOid"] != self.head
            || pr["baseRefOid"] != self.base
        {
            return Err(Failure::Message(
                "PR changed. Refresh and review the latest version.".into(),
            ));
        }
        Ok(pr)
    }

    fn publish(
        &self,
        api: &Repositories,
        cancel: &AtomicBool,
        body: &Value,
    ) -> Result<(), Failure> {
        let response = api.request_with(
            &self.repo,
            Operation::LineComment(self.number, body),
            cancel,
            self.diagnostic("pulls.comments.create", None),
        )?;
        response.data["id"].as_u64().map(|_| ()).ok_or_else(invalid)
    }

    pub(super) fn send(&self, api: &Repositories, cancel: &AtomicBool) -> Result<(), Failure> {
        let pr = self.checked_pull(api, cancel)?;
        let existing = pending(&pr).and_then(|p| p["id"].as_str());
        if let Action::Line(d, _) | Action::File(d, _) = &self.action
            && d.delivery == Delivery::Publish
            && existing.is_some()
        {
            self.diagnostic("review.preflight", existing)
                .failed("pending_review_conflict");
            return Err(crate::github::Error::PendingReview.into());
        }
        if let Action::Line(d, reply) = &self.action
            && d.delivery == Delivery::Publish
        {
            return self.publish(api, cancel, &direct_input(d, &self.head, reply.as_ref())?);
        }
        let mutation = |query, input: Value| -> Result<String, Failure> {
            let page = api.request_with(
                &self.repo,
                Operation::GraphInput(query, &json!({"input":input})),
                cancel,
                self.diagnostic(mutation_name(query), existing),
            )?;
            page.data["data"]["result"]["item"]["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(invalid)
        };
        let mut create = json!({"pullRequestId":self.pull_id,"commitOID":self.head});
        match &self.action {
            Action::Delete { id, body, state } => {
                return self.delete_comment(api, cancel, id, body, state);
            }
            Action::Resolve(thread) => {
                mutation(RESOLVE, json!({"threadId":thread}))?;
            }
            Action::Reopen(thread) => {
                mutation(REOPEN, json!({"threadId":thread}))?;
            }
            Action::Submit(verdict, body) => {
                if self.pending.as_deref() != existing
                    || load(api, &self.repo, &pr, cancel)?.snapshot != self.snapshot
                {
                    return Err(Failure::Message(
                        "Pending review changed. Reopen the PR before submitting.".into(),
                    ));
                }
                let mut input = json!({"event":verdict.event()});
                if !body.trim().is_empty() || !self.snapshot.summary.is_empty() {
                    input["body"] = json!(body);
                }
                if let Some(id) = existing {
                    input["pullRequestReviewId"] = json!(id);
                    mutation(SUBMIT, input)?;
                } else {
                    create["event"] = json!(verdict.event());
                    create["body"] = json!(body);
                    mutation(CREATE, create)?;
                }
            }
            Action::File(d, source) => {
                let body = source.body(d, &self.repo, &self.head, &self.base)?;
                if d.delivery == Delivery::Publish {
                    let payload = json!({
                        "body": body, "path": d.path, "commit_id": self.head, "subject_type": "file"
                    });
                    return self.publish(api, cancel, &payload);
                }
                // DraftPullRequestReviewThread has no subjectType. Create a pending
                // review first when necessary, then attach the FILE thread.
                let review = match existing {
                    Some(id) => id.to_owned(),
                    None => mutation(CREATE, create)?,
                };
                mutation(
                    THREAD,
                    json!({"pullRequestReviewId":review,"body":body,"path":d.path,"subjectType":"FILE"}),
                )?;
            }
            Action::Line(d, Some((thread, _))) => {
                let review = match existing {
                    Some(id) => id.to_owned(),
                    None => mutation(CREATE, create)?,
                };
                mutation(
                    REPLY,
                    json!({"pullRequestReviewId":review,"pullRequestReviewThreadId":thread,"body":d.body}),
                )?;
            }
            Action::Line(d, None) => {
                let mut input = line_input(d);
                if let Some(id) = existing {
                    input["pullRequestReviewId"] = json!(id);
                    mutation(THREAD, input)?;
                } else {
                    create["threads"] = json!([input]);
                    mutation(CREATE, create)?;
                }
            }
        }
        Ok(())
    }
}

impl State {
    fn thread_action(&self, index: usize) -> Option<Action> {
        let pull = self.current()?;
        let details = self.details.as_ref()?;
        let viewer = self.viewer.borrow();
        let comment = viewer.thread(index)?;
        if viewer.pull != pull.number
            || !comment.submitted
            || !comment.can_toggle
            || comment.thread_id.is_empty()
            || self
                .file
                .and_then(|i| details.changes.files.get(i))
                .is_none_or(|f| f.path != comment.path)
        {
            return None;
        }
        let action = if comment.resolved {
            Action::Reopen(comment.thread_id.clone())
        } else {
            Action::Resolve(comment.thread_id.clone())
        };
        Some(action)
    }

    fn delete_action(&self, event: &super::Event) -> Option<(Kind, Action)> {
        let details = self.details.as_ref()?;
        let (kind, id, body, state) = match event {
            super::Event::DeletePending(i) => (
                Kind::DeletePending(*i),
                details.review.delete_id(*i)?.to_owned(),
                details.review.snapshot.comments.get(*i)?.1.clone(),
                "PENDING",
            ),
            super::Event::DeleteInline(i)
                if self.commit.is_none() && self.browser.target.is_none() =>
            {
                let viewer = self.viewer.borrow();
                let c = viewer.thread(*i)?;
                if viewer.pull != self.current()?.number
                    || details.changes.files.get(self.file?)?.path != c.path
                {
                    return None;
                }
                (
                    Kind::Thread(c.reply_to.unwrap_or(*i)),
                    c.delete_id.clone()?,
                    c.github_body.as_ref().unwrap_or(&c.body).clone(),
                    if c.submitted { "SUBMITTED" } else { "PENDING" },
                )
            }
            _ => return None,
        };
        Some((kind, Action::Delete { id, body, state }))
    }

    fn line_action(
        &self,
        mut draft: ReviewDraft,
        root: Option<&crate::shell::ReviewComment>,
    ) -> Result<Action, Delivery> {
        let stale = || Delivery::Failed("Selection changed. Reopen the PR.".into());
        let changes = &self.details.as_ref().ok_or_else(stale)?.changes;
        let i = self.file.ok_or_else(stale)?;
        if self.number() != Some(self.viewer.borrow().pull)
            || draft.body.trim().is_empty()
            || changes.files.get(i).is_none_or(|f| f.path != draft.path)
        {
            return Err(stale());
        }
        let reply = if draft.reply_to.is_some() {
            let c = root
                .filter(|c| c.path == draft.path && !c.thread_id.is_empty())
                .ok_or_else(|| {
                    Delivery::Failed("Thread no longer available. Refresh the PR.".into())
                })?;
            Some((c.thread_id.clone(), c.database_id))
        } else if changes.review_ranges.get().is_none() {
            return Err(Delivery::Failed(
                "Wait for GitHub comment ranges or retry loading them.".into(),
            ));
        } else if changes.outside_patch(i, &draft) {
            if self.file_comments == super::file_comment::Policy::RequireHunk {
                return Err(Delivery::Failed(
                    "Select lines within one GitHub diff hunk before sending.".into(),
                ));
            }
            let source = super::file_comment::Source::new(changes, i, &draft)?;
            return Ok(Action::File(draft, source));
        } else {
            changes.review_target(i, &mut draft);
            None
        };
        Ok(Action::Line(draft, reply))
    }

    pub(super) fn send_review(&mut self, ctx: &egui::Context, event: &super::Event) {
        let Some(pull) = self.current() else { return };
        let Some(details) = self.details.as_ref() else {
            return;
        };
        if !pull.trusted && !self.approved_once
            || self.pending_review.is_some()
            || details.review.stale
            || !pull.status.is_open()
        {
            return;
        }
        let review = &details.review;
        let (kind, action) = match event {
            super::Event::DeletePending(_) | super::Event::DeleteInline(_) => {
                let Some(delete) = self.delete_action(event) else {
                    return;
                };
                delete
            }
            super::Event::SubmitReview if review.can_submit() => (
                Kind::Verdict,
                Action::Submit(review.verdict, review.summary.clone()),
            ),
            super::Event::ToggleThread(index)
                if self.commit.is_none() && self.browser.target.is_none() =>
            {
                let Some(action) = self.thread_action(*index) else {
                    return;
                };
                (Kind::Thread(*index), action)
            }
            super::Event::SendLine if self.commit.is_none() && self.browser.target.is_none() => {
                let viewer = self.viewer.borrow();
                let Some((draft, root)) = viewer.outgoing() else {
                    return;
                };
                let editor = draft.editor;
                let result = self.line_action(draft.clone(), root);
                drop(viewer);
                match result {
                    Ok(action) => (Kind::Line(editor), action),
                    Err(error) => {
                        self.viewer.get_mut().delivery(editor, Some(error));
                        return;
                    }
                }
            }
            _ => return,
        };
        let write = Write {
            repo: self.repo.clone(),
            number: pull.number,
            head: pull.head.clone(),
            base: pull.base_oid.clone(),
            pull_id: review.pull_id.clone(),
            pending: review.id.clone(),
            snapshot: Arc::clone(&review.snapshot),
            action,
        };
        if let Kind::Thread(index) = kind {
            self.viewer.get_mut().thread_delivery(Some(index), None);
        }
        if let Kind::Line(editor) = kind {
            self.viewer
                .get_mut()
                .delivery(editor, Some(Delivery::Sending));
        }
        if let Some(d) = &mut self.details {
            d.review.error = None;
        }
        self.review_write = Some(kind);
        self.start(ctx, super::Request::Review(Box::new(write)));
        if self.worker.is_none() {
            self.finish_write(Some("Could not start GitHub request. Retry.".into()));
        }
    }

    pub(super) fn finish_write(&mut self, error: Option<String>) {
        match self.review_write.take() {
            Some(Kind::Thread(index)) => self
                .viewer
                .get_mut()
                .thread_delivery(None, error.map(|msg| (index, msg))),
            Some(Kind::Line(editor)) => self
                .viewer
                .get_mut()
                .delivery(editor, error.map(Delivery::Failed)),
            Some(Kind::DeletePending(_)) => {
                if let Some(d) = &mut self.details {
                    d.review.error = error;
                }
            }
            Some(Kind::Verdict) => {
                if let Some(d) = &mut self.details {
                    if error.is_none() {
                        d.review = Review::default();
                    }
                    d.review.error = error;
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
