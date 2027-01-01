//! GitHub owns pending reviews. Network and JSON work runs on the PR worker.
use super::{Failure, PullStatus, State};
use crate::diagnostics::github::{Comment, Request as Diagnostic};
use crate::github::{Operation, Repositories};
use crate::shell::{Delivery, InlineDraft};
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

#[derive(Clone, Default, PartialEq, Eq)]
struct PendingReviewSnapshot {
    summary: String,
    comments: Vec<(String, String)>,
}

#[derive(Default)]
pub(super) struct PrReviewState {
    snapshot: Arc<PendingReviewSnapshot>,
    pub stale: bool,
    editable: std::collections::HashSet<String>,
    pub(super) editors: std::cell::RefCell<
        std::collections::HashMap<String, crate::ui::inline_annotations::CommentEditor>,
    >,
    pub(super) errors: std::collections::HashMap<String, String>,
    deletable: std::collections::HashSet<String>,
    pub own_pr: bool,
    pub pull_id: String,
    pub pending_review_id: Option<String>,
    pub pending_comments: Vec<PendingComment>,
    pub verdict: Verdict,
    pub summary: String,
    pub attribution: Option<bool>,
    pub edited: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) struct PendingComment {
    pub id: String,
    pub path: String,
    pub label: String,
    pub body: String,
    pub outdated: bool,
}

pub(super) struct CommentLocation {
    pub id: String,
    pub file: usize,
    pub line: u32,
    pub source_side: crate::diff::SourceSide,
}

#[derive(Default)]
pub(super) struct CommentIndex {
    pub counts: std::collections::HashMap<String, usize>,
    pub pending: std::collections::HashMap<String, CommentLocation>,
    pub submitted: Vec<(CommentLocation, String, String)>,
}

fn preview(author: &str, body: &str) -> String {
    let line = body
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect::<String>();
    format!("{author}  {line}")
}

impl CommentIndex {
    pub(super) fn build(
        files: &[crate::git::ChangedFile],
        incoming: &[(String, crate::shell::ReviewComment)],
        pending: &[PendingComment],
    ) -> Self {
        let mut index = Self::default();
        let paths: std::collections::HashMap<_, _> = files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i))
            .collect();
        for (id, comment) in incoming {
            let Some(&file) = paths.get(comment.path.as_str()) else {
                continue;
            };
            let location = CommentLocation {
                id: id.clone(),
                file,
                line: comment.end_line,
                source_side: comment.source_side,
            };
            *index.counts.entry(comment.path.clone()).or_default() += 1;
            if comment.submitted {
                let side = if comment.source_side.is_before() {
                    "Before "
                } else {
                    "After "
                };
                let label = if comment.end_line == 0 {
                    format!("{} · File", comment.path)
                } else {
                    format!("{} · {side}L{}", comment.path, comment.end_line)
                };
                let preview = preview(&comment.author, &comment.body);
                index.submitted.push((location, label, preview));
            } else {
                index.pending.insert(id.clone(), location);
            }
        }
        // The pending review is paginated independently of the thread list.
        // Without a thread's diff side, only the file is a safe destination.
        for comment in pending {
            if !comment.outdated
                && !index.pending.contains_key(&comment.id)
                && let Some(&file) = paths.get(comment.path.as_str())
            {
                *index.counts.entry(comment.path.clone()).or_default() += 1;
                index.pending.insert(
                    comment.id.clone(),
                    CommentLocation {
                        id: comment.id.clone(),
                        file,
                        line: 0,
                        source_side: crate::diff::SourceSide::After,
                    },
                );
            }
        }
        index
    }
}

impl PrReviewState {
    #[cfg(any(test, feature = "storybook"))]
    pub(super) fn sample_permissions(&mut self) {
        for (index, comment) in self.pending_comments.iter().enumerate() {
            let body = &comment.body;
            let id = format!("sample-{index}");
            self.editable.insert(id.clone());
            Arc::make_mut(&mut self.snapshot)
                .comments
                .push((id, body.clone()));
        }
    }

