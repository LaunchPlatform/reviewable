//! GitHub pull request state transitions.
use super::{Details, Failure, Pull, PullStatus, Response, State};
use crate::github::{Operation, Repositories};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Action {
    Draft,
    Ready,
    Close,
    Reopen,
}

impl Action {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Draft => "Convert to draft",
            Self::Ready => "Ready for review",
            Self::Close => "Close PR",
            Self::Reopen => "Reopen pull request",
        }
    }

    fn mutation(self) -> &'static str {
        match self {
            Self::Draft => "convertPullRequestToDraft",
            Self::Ready => "markPullRequestReadyForReview",
            Self::Close => "closePullRequest",
            Self::Reopen => "reopenPullRequest",
        }
    }

    fn accepts(self, status: PullStatus) -> bool {
        match self {
            Self::Draft => status == PullStatus::Open,
            Self::Ready => status == PullStatus::Draft,
            Self::Close => status.is_open(),
            Self::Reopen => status == PullStatus::Closed,
        }
    }
}

pub(super) fn actions(pr: &Value) -> Vec<Action> {
    let mut actions = Vec::new();
    if pr["viewerDidAuthor"] == true
        || matches!(
            pr["repository"]["viewerPermission"].as_str(),
            Some("ADMIN" | "MAINTAIN" | "WRITE")
        )
    {
        actions.extend([Action::Draft, Action::Ready]);
    }
    if pr["viewerCanClose"] == true {
        actions.push(Action::Close);
    }
    if pr["viewerCanReopen"] == true {
        actions.push(Action::Reopen);
    }
    actions
}

impl Details {
    pub(super) fn actions(&self, status: PullStatus) -> impl Iterator<Item = Action> + '_ {
        self.actions
            .iter()
            .copied()
            .filter(move |a| !self.review.pull_id.is_empty() && a.accepts(status))
    }
}

pub(super) struct Change {
    pub(super) action: Action,
    pub(super) number: u64,
    pub(super) gate: super::github::SubmissionGate,
    id: String,
    head: String,
    base: String,
    status: PullStatus,
}

fn status(pr: &Value) -> Option<PullStatus> {
    match pr["state"].as_str()? {
        "OPEN" if pr["isDraft"].as_bool()? => Some(PullStatus::Draft),
        "OPEN" => Some(PullStatus::Open),
        "CLOSED" => Some(PullStatus::Closed),
        _ => None,
    }
}

impl State {
    pub(super) fn change_status(&mut self, ctx: &egui::Context, action: Action) {
        if self.worker.is_none()
            && self.current_operation().is_none()
            && let (Some(p), Some(d)) = (self.current(), &self.details)
            && (action != Action::Close || self.confirm_close == Some(p.number))
            && let Some(change) = Change::new(p, d, action)
        {
            self.cancel_confirmation();
            self.start_status(ctx, change);
        }
    }

    pub(super) fn status_changed(
        &mut self,
        ctx: &egui::Context,
        number: u64,
        status: PullStatus,
        actions: Vec<Action>,
    ) {
        // Trust can be revoked while a write is in flight, clearing selection.
        let Some(i) = self.list.iter().position(|pull| pull.number == number) else {
            // A list fetched during reopen can omit the still-closed PR.
            if status.is_open() {
                self.refresh_list(ctx, &self.git_root.clone());
            }
            return;
        };
        self.set_status(ctx, i, status);
        let details = if self.selected == Some(i) {
            self.details.as_mut()
        } else {
            self.cache
                .iter_mut()
                .find(|(n, _)| *n == number)
                .map(|(_, d)| d)
        };
        if let Some(d) = details {
            d.actions = actions;
        }
        if self.selected == Some(i)
            && self.commit.is_none()
            && self.request_awaiting_trust.is_none()
        {
            // Navigation can supersede this read as soon as the write is confirmed.
            self.start(ctx, self.details_request(i));
            if self.details.is_some() {
                if self.worker.is_some() {
                    self.review_stage = super::reviews::Stage::Refreshing;
                } else {
                    self.mark_review_stale();
                }
            }
        }
    }
}

impl Change {
    fn new(p: &Pull, details: &Details, action: Action) -> Option<Self> {
        details
            .actions(p.status)
            .any(|a| a == action)
            .then(|| Self {
                action,
                gate: super::github::SubmissionGate::default(),
                number: p.number,
                id: details.review.pull_id.clone(),
                head: p.head_oid.clone(),
                base: p.base_branch.clone(),
                status: p.status,
            })
    }

    pub(super) fn send(
        self,
        api: &Repositories,
        repo: &str,
        cancel: &AtomicBool,
    ) -> Result<Response, Failure> {
        // These mutations take a node ID but have no expected-head argument.
        let query = "query($owner:String!,$name:String!,$number:Int!){
            repository(owner:$owner,name:$name){pullRequest(number:$number){
                id headRefOid baseRefName state isDraft viewerCanClose viewerCanReopen
                viewerDidAuthor repository{viewerPermission}
            }}}";
        let page = api.request(repo, Operation::Graph(query, Some(self.number)), cancel)?;
        let pr = &page.data["data"]["repository"]["pullRequest"];
        if pr["id"] != self.id
            || pr["headRefOid"] != self.head
            || pr["baseRefName"] != self.base
            || status(pr) != Some(self.status)
            || !actions(pr).contains(&self.action)
        {
            return Err(Failure::Message(
                "This pull request or your permissions changed. Refresh and try again.".into(),
            ));
        }

