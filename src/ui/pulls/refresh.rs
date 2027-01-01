//! Refresh the open list independently of loading the active review.
use super::{Failure, Pictures, Pull, Request, Response, State, Worker, github};
use std::path::Path;

#[derive(Default)]
pub(super) struct ListRefresh {
    generation: u64,
    worker: Option<Worker<Result<Response, Failure>>>,
    started: Option<std::time::Instant>,
    pub(super) checking_access: Option<std::time::Instant>,
    pub(super) error: Option<Failure>,
}

impl ListRefresh {
    pub(super) fn visible(&self) -> bool {
        self.worker.is_some()
            && self
                .started
                .is_some_and(|t| t.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY)
    }
}

impl State {
    pub(super) fn refresh_list(&mut self, ctx: &egui::Context, root: &Path) {
        if self.unavailable() {
            self.start(ctx, Request::List(root.to_owned()));
            return;
        }
        if self.refresh.worker.is_some() {
            return;
        }
        let api = self.repositories.clone();
        let request = Request::List(root.to_owned());
        self.refresh = ListRefresh::default();
        match Worker::start("refresh-pulls", ctx.clone(), move |cancel| {
            github::execute(api.as_ref(), request, cancel)
        }) {
            Ok(worker) => {
                self.refresh.generation = self.generation;
                self.refresh.worker = Some(worker);
                self.refresh.started = Some(std::time::Instant::now());
                ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            }
            Err(error) => self.refresh.error = Some(Failure::Message(error.to_string())),
        }
    }

    pub(super) fn poll_refresh(
        &mut self,
        ctx: &egui::Context,
        grants: &[crate::settings::PrAuthor],
    ) {
        // Navigation and writes supersede this snapshot. Dropping the receiver
        // also cancels its worker, even if it has already queued a response.
        if self.refresh.worker.is_some() && self.refresh.generation != self.generation {
            self.refresh = ListRefresh::default();
            return;
        }
        let Some(reply) = Worker::poll(&mut self.refresh.worker) else {
            return;
        };
        match reply {
            Err(_) => self.refresh.error = Some(Failure::Message("GitHub worker stopped.".into())),
            Ok(Err(error @ (Failure::Network | Failure::Message(_)))) => {
                self.refresh.error = Some(error);
            }
            Ok(Err(error)) => {
                // Access or repository changes invalidate the entire snapshot.
                *self = Self {
                    operations: std::mem::take(&mut self.operations),
                    error: Some(error),
                    generation: self.generation,
                    repositories: self.repositories.clone(),
                    ..Self::default()
                };
            }
            Ok(Ok(response)) => self.apply_response(ctx, grants, Ok(response)),
        }
    }