    pub(super) fn edit_id(&self, index: usize) -> Option<&str> {
        let (id, _) = self.snapshot.comments.get(index)?;
        self.editable.get(id).map(String::as_str)
    }

    pub(super) fn delete_id(&self, index: usize) -> Option<&str> {
        let (id, _) = self.snapshot.comments.get(index)?;
        self.deletable.get(id).map(String::as_str)
    }

    pub(super) fn restore_edits(&mut self, previous: &mut Self) {
        let editors = previous.editors.get_mut();
        for comment in &self.pending_comments {
            if let Some(editor) = editors.remove(&comment.id)
                && self.editable.contains(&comment.id)
                && editor.unchanged(&comment.body)
            {
                self.editors.get_mut().insert(comment.id.clone(), editor);
            }
            if let Some(error) = previous.errors.remove(&comment.id) {
                self.errors.insert(comment.id.clone(), error);
            }
        }
        // The first pending comment assigns a GitHub review ID.
        if previous.pending_review_id.is_none()
            || previous.pending_review_id == self.pending_review_id
        {
            self.attribution = previous.attribution;
        }
        self.error = previous.error.take();
    }

    pub(super) fn can_submit(&self) -> bool {
        if self.stale
            || !self.editors.borrow().is_empty()
            || (self.own_pr && self.verdict != Verdict::Comment)
        {
            return false;
        }
        !self.summary.trim().is_empty()
            || self.verdict == Verdict::Approve
            || (self.verdict == Verdict::Comment && !self.pending_comments.is_empty())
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
    nodes{id viewerCanUpdate lastEditedAt viewerCanDelete path subjectType line startLine originalLine body replyTo{id} outdated}}}}}";

fn invalid() -> Failure {
    Failure::Message("Incomplete GitHub response. Refresh the pull request.".into())
}