        let field = self.action.mutation();
        let mutation = format!("mutation ChangePullRequest($id:ID!) {{
            result:{field}(input:{{pullRequestId:$id}}) {{
                item:pullRequest {{ id state isDraft viewerCanClose viewerCanReopen viewerDidAuthor repository{{viewerPermission}} }}
            }}
        }}");
        let vars = json!({"id": self.id});
        if !self.gate.claim() {
            return Err(Failure::Message("Status change cancelled.".into()));
        }
        let reply = api.request(repo, Operation::GraphInput(&mutation, &vars), cancel)?;
        let updated = &reply.data["data"]["result"]["item"];
        let Some(next) = status(updated).filter(|next| {
            updated["id"] == self.id
                && match self.action {
                    Action::Close => *next == PullStatus::Closed,
                    Action::Reopen => next.is_open(),
                    Action::Draft => *next == PullStatus::Draft,
                    Action::Ready => *next == PullStatus::Open,
                }
        }) else {
            return Err(Failure::Message(
                "Could not confirm the new pull request status. Refresh to check GitHub.".into(),
            ));
        };
        Ok(Response::StatusChanged(self.number, next, actions(updated)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GitHub {
        current: Value,
        mutation: &'static str,
        result: Value,
    }

    impl ureq::middleware::Middleware for GitHub {
        fn handle(
            &self,
            req: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            Ok(self.reply(req))
        }
    }

    impl GitHub {
        fn reply(
            &self,
            req: ureq::http::Request<ureq::SendBody<'_>>,
        ) -> ureq::http::Response<ureq::Body> {
            assert_eq!(req.uri().path(), "/graphql");
            let payload: Value = serde_json::from_reader(req.into_body().into_reader()).unwrap();
            let query = payload["query"].as_str().unwrap();
            let data = if query.contains("mergeable") {
                // Simulate a failed details refresh after a successful mutation.
                Value::Null
            } else if query.starts_with("query") {
                assert_eq!(payload["variables"]["number"], 248);
                json!({"repository":{"pullRequest":self.current}})
            } else {
                assert!(!self.mutation.is_empty(), "unexpected write to GitHub");
                assert!(query.contains(self.mutation));
                assert_eq!(payload["variables"]["id"], "PR_248");
                json!({"result":{"item":self.result}})
            };
            ureq::http::Response::builder()
                .body(ureq::Body::builder().data(json!({"data":data}).to_string()))
                .unwrap()
        }
    }

    fn open() -> Value {
        json!({"id":"PR_248","state":"OPEN","isDraft":false,"headRefOid":"abc","baseRefName":"main","viewerDidAuthor":true,"viewerCanClose":true})
    }

    fn change(status: PullStatus, action: Action) -> Change {
        Change {
            gate: super::super::github::SubmissionGate::default(),
            number: 248,
            id: "PR_248".into(),
            head: "abc".into(),
            base: "main".into(),
            status,
            action,
        }
    }

    #[test]
    fn status_actions_leave_list_navigation_available() {
        use crate::ui::pulls::Event;
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        for (before, action, after) in [
            (PullStatus::Draft, Action::Ready, PullStatus::Open),
            (PullStatus::Open, Action::Draft, PullStatus::Draft),
            (PullStatus::Open, Action::Close, PullStatus::Closed),
            (PullStatus::Closed, Action::Reopen, PullStatus::Open),
        ] {
            let mut state = State::sample();
            state.repo = "org/main".into();
            state.list[0].head_oid = "abc".into();
            state.list[0].status = before;
            let mut other = state.list[0].clone();
            other.number = 249;
            other.status = PullStatus::Open;
            other.trusted = false;
            state.list.push(other);
            let mut current = open();
            current["state"] = json!(if before.is_open() { "OPEN" } else { "CLOSED" });
            current["isDraft"] = json!(before == PullStatus::Draft);
            current["viewerCanReopen"] = json!(true);
            let mut result = open();
            result["state"] = json!(if after.is_open() { "OPEN" } else { "CLOSED" });
            result["isDraft"] = json!(after == PullStatus::Draft);
            state.repositories = Some(std::sync::Arc::new(Repositories::fixture(GitHub {
                current,
                mutation: action.mutation(),
                result,
            })));
            if action == Action::Close {
                state.handle(Event::ConfirmClose, &ctx, root);
            }
            state.handle(Event::ChangeStatus(action), &ctx, root);
            for event in [
                Event::Refresh,
                Event::OpenTab(1),
                Event::OpenReview(1, false),
                Event::Expand(249),
            ] {
                assert!(!state.write_blocks(&event), "{action:?}");
            }
            state.handle(Event::Open(1), &ctx, root);
            assert_eq!(state.number(), Some(249));
            for _ in 0..200 {
                state.poll(&ctx, &[]);
                if state.list[0].status == after {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(state.list[0].status, after);
            assert_eq!(state.number(), Some(249));
            assert!(state.request_awaiting_trust.is_some());
        }
    }

    #[test]
    fn returning_without_cached_details_surfaces_initial_load_failure() {
        let mut state = State::sample();
        let ctx = egui::Context::default();
        state.details = None;
        state.status_changed(&ctx, 248, PullStatus::Open, vec![]);
        let (tx, rx) = std::sync::mpsc::channel();
        state.worker = Some(super::super::Worker::fixture(std::sync::Arc::default(), rx));
        tx.send(Err(Failure::Message("Retry this load".into())))
            .ok()
            .unwrap();
        state.poll(&ctx, &[]);
        assert!(matches!(state.error, Some(Failure::Message(_))));
    }

    #[test]
    fn cancelled_status_check_cannot_submit() {
        let api = Repositories::fixture(GitHub {
            current: open(),
            mutation: "",
            result: Value::Null,
        });
        let request = change(PullStatus::Open, Action::Draft);
        assert!(request.gate.claim());
        assert!(
            request
                .send(&api, "org/main", &AtomicBool::default())
                .is_err()
        );
    }

    #[test]
    fn confirmed_close_removes_row_but_keeps_tab_and_draft_if_refresh_fails() {
        use crate::ui::pulls::Event;
        let mut state = State::sample();
        state.repo = "org/main".into();
        state.list[0].head_oid = "abc".into();
        state.draft = "Unsent comment".into();
        state.repositories = Some(std::sync::Arc::new(Repositories::fixture(GitHub {
            current: open(),
            mutation: "closePullRequest",
            result: json!({"id":"PR_248","state":"CLOSED","viewerCanReopen":true}),
        })));
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        state.handle(Event::ChangeStatus(Action::Reopen), &ctx, root);
        assert!(!state.writing());
        state.handle(Event::ChangeStatus(Action::Close), &ctx, root);
        assert!(!state.writing());
        state.handle(Event::ConfirmClose, &ctx, root);
        state.handle(Event::ChangeStatus(Action::Close), &ctx, root);
        assert!(state.current_operation().is_some());
        assert!(state.blocked(&Event::ChangeStatus(Action::Close)));
        for _ in 0..200 {
            state.poll(&ctx, &[]);
            assert!(!state.write_blocks(&Event::Open(0)));
            if state.current_operation().is_none() && state.worker.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!state.writing());
        assert_eq!(state.number(), Some(248));
        assert!(!state.has_pulls());
        assert_eq!(state.draft, "Unsent comment");
        let details = state.details.unwrap();
        assert!(details.review.stale);
        assert!(details.actions(state.list[0].status).eq([Action::Reopen]));
    }

    #[test]
    fn transitions_target_the_displayed_pr_and_preserve_draft_on_reopen() {
        use PullStatus::{Closed, Draft, Open};
        let mut draft = open();
        draft["isDraft"] = json!(true);
        let mut closed = draft.clone();
        closed["state"] = json!("CLOSED");
        closed["viewerCanReopen"] = json!(true);
        for (before, current, action, mutation, result, after) in [
            (
                Open,
                open(),
                Action::Draft,
                "convertPullRequestToDraft",
                draft.clone(),
                Draft,
            ),
            (
                Draft,
                draft.clone(),
                Action::Ready,
                "markPullRequestReadyForReview",
                open(),
                Open,
            ),
            (
                Draft,
                draft.clone(),
                Action::Close,
                "closePullRequest",
                closed.clone(),
                Closed,
            ),
            (
                Closed,
                closed,
                Action::Reopen,
                "reopenPullRequest",
                draft,
                Draft,
            ),
        ] {
            let api = Repositories::fixture(GitHub {
                current,
                mutation,
                result,
            });
            let reply = change(before, action)
                .send(&api, "org/main", &AtomicBool::default())
                .unwrap();
            assert!(matches!(reply, Response::StatusChanged(248, status, _) if status == after));
        }
    }

    #[test]
    fn stale_or_unauthorized_close_never_submits() {
        for (field, value) in [
            ("id", json!("other")),
            ("isDraft", json!(true)),
            ("headRefOid", json!("new")),
            ("baseRefName", json!("other")),
            ("viewerCanClose", json!(false)),
            ("state", json!("MERGED")),
        ] {
            let mut current = open();
            current[field] = value;
            let api = Repositories::fixture(GitHub {
                current,
                mutation: "",
                result: Value::Null,
            });
            assert!(
                change(PullStatus::Open, Action::Close)
                    .send(&api, "org/main", &AtomicBool::default())
                    .is_err()
            );
        }
    }

    #[test]
    fn wrong_or_unchanged_mutation_result_is_not_success() {
        for result in [json!({"id":"other","state":"CLOSED"}), open()] {
            let api = Repositories::fixture(GitHub {
                current: open(),
                mutation: "closePullRequest",
                result,
            });
            assert!(
                change(PullStatus::Open, Action::Close)
                    .send(&api, "org/main", &AtomicBool::default())
                    .is_err()
            );
        }
    }
}
