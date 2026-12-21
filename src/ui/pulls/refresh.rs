//! Refresh the open list independently of loading the active review.
use super::{Failure, Pictures, Pull, Request, Response, State, Worker, github};
use std::path::Path;

#[derive(Default)]
pub(super) struct ListRefresh {
    generation: u64,
    worker: Option<Worker<Result<Response, Failure>>>,
    started: Option<std::time::Instant>,
    pub(super) error: Option<String>,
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
            Err(error) => self.refresh.error = Some(error.to_string()),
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
            Err(_) => self.refresh.error = Some("GitHub worker stopped.".into()),
            Ok(Err(Failure::Message(message))) => self.refresh.error = Some(message),
            Ok(Err(error)) => {
                // Access or repository changes invalidate the entire snapshot.
                *self = Self {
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
        list: &[Pull],
        grants: &[crate::settings::PrAuthor],
    ) {
        if self.unavailable() {
            return;
        }
        let same_repo = self.repo.eq_ignore_ascii_case(repo);
        self.expanded
            .retain(|n| same_repo && list.iter().any(|p| p.number == *n));
        // Row indices change when PRs open or close. Only reuse a live comparison
        // when both its author and pinned revisions still match.
        let selected = self.current().filter(|_| same_repo).and_then(|old| {
            list.iter().position(|p| {
                p.number == old.number
                    && p.identity == old.identity
                    && p.author == old.author
                    && p.head == old.head
                    && p.base_oid == old.base_oid
                    && p.base == old.base
                    && p.branch == old.branch
                    && p.status == old.status
            })
        });
        let once = selected
            .filter(|_| self.approved_once)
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
            self.selected = Some(index);
            self.cache.clear();
            self.commit_cache.clear();
            return;
        }

        // The active tab restores changed or missing PRs through normal navigation.
        self.save_draft();
        *self = Self {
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
    fn list_refresh_drops_details_for_a_replaced_revision() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        let author = state.sample_identity();
        state.list[0].identity = Some(author.clone());
        state.select_file(1);
        let mut rows = State::sample().list;
        rows[0].identity = Some(author.clone());
        rows[0].head = "force-pushed".into();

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
                assert_eq!(state.refresh.error.as_deref(), Some("Offline"));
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