fn pending_label(c: &Value, path: &str) -> String {
    let mut label = path.to_owned();
    let file = c["subjectType"] == "FILE";
    if !file && let Some(line) = c["line"].as_u64().or_else(|| c["originalLine"].as_u64()) {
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
    if !file && c["outdated"] == true {
        label.push_str(" · Outdated");
    }
    if c["lastEditedAt"].is_string() {
        label.push_str(" · edited");
    }
    label
}

pub(super) fn load(
    api: &Repositories,
    repo: &str,
    pr: &Value,
    cancel: &AtomicBool,
    changes: Option<&super::Changes>,
) -> Result<PrReviewState, Failure> {
    let mut review = PrReviewState {
        own_pr: pr["viewerDidAuthor"] == true,
        pull_id: pr["id"].as_str().unwrap_or_default().into(),
        ..PrReviewState::default()
    };
    let Some(node) = pending(pr) else {
        return Ok(review);
    };
    let id = node["id"].as_str().ok_or_else(invalid)?;
    review.pending_review_id = Some(id.into());
    review.summary = node["body"].as_str().unwrap_or_default().into();
    let mut snapshot = PendingReviewSnapshot {
        summary: review.summary.clone(),
        comments: Vec::new(),
    };
    let mut page = &node["comments"];
    let mut next;
    let mut cursor = String::new();
    loop {
        for c in page["nodes"].as_array().ok_or_else(invalid)? {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(invalid());
            }
            let path = c["path"].as_str().ok_or_else(invalid)?;
            let file = c["subjectType"] == "FILE";
            let mut label = pending_label(c, path);
            let body = c["body"].as_str().ok_or_else(invalid)?;
            let id = c["id"].as_str().ok_or_else(invalid)?;
            if c["viewerCanUpdate"] == true {
                review.editable.insert(id.into());
            }
            if c["viewerCanDelete"] == true {
                review.deletable.insert(id.into());
            }
            snapshot.comments.push((id.into(), body.into()));
            let path = changes.filter(|_| file).map_or(path, |changes| {
                super::file_comment::current_path(path, changes)
            });
            let anchor = if file
                && !c["replyTo"].is_object()
                && let Some(changes) = changes
            {
                super::file_comment::anchor(body, path, pr, repo, changes)
            } else {
                None
            };
            let text = if let Some(anchor) = anchor.as_ref().filter(|a| a.end != 0) {
                let side = if anchor.origin.is_before() {
                    "Before"
                } else {
                    "After"
                };
                let _ = write!(label, " · {side} L{}", anchor.start);
                if anchor.start != anchor.end {
                    let _ = write!(label, "–{}", anchor.end);
                }
                anchor.text
            } else {
                if file {
                    label.push_str(" · File");
                    if anchor.is_some() || c["outdated"] == true {
                        label.push_str(" · Outdated");
                    }
                }
                body
            };
            review.pending_comments.push(PendingComment {
                id: id.into(),
                path: path.into(),
                label,
                body: text.into(),
                outdated: !file && c["outdated"] == true,
            });
        }
        if page["pageInfo"]["hasNextPage"] != true {
            break;
        }
        let after = page["pageInfo"]["endCursor"].as_str().ok_or_else(invalid)?;
        if after == cursor || review.pending_comments.len() >= pending_count(pr) {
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
    if review.pending_comments.len() != pending_count(pr) {
        return Err(invalid());
    }
    review.snapshot = Arc::new(snapshot);
    Ok(review)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Line(u64),
    Thread(usize),
    Pending(usize),
    Discussion,
    Verdict,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Sending,
    Refreshing,
}

// Successful writes keep their targets reserved until a single authoritative
// refresh replaces the old snapshot. Failed targets are released immediately.
pub(super) struct Job {
    kind: Kind,
    comparison_key: (u64, String, String),
    root: Option<usize>,
    comment: Option<String>,
    blocks_submission: bool,
    creating: bool,
    worker: Option<super::Worker<Result<super::Response, Failure>>>,
}

pub(super) struct ReviewWrite {
    repo: String,
    number: u64,
    head: String,
    base: String,
    pull_id: String,
    pending_review_id: Option<String>,
    snapshot: Arc<PendingReviewSnapshot>,
    action: Action,
}

enum Action {
    File(InlineDraft, super::file_comment::Source),
    Line(InlineDraft, Option<(String, Option<u64>)>),
    Submit(Verdict, String),
    Resolve(String),
    Reopen(String),
    Edit {
        id: String,
        body: String,
        state: &'static str,
        replacement: String,
    },
    Delete {
        id: String,
        body: String,
        state: &'static str,
    },
}

impl Action {
    fn allowed_on(&self, status: PullStatus) -> bool {
        match status {
            PullStatus::Open | PullStatus::Draft => true,
            PullStatus::Unavailable => false,
            PullStatus::Merged | PullStatus::Closed => match self {
                Self::Submit(..) => false,
                Self::File(d, _) | Self::Line(d, _) => d.delivery == Delivery::PublishNow,
                Self::Edit { .. } | Self::Delete { .. } | Self::Resolve(_) | Self::Reopen(_) => {
                    true
                }
            },
        }
    }

    fn edit(id: &str, body: &str, state: &'static str, visible: &str, text: &str) -> Option<Self> {
        if text.trim().is_empty() || text == visible {
            return None;
        }
        // Keep Reviewable's range marker, link and quoted source intact.
        let suffix = body.strip_prefix(visible)?;
        Some(Self::Edit {
            id: id.into(),
            body: body.into(),
            state,
            replacement: format!("{text}{suffix}"),
        })
    }
}

const CHECK_COMMENT: &str = "query($id:ID!){node(id:$id){... on PullRequestReviewComment{
    pullRequest{id} viewerCanUpdate viewerCanDelete body state}}}";
const EDIT: &str = "mutation($input:UpdatePullRequestReviewCommentInput!){
    result:updatePullRequestReviewComment(input:$input){item:pullRequestReviewComment{id}}}";