    pub(super) fn prepare_list(
        &mut self,
        repo: &str,
        list: &mut Vec<Pull>,
        grants: &[crate::settings::PrAuthor],
    ) {
        if self.unavailable() {
            return;
        }
        let same_repo = self.repo.eq_ignore_ascii_case(repo);
        for choice in self.choices.values_mut() {
            choice.operation_error = None;
        }
        self.expanded
            .retain(|n| same_repo && list.iter().any(|p| p.number == *n));
        // The open list cannot refresh a finished PR. Keep its active tab
        // and drafts while the normal details request rechecks the author and revisions.
        if same_repo
            && self.details.is_some()
            && let Some(old) = self.current()
            && matches!(
                old.status,
                super::PullStatus::Merged | super::PullStatus::Closed
            )
            && (self.one_time_access || old.identity.as_ref().is_some_and(|id| grants.contains(id)))
            && !list.iter().any(|p| p.number == old.number)
        {
            list.push(old.clone());
        }
        // Row indices change when PRs open or close. Only reuse a live comparison
        // when both its author and pinned revisions still match.
        let selected = self.current().filter(|_| same_repo).and_then(|old| {
            list.iter().position(|p| {
                p.number == old.number
                    && p.identity == old.identity
                    && p.author == old.author
                    && p.head_oid == old.head_oid
                    && p.base_oid == old.base_oid
                    && p.base_branch == old.base_branch
                    && p.head_branch == old.head_branch
                    && (old.status == p.status || (old.status.is_open() && p.status.is_open()))
            })
        });
        let once = selected
            .filter(|_| self.one_time_access)
            .map(|i| list[i].number);
        self.viewer.get_mut().retain_reviews(|n| {
            if once == Some(n) {
                return true;
            }
            let owner = self
                .list
                .iter()
                .find(|p| p.number == n && p.trusted)
                .and_then(|p| p.identity.as_ref());
            same_repo
                && owner.is_some_and(|id| {
                    grants.contains(id)
                        && list
                            .iter()
                            .any(|p| p.number == n && p.identity.as_ref() == Some(id))
                })
        });

        if let Some(index) = selected {
            if self
                .current()
                .is_some_and(|old| old.status != list[index].status)
            {
                self.confirm = None;
            }
            self.selected = Some(index);
            self.cache.clear();
            self.commit_cache.clear();
            return;
        }

        // The active tab restores changed or missing PRs through normal navigation.
        self.save_draft();
        *self = Self {
            operations: std::mem::take(&mut self.operations),
            git_root: std::mem::take(&mut self.git_root),
            viewer: self.viewer.get_mut().for_refresh().into(),
            expanded: std::mem::take(&mut self.expanded),
            filter: std::mem::take(&mut self.filter),
            authors: std::mem::take(&mut self.authors),
            pictures: Pictures {
                textures: std::mem::take(&mut self.pictures.textures),
                ..Pictures::default()
            },
            choices: std::mem::take(&mut self.choices),
            drafts: std::mem::take(&mut self.drafts),
            draft_repo: std::mem::take(&mut self.draft_repo),
            generation: self.generation,
            repositories: self.repositories.clone(),
            ..Self::default()
        };
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn refreshing_sample() -> Self {
        let mut state = Self::list_sample();
        state.refresh.worker = Some(Worker::fixture(
            std::sync::Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        state.refresh.started =
            std::time::Instant::now().checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY);
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pulls::Event;

    struct Reply(serde_json::Value);
    impl ureq::middleware::Middleware for Reply {
        fn handle(
            &self,
            _: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            Ok(ureq::http::Response::new(
                ureq::Body::builder().data(self.0.to_string()),
            ))
        }
    }
    #[test]
    fn reopening_after_a_list_refresh_requests_the_missing_row() {
        let mut state = State::sample();
        let ctx = egui::Context::default();
        state.list[0].number = 249;
        state.status_changed(&ctx, 248, super::super::PullStatus::Open, vec![]);
        assert!(state.refresh.worker.is_some());
        assert_eq!(state.number(), Some(249));
    }

    #[test]
    fn successful_list_refresh_clears_old_operation_errors() {
        let mut state = State::sample();
        state.choices.entry(248).or_default().operation_error =
            Some(("Status change failed", "Refresh".into()));
        let mut list = state.list.clone();
        state.prepare_list("acme/reviewable", &mut list, &[]);
        assert!(state.choices[&248].operation_error.is_none());
    }

    #[test]
    fn reopening_project_with_verified_access_loads_the_list_once() {
        use crate::test_support::{TempDir, git};
        use crate::ui::app::github::Connection;
        let ctx = egui::Context::default();
        let root = TempDir::new("reopen-pulls");
        git(&root, &["init"]);
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        let mut connection = Connection::default();
        connection.repositories = Some(std::sync::Arc::new(crate::github::Repositories::fixture(
            Reply(serde_json::json!({"data":{"repository":{"pullRequests":{"nodes":[]}}}})),
        )));
        let mut state = State::sample();
        state.repositories = connection.repositories.clone();
        state.reset_project();

        connection.view.busy = Some(std::time::Instant::now());
        state.sync_github(&connection, &ctx, &root);
        assert!(!state.loading_list(), "wait for account verification");
        connection.view.busy = None;
        state.sync_github(&connection, &ctx, &root);
        assert!(
            state.loading_list(),
            "the reopened project needs its own PR list"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.loading_list() {
            assert!(std::time::Instant::now() < deadline);
            state.sync_github(&connection, &ctx, &root);
            state.poll(&ctx, &[]);
            std::thread::yield_now();
        }
        assert_eq!(state.repository(), "org/main");
        assert!(!state.has_pulls());
        state.sync_github(&connection, &ctx, &root);
        assert!(!state.loading_list());
    }

    #[test]
    fn offline_account_recovery_waits_for_verified_access_then_reloads_the_list() {
        use crate::ui::app::github::Connection;
        let ctx = egui::Context::default();
        let root = Path::new(".");
        let mut connection = Connection::default();
        let api = || {
            std::sync::Arc::new(crate::github::Repositories::fixture(Reply(
                serde_json::Value::Null,
            )))
        };
        connection.repositories = Some(api());
        connection.view.error = Some(crate::github::Error::Network);
        let mut cached = State::sample();
        cached.repo = "org/main".into();
        cached.repositories = connection.repositories.clone();
        let mut fresh = State::default();
        for state in [&mut cached, &mut fresh] {
            state.sync_github(&connection, &ctx, root);
        }
        assert!(matches!(cached.refresh.error, Some(Failure::Network)));
        assert_eq!(cached.number(), Some(248));

        connection.view.error = None;
        connection.view.busy = Some(std::time::Instant::now());
        fresh.sync_github(&connection, &ctx, root);
        assert!(!fresh.loading_list(), "old token used before verification");
        connection.view.busy = None;
        connection.repositories = Some(api());
        fresh.sync_github(&connection, &ctx, root);
        cached.sync_github(&connection, &ctx, root);
        assert!(fresh.loading_list());
        assert!(cached.refresh.worker.is_some());
        assert_eq!(cached.number(), Some(248));
    }

    #[test]
    fn rotation_discards_old_token_failure() {
        let ctx = egui::Context::default();
        let api = || {
            std::sync::Arc::new(crate::github::Repositories::fixture(Reply(
                serde_json::Value::Null,
            )))
        };
        let mut state = State::sample();
        state.repo = "org/main".into();
        state.repositories = Some(api());
        let (tx, rx) = std::sync::mpsc::channel();
        state.refresh.worker = Some(Worker::fixture(std::sync::Arc::default(), rx));
        tx.send(Err(Failure::SignIn)).ok().unwrap();
        state.sync_access(Some(&api()), &ctx, Path::new("."));
        state.poll_refresh(&ctx, &[]);
        assert_eq!(state.number(), Some(248));
        assert!(state.details.is_some());
    }

    #[test]
    fn list_distinguishes_repository_denial_from_transient_failures() {
        use crate::test_support::{TempDir, git};
        use serde_json::json;
        let root = TempDir::new("list-access");
        git(&root, &["init"]);
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        let request = |reply| {
            let api = std::sync::Arc::new(crate::github::Repositories::fixture(Reply(reply)));
            github::execute(
                Some(&api),
                Request::List(root.to_path_buf()),
                &std::sync::atomic::AtomicBool::default(),
            )
        };
        for kind in ["NOT_FOUND", "FORBIDDEN"] {
            let result = request(
                json!({"data":{"repository":null}, "errors":[{"type":kind,"path":["repository"]}]}),
            );
            assert!(matches!(result, Err(Failure::Access(repo)) if repo == "org/main"));
        }
        for reply in [
            json!({"data":{"repository":null}, "errors":[{"type":"RATE_LIMITED","path":["repository"]}]}),
            json!({"data":{"repository":{"pullRequests":{}}}}),
            json!({"data":{"repository":{"pullRequests":{"nodes":[null]}}}}),
        ] {
            assert!(matches!(request(reply), Err(Failure::Message(_))));
        }
    }

    #[test]
    fn ready_for_review_keeps_unsent_summary_but_clears_confirmation() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        state.one_time_access = true;
        state.list[0].status = super::super::PullStatus::Draft;
        state.confirm = Some(crate::github::MergeRules::Enforce);
        state.handle(Event::Summary("Still typing".into()), &ctx, Path::new("."));
        state.apply_response(
            &ctx,
            &[],
            Ok(Response::List(state.repo.clone(), State::sample().list)),
        );
        assert_eq!(
            state.details.as_ref().unwrap().review.summary,
            "Still typing"
        );
        assert!(state.confirm.is_none());
    }

    #[test]
    fn list_refresh_keeps_filtered_rows_and_active_review_until_reply() {
        let ctx = egui::Context::default();
        let mut state = State::list_sample();
        state.set_filter("#159".into());
        state.toggle_commits(159);
        state.handle(Event::Refresh, &ctx, Path::new("."));

        assert_eq!(state.repo, "LaunchPlatform/reviewable");
        assert_eq!(
            state
                .filtered_pulls()
                .map(|(_, p)| p.number)
                .collect::<Vec<_>>(),
            [159]
        );
        assert!(state.expanded.contains(&159));
        assert_eq!(state.number(), Some(159));
        assert!(state.details.is_some());
    }

    #[test]
    fn list_refresh_follows_the_same_review_after_rows_move() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        let author = state.sample_identity();
        state.list[0].identity = Some(author.clone());
        state.select_file(1);
        state.toggle_commits(248);
        let mut rows = State::sample().list;
        rows[0].identity = Some(author.clone());
        rows[0].title = "Updated title".into();
        rows.insert(
            0,
            Pull {
                number: 249,
                ..Default::default()
            },
        );

        state.apply_response(
            &ctx,
            &[author],
            Ok(Response::List(state.repo.clone(), rows)),
        );

        assert_eq!(state.number(), Some(248));
        assert_eq!(state.current().unwrap().title, "Updated title");
        assert_eq!(state.file, Some(1));
        assert!(state.details.is_some());
        assert!(state.expanded.contains(&248));
    }

    #[test]
    fn discussion_after_closure_survives_open_list_refresh_only_while_trusted() {
        let ctx = egui::Context::default();
        for status in [
            super::super::PullStatus::Merged,
            super::super::PullStatus::Closed,
        ] {
            let mut state = State::sample();
            let author = state.sample_identity();
            state.list[0].identity = Some(author.clone());
            state.list[0].status = status;
            state.select_file(1);
            state.draft = "still typing".into();
            state.apply_response(
                &ctx,
                &[author],
                Ok(Response::List(state.repo.clone(), vec![])),
            );
            assert_eq!(state.number(), Some(248));
            assert!(!state.has_pulls());
            assert_eq!(state.file, Some(1));
            assert_eq!(state.draft, "still typing");
            state.apply_response(&ctx, &[], Ok(Response::List(state.repo.clone(), vec![])));
            assert!(state.details.is_none());
        }
    }

    #[test]
    fn list_refresh_drops_details_for_a_replaced_revision() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        let author = state.sample_identity();
        state.list[0].identity = Some(author.clone());
        state.select_file(1);
        let mut rows = State::sample().list;
        rows[0].identity = Some(author.clone());
        rows[0].head_oid = "force-pushed".into();

        state.apply_response(
            &ctx,
            &[author],
            Ok(Response::List(state.repo.clone(), rows)),
        );

        assert!(state.details.is_none());
        assert!(state.file.is_none());
        assert!(state.has_pulls());
    }

    #[test]
    fn list_refresh_network_failure_keeps_rows_until_retry_succeeds() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        for result in [
            Err(Failure::Message("Offline".into())),
            Ok(Response::List(state.repo.clone(), Vec::new())),
        ] {
            state.handle(Event::Refresh, &ctx, Path::new("."));
            let (tx, rx) = std::sync::mpsc::channel();
            state.refresh.worker = Some(Worker::fixture(std::sync::Arc::default(), rx));
            let failed = result.is_err();
            tx.send(result).ok().unwrap();
            state.poll_refresh(&ctx, &[]);
            if failed {
                assert!(
                    matches!(&state.refresh.error, Some(Failure::Message(msg)) if msg == "Offline")
                );
                assert_eq!(state.number(), Some(248));
                assert!(state.details.is_some() && state.has_pulls());
            }
        }
        assert!(state.refresh.error.is_none());
        assert!(!state.unavailable() && !state.has_pulls());
        assert!(state.details.is_none());
    }

    #[test]
    fn list_refresh_cancellation_discards_queued_access_failure() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        for cancel in [true, false] {
            let (tx, rx) = std::sync::mpsc::channel();
            state.refresh.worker = Some(Worker::fixture(std::sync::Arc::default(), rx));
            tx.send(Err(Failure::Access(state.repo.clone())))
                .ok()
                .unwrap();
            if cancel {
                state.handle(Event::CancelRefresh, &ctx, Path::new("."));
            }
            state.poll_refresh(&ctx, &[]);
            if cancel {
                assert_eq!(state.number(), Some(248));
                assert!(state.details.is_some());
            }
        }
        assert!(state.unavailable() && state.details.is_none());
        assert!(matches!(state.error, Some(Failure::Access(_))));
    }
}
