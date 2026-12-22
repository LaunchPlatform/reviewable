//! GitHub pull request state transitions.
use super::{Details, Failure, Pull, PullStatus, Request, Response, State};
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
    action: Action,
    number: u64,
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
            && let (Some(p), Some(d)) = (self.current(), &self.details)
            && (action != Action::Close || self.confirm_close == Some(p.number))
            && let Some(change) = Change::new(p, d, action)
        {
            self.confirm = false;
            self.start(ctx, Request::ChangeStatus(self.repo.clone(), change));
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
            return;
        };
        self.set_status(ctx, i, status);
        if self.selected == Some(i) {
            if let Some(d) = &mut self.details {
                d.actions = actions;
            }
            self.refresh_after_review(ctx);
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
                number: p.number,
                id: details.review.pull_id.clone(),
                head: p.head.clone(),
                base: p.base.clone(),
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
            number: 248,
            id: "PR_248".into(),
            head: "abc".into(),
            base: "main".into(),
            status,
            action,
        }
    }

    #[test]
    fn confirmed_close_removes_row_but_keeps_tab_and_draft_if_refresh_fails() {
        use crate::ui::pulls::Event;
        let mut state = State::sample();
        state.repo = "org/main".into();
        state.list[0].head = "abc".into();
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
        assert!(state.writing());
        assert!(state.write_blocks(&Event::ChangeStatus(Action::Close)));
        for _ in 0..200 {
            state.poll_review(&ctx, &[]);
            if !state.writing() {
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