const DELETE: &str = "mutation($input:DeletePullRequestReviewCommentInput!){
    result:deletePullRequestReviewComment(input:$input){clientMutationId}}";
const VERIFY: &str = "query($owner:String!,$name:String!,$number:Int!){
    repository(owner:$owner,name:$name){pullRequest(number:$number){id state headRefOid baseRefOid
    pending:reviews(first:1,states:[PENDING]){nodes{id viewerDidAuthor body comments(first:100){
        totalCount pageInfo{hasNextPage endCursor}
        nodes{id viewerCanUpdate lastEditedAt viewerCanDelete path subjectType line startLine originalLine body replyTo{id} outdated}}}}}}}";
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
        EDIT => "updatePullRequestReviewComment",
        CREATE => "addPullRequestReview",
        THREAD => "addPullRequestReviewThread",
        REPLY => "addPullRequestReviewThreadReply",
        SUBMIT => "submitPullRequestReview",
        RESOLVE => "resolveReviewThread",
        REOPEN => "unresolveReviewThread",
        _ => "review",
    }
}

fn line_input(d: &InlineDraft) -> Value {
    let side = if d.source_side.is_before() {
        "LEFT"
    } else {
        "RIGHT"
    };
    let mut input = json!({"body":d.body,"path":d.path,"line":d.end_line,"side":side});
    if d.start_line != d.end_line {
        input["startLine"] = json!(d.start_line);
        input["startSide"] = json!(side);
    }
    input
}

fn direct_input(
    d: &InlineDraft,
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

impl ReviewWrite {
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
                let side = if d.source_side.is_before() {
                    "LEFT"
                } else {
                    "RIGHT"
                };
                Some(Comment {
                    delivery: if d.delivery == Delivery::PublishNow {
                        "publish_now"
                    } else {
                        "add_to_pending_review"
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

    fn check_comment(
        &self,
        api: &Repositories,
        cancel: &AtomicBool,
        id: &str,
        body: &str,
        state: &str,
        permission: &str,
    ) -> Result<(), Failure> {
        let page = api.request(
            &self.repo,
            Operation::GraphInput(CHECK_COMMENT, &json!({"id":id})),
            cancel,
        )?;
        let current = &page.data["data"]["node"];
        if current["pullRequest"]["id"] != self.pull_id
            || current[permission] != true
            || current["state"] != state
            || current["body"] != body
        {
            return Err(Failure::Message(
                "Comment changed or permission lost. Reload the PR.".into(),
            ));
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
            || !self.action.allowed_on(PullStatus::from_state(
                pr["state"].as_str().unwrap_or_default(),
            ))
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
            && d.delivery == Delivery::PublishNow
            && existing.is_some()
        {
            self.diagnostic("review.preflight", existing)
                .failed("pending_review_conflict");
            if pr["state"] != "OPEN" {
                return Err(Failure::Message(
                    "A pending GitHub review blocks immediate publication. Check it on GitHub, then reload the PR.".into(),
                ));
            }
            return Err(crate::github::Error::PendingReview.into());
        }
        if let Action::Line(d, reply) = &self.action
            && d.delivery == Delivery::PublishNow
        {
            return self.publish(api, cancel, &direct_input(d, &self.head, reply.as_ref())?);
        }
        if matches!(self.action, Action::Submit(..))
            && (self.pending_review_id.as_deref() != existing
                || load(api, &self.repo, &pr, cancel, None)?.snapshot != self.snapshot)
        {
            return Err(Failure::Message(
                "Pending GitHub review changed. Reopen the PR before submitting.".into(),
            ));
        }
        self.send_action(api, cancel, existing)
    }

    fn send_action(
        &self,
        api: &Repositories,
        cancel: &AtomicBool,
        existing: Option<&str>,
    ) -> Result<(), Failure> {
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
                self.check_comment(api, cancel, id, body, state, "viewerCanDelete")?;
                let input = json!({"input":{"id":id,"clientMutationId":id}});
                let response =
                    api.request(&self.repo, Operation::GraphInput(DELETE, &input), cancel)?;
                if response.data["data"]["result"]["clientMutationId"] != *id {
                    return Err(invalid());
                }
            }
            Action::Edit {
                id,
                body,
                state,
                replacement,
            } => {
                self.check_comment(api, cancel, id, body, state, "viewerCanUpdate")?;
                let input = json!({"pullRequestReviewCommentId": id, "body": replacement});
                if mutation(EDIT, input)? != *id {
                    return Err(invalid());
                }
            }
            Action::Resolve(thread) => {
                mutation(RESOLVE, json!({"threadId":thread}))?;
            }
            Action::Reopen(thread) => {
                mutation(REOPEN, json!({"threadId":thread}))?;
            }
            Action::Submit(verdict, body) => {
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
                if d.delivery == Delivery::PublishNow {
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
            || comment.github_thread_id.is_empty()
            || self
                .file
                .and_then(|i| details.changes.files.get(i))
                .is_none_or(|f| f.path != comment.path)
        {
            return None;
        }
        let action = if comment.resolved {
            Action::Reopen(comment.github_thread_id.clone())
        } else {
            Action::Resolve(comment.github_thread_id.clone())
        };
        Some(action)
    }

    fn comment_action(&self, event: &super::Event) -> Option<(Kind, Action)> {
        use super::Event;
        let details = self.details.as_ref()?;
        let review = &details.review;
        match event {
            Event::DeletePending(i) | Event::EditPending(i, _) => {
                let body = &review.snapshot.comments.get(*i)?.1;
                let action = match event {
                    Event::EditPending(_, text) => Action::edit(
                        review.edit_id(*i)?,
                        body,
                        "PENDING",
                        &review.pending_comments.get(*i)?.body,
                        text,
                    )?,
                    _ => Action::Delete {
                        id: review.delete_id(*i)?.into(),
                        body: body.clone(),
                        state: "PENDING",
                    },
                };
                Some((Kind::Pending(*i), action))
            }
            Event::DeleteInline(i) | Event::EditInline(i, _)
                if self.commit.is_none() && self.browser.target.is_none() =>
            {
                let viewer = self.viewer.borrow();
                let c = viewer.thread(*i)?;
                if viewer.pull != self.current()?.number
                    || details.changes.files.get(self.file?)?.path != c.path
                {
                    return None;
                }
                let body = c.github_body.as_ref().unwrap_or(&c.body);
                let state = if c.submitted { "SUBMITTED" } else { "PENDING" };
                let action = match event {
                    Event::EditInline(_, text) => {
                        Action::edit(c.edit_id.as_deref()?, body, state, &c.body, text)?
                    }
                    _ => Action::Delete {
                        id: c.delete_id.clone()?,
                        body: body.clone(),
                        state,
                    },
                };
                Some((Kind::Thread(c.root_comment_index.unwrap_or(*i)), action))
            }
            _ => None,
        }
    }

    fn line_action(
        &self,
        mut draft: InlineDraft,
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
        let reply = if draft.root_comment_index.is_some() {
            let c = root
                .filter(|c| c.path == draft.path && !c.github_thread_id.is_empty())
                .ok_or_else(|| {
                    Delivery::Failed("Thread no longer available. Refresh the PR.".into())
                })?;
            Some((c.github_thread_id.clone(), c.database_id))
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
            changes.remap_unchanged_lines_to_after(i, &mut draft);
            None
        };
        Ok(Action::Line(draft, reply))
    }

    pub(super) fn includes_attribution(&self, review: &PrReviewState) -> bool {
        review.attribution.unwrap_or(
            self.github_review_attribution == crate::settings::GithubReviewAttribution::Include,
        )
    }

    fn submission_body(&self, review: &PrReviewState) -> String {
        const FOOTER: &str = concat!(
            "Reviewed with [Reviewable](",
            env!("CARGO_PKG_REPOSITORY"),
            ")"
        );
        if !self.includes_attribution(review) {
            return review.summary.clone();
        }
        if review.summary.trim().is_empty() {
            return FOOTER.to_owned();
        }
        format!("{}\n\n---\n\n{FOOTER}", review.summary)
    }

    pub(super) fn send_review(&mut self, ctx: &egui::Context, event: &super::Event) {
        let Some(pull) = self.current() else { return };
        let Some(details) = self.details.as_ref() else {
            return;
        };
        if !pull.trusted && !self.one_time_access
            || self.request_awaiting_trust.is_some()
            || details.review.stale
        {
            return;
        }
        let review = &details.review;
        let (kind, action) = match event {
            super::Event::DeletePending(_)
            | super::Event::DeleteInline(_)
            | super::Event::EditPending(..)
            | super::Event::EditInline(..) => {
                let Some(action) = self.comment_action(event) else {
                    return;
                };
                action
            }
            super::Event::SubmitReview if review.can_submit() => (
                Kind::Verdict,
                Action::Submit(review.verdict, self.submission_body(review)),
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
        if !action.allowed_on(pull.status) {
            return;
        }
        let write = ReviewWrite {
            repo: self.repo.clone(),
            number: pull.number,
            head: pull.head_oid.clone(),
            base: pull.base_oid.clone(),
            pull_id: review.pull_id.clone(),
            pending_review_id: review.pending_review_id.clone(),
            snapshot: Arc::clone(&review.snapshot),
            action,
        };
        self.start_write(ctx, kind, super::Request::WriteReview(Box::new(write)));
    }

    pub(super) fn sending(&self, kind: Kind) -> bool {
        self.writes.iter().any(|job| job.kind == kind)
    }

    pub(super) fn pending_busy(&self, id: &str) -> bool {
        self.writes.iter().any(|job| {
            job.kind == Kind::Verdict
                || job.comment.as_deref() == Some(id)
                || job.root.is_some()
                    && self.viewer.borrow().comment_root(&job.comparison_key, id) == job.root
        })
    }

    pub(super) fn batch_busy(&self) -> bool {
        self.writes.iter().any(|job| job.blocks_submission)
    }

    pub(super) fn start_write(&mut self, ctx: &egui::Context, kind: Kind, request: super::Request) {
        let (Some(pull), Some(details)) = (self.current(), self.details.as_ref()) else {
            return;
        };
        if !pull.trusted && !self.one_time_access || self.sending(kind) {
            return;
        }
        let revisions = &details.changes.revisions;
        let comparison_key = (
            pull.number,
            revisions.before_oid.clone(),
            revisions.after_oid.clone(),
        );
        let (comment, blocks_submission) = match &request {
            super::Request::WriteReview(write) => match &write.action {
                Action::Edit { id, state, .. } | Action::Delete { id, state, .. } => {
                    (Some(id.clone()), *state == "PENDING")
                }
                Action::Line(..) | Action::File(..) | Action::Submit(..) => (None, true),
                _ => (None, false),
            },
            _ => (None, false),
        };
        let creating = matches!(&request, super::Request::WriteReview(write)
            if write.pending_review_id.is_none() && matches!(&write.action, Action::Line(d,_) | Action::File(d,_) if d.delivery == Delivery::AddToPendingReview));
        let root = match kind {
            Kind::Thread(i) => Some(i),
            Kind::Pending(_) => comment
                .as_ref()
                .and_then(|id| self.viewer.borrow().comment_root(&comparison_key, id)),
            Kind::Line(_) => self
                .viewer
                .borrow()
                .outgoing()
                .and_then(|(draft, _)| draft.root_comment_index),
            _ => None,
        };
        if (kind == Kind::Verdict && self.batch_busy())
            || (blocks_submission && self.sending(Kind::Verdict))
            || (creating && self.writes.iter().any(|job| job.creating))
            || self.writes.iter().any(|job| {
                (root.is_some() && job.root == root)
                    || (comment.is_some() && job.comment == comment)
            })
        {
            if let Kind::Line(editor) = kind {
                self.viewer.get_mut().delivery(
                    editor,
                    Some(Delivery::Failed(
                        "A related GitHub request is in progress. Retry when it finishes.".into(),
                    )),
                );
            }
            return;
        }
        let api = self.repositories.clone();
        let worker = super::Worker::start("github-write", ctx.clone(), move |cancel| {
            super::github::execute(api.as_ref(), request, cancel)
        });
        let mut job = Job {
            kind,
            comparison_key,
            root,
            comment,
            blocks_submission,
            creating,
            worker: None,
        };
        match worker {
            Ok(worker) => job.worker = Some(worker),
            Err(error) => {
                self.finish_write(job, Some(error.to_string()));
                return;
            }
        }
        // A details read started before this write cannot represent its result.
        // Dropping its receiver cancels that generation, never another write.
        self.worker = None;
        self.phases = None;
        self.review_stage = Stage::Sending;
        self.generation += 1;
        self.writing = true;
        if let Some(index) = root {
            self.viewer.get_mut().thread_delivery(
                &job.comparison_key,
                index,
                Some(Delivery::Sending),
            );
        }
        if let Kind::Line(editor) = kind {
            self.viewer
                .get_mut()
                .delivery(editor, Some(Delivery::Sending));
        }
        if let Some(d) = &mut self.details {
            if let Some(id) = &job.comment {
                d.review.errors.remove(id);
            }
            if kind == Kind::Discussion {
                d.discussion_error = None;
            }
            if kind == Kind::Verdict {
                d.review.error = None;
            }
        }
        self.writes.push(job);
    }

    pub(super) fn poll_writes(
        &mut self,
        ctx: &egui::Context,
        grants: &[crate::settings::PrAuthor],
    ) {
        if self.writes.is_empty() || self.review_stage == Stage::Refreshing {
            return;
        }
        for mut job in std::mem::take(&mut self.writes) {
            let Some(reply) = super::Worker::poll(&mut job.worker) else {
                self.writes.push(job);
                continue;
            };
            let result =
                reply.unwrap_or_else(|_| Err(Failure::Message("GitHub worker stopped.".into())));
            match result {
                Ok(super::Response::Reviewed) => self.writes.push(job),
                Ok(response) => self.apply_response(ctx, grants, Ok(response)),
                Err(failure) => {
                    let message = match failure {
                        Failure::Message(text) => text,
                        _ => "GitHub access expired. Sign in and retry.".into(),
                    };
                    self.finish_write(job, Some(message));
                }
            }
        }
        if self.writes.is_empty() {
            self.writing = false;
        } else if self.writes.iter().all(|job| job.worker.is_none()) {
            self.refresh_after_review(ctx);
        }
    }

    pub(super) fn finish_writes(&mut self) {
        for job in std::mem::take(&mut self.writes) {
            self.finish_write(job, None);
        }
    }

    fn finish_write(&mut self, job: Job, error: Option<String>) {
        if let Some(index) = job.root {
            self.viewer.get_mut().thread_delivery(
                &job.comparison_key,
                index,
                error.clone().map(Delivery::Failed),
            );
        }
        match job.kind {
            Kind::Line(editor) => self
                .viewer
                .get_mut()
                .delivery(editor, error.map(Delivery::Failed)),
            Kind::Pending(_) => {
                if let (Some(d), Some(id), Some(message)) = (&mut self.details, job.comment, error)
                {
                    d.review.errors.insert(id, message);
                }
            }
            Kind::Verdict => {
                if let Some(d) = &mut self.details {
                    if error.is_none() {
                        d.review = PrReviewState::default();
                    }
                    d.review.error = error;
                }
            }
            Kind::Discussion => {
                if let Some(d) = &mut self.details {
                    d.discussion_error = error;
                }
            }
            Kind::Thread(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
