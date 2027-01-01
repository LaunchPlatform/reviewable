//! Merge and status jobs outlive the view that started them. Only their own PR receives results.
use super::lifecycle::Action;
use super::{Failure, PullStatus, Request, Response, State, Worker, github};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct Job {
    status_action: Option<Action>,
    dependencies: Vec<u64>,
    number: u64,
    pub(super) repo: String,
    root: PathBuf,
    pub(super) catalog_stale: bool,
    source: Option<github::Branch>,
    pub(super) gate: github::SubmissionGate,
    started: Instant,
    pub(super) worker: Option<Worker<Result<Response, Failure>>>,
}

impl Job {
    pub(super) fn progress(&self) -> &'static str {
        match self.status_action {
            None => "Merging pull request…",
            Some(Action::Draft) => "Converting to draft…",
            Some(Action::Ready) => "Marking ready for review…",
            Some(Action::Close) => "Closing pull request…",
            Some(Action::Reopen) => "Reopening pull request…",
        }
    }

    pub(super) fn row_progress(&self) -> &'static str {
        match self.status_action {
            None => "Merging…",
            Some(Action::Draft) => "Converting…",
            Some(Action::Ready) => "Marking ready…",
            Some(Action::Close) => "Closing…",
            Some(Action::Reopen) => "Reopening…",
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.started.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY
    }
}

impl State {
    pub(in crate::ui) fn reset_project(&mut self) {
        for job in &mut self.operations {
            job.catalog_stale = true;
        }
        *self = Self {
            operations: std::mem::take(&mut self.operations),
            repositories: self.repositories.clone(),
            ..Self::default()
        };
    }

    pub(super) fn operation(&self, n: u64) -> Option<&Job> {
        self.operations.iter().find(|job| {
            (job.number == n || job.dependencies.contains(&n))
                && job.repo.eq_ignore_ascii_case(&self.repo)
        })
    }

    pub(super) fn current_operation(&self) -> Option<&Job> {
        self.operation(self.number()?)
    }

    pub(super) fn merge(&mut self, ctx: &egui::Context, root: &Path) {
        let Some(rules) = self.confirm.take() else {
            return;
        };
        if self.current_operation().is_some() {
            return;
        }
        let Some(p) = self.current().filter(|p| p.status == PullStatus::Open) else {
            return;
        };
        let Some(d) = self.details.as_ref().filter(|d| !d.conflict) else {
            return;
        };
        let method = if d.queue_enabled {
            None
        } else {
            let Some(method) = self.merge_method(p, d) else {
                return;
            };
            Some(method)
        };
        let cleanup = d
            .source
            .as_ref()
            .filter(|_| !d.queue_enabled && self.auto_delete(p, d))
            .map(|branch| self.cleanup(branch.clone(), root));
        if rules == crate::github::MergeRules::Bypass && !d.rules.can_bypass
            || !d.plan.ready()
            || d.plan
                .included()
                .any(|pull| pull.status == PullStatus::Draft)
            || self
                .choices
                .get(&p.number)
                .is_some_and(|c| c.merge_wait.is_some())
        {
            return;
        }
        let dependencies: Vec<_> = d
            .plan
            .included()
            .map(|pr| pr.number)
            .filter(|&n| n != p.number)
            .collect();
        if dependencies.iter().any(|&n| self.operation(n).is_some()) {
            return;
        }
        let revision = github::Revision::new(p, method, cleanup, d.plan.clone(), rules);
        let job = Job {
            status_action: None,
            dependencies,
            number: p.number,
            repo: self.repo.clone(),
            root: root.to_owned(),
            catalog_stale: false,
            source: d.source.clone(),
            gate: revision.gate.clone(),
            started: Instant::now(),
            worker: None,
        };
        let request = Request::Merge(self.repo.clone(), revision);
        self.start_operation(ctx, job, request);
    }

    pub(super) fn start_status(&mut self, ctx: &egui::Context, change: super::lifecycle::Change) {
        let job = Job {
            dependencies: Vec::new(),
            status_action: Some(change.action),
            number: change.number,
            repo: self.repo.clone(),
            root: self.git_root.clone(),
            catalog_stale: false,
            source: None,
            gate: change.gate.clone(),
            started: Instant::now(),
            worker: None,
        };
        self.start_operation(ctx, job, Request::ChangeStatus(self.repo.clone(), change));
    }

    fn start_operation(&mut self, ctx: &egui::Context, mut job: Job, request: Request) {
        let api = self.repositories.clone();
        self.error = None;
        self.choices.entry(job.number).or_default().operation_error = None;
        match Worker::start("update-pull", ctx.clone(), move |cancel| {
            github::execute(api.as_ref(), request, cancel)
        }) {
            Ok(worker) => {
                self.refresh = super::ListRefresh::default();
                job.worker = Some(worker);
                self.operations.push(job);
                ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            }
            Err(err) => self.error = Some(Failure::Message(err.to_string())),
        }
    }

    pub(in crate::ui) fn cancel_operation(&mut self) {
        let Some(n) = self.number() else { return };
        self.operations.retain(|job| {
            (job.number != n && !job.dependencies.contains(&n))
                || !job.repo.eq_ignore_ascii_case(&self.repo)
                || !job.gate.claim()
        });
    }

    pub(super) fn poll_operations(&mut self, ctx: &egui::Context) {
        if let Some(Ok(Some(catalog))) = Worker::poll(&mut self.catalog_reload) {
            self.refreshed_branches = Some(catalog);
        }
        for i in (0..self.operations.len()).rev() {
            // Leave replies queued while a different project is active or the
            // original list is still loading. PR numbers are only unique per repo.
            if !self.repo.eq_ignore_ascii_case(&self.operations[i].repo) {
                continue;
            }
            let Some(reply) = Worker::poll(&mut self.operations[i].worker) else {
                continue;
            };
            let job = self.operations.swap_remove(i);
            let n = job.number;
            match reply {
                Ok(Ok(Response::StatusChanged(number, status, actions))) if number == n => {
                    self.refresh = super::ListRefresh::default();
                    self.status_changed(ctx, n, status, actions);
                }
                Ok(Ok(Response::MergeWaiting(wait))) => {
                    self.choices.entry(n).or_default().merge_wait = Some(wait);
                }
                Ok(Ok(Response::Merged(report))) => {
                    // A refresh started before completion can still contain this open PR.
                    self.refresh = super::ListRefresh::default();
                    if self.git_root == job.root {
                        let updated = self.apply_pull_cleanup(n, job.source, report);
                        // A snapshot taken before a project switch or concurrent
                        // cleanup can put deleted branches back in the picker.
                        if updated && job.catalog_stale {
                            self.refreshed_branches = None;
                            self.catalog_reload =
                                Worker::start("reload-branches", ctx.clone(), move |cancel| {
                                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                        return None;
                                    }
                                    crate::git::branch_catalog(&job.root).ok()
                                })
                                .ok();
                        }
                    }
                    if let Some(d) = &mut self.details {
                        let was_stack = matches!(d.plan, github::MergePlan::Stack { .. });
                        d.plan.record_merge(n, &job.dependencies);
                        if was_stack && !d.plan.ready() {
                            self.confirm = None;
                        }
                    }
                    for number in job.dependencies.into_iter().chain([n]) {
                        let Some(index) = self.list.iter().position(|p| p.number == number) else {
                            continue;
                        };
                        self.set_status(ctx, index, PullStatus::Merged);
                        if self.selected == Some(index)
                            && self.commit.is_none()
                            && self.request_awaiting_trust.is_none()
                        {
                            self.start(ctx, self.details_request(index));
                        }
                    }
                }
                other => {
                    let message = match other {
                        Ok(Err(Failure::Message(msg))) => msg,
                        Ok(Err(Failure::SignIn)) => {
                            "Sign in to GitHub and refresh pull requests.".into()
                        }
                        Ok(Err(Failure::Access(_) | Failure::NoRemote)) => {
                            "Check GitHub repository access.".into()
                        }
                        _ => "GitHub worker stopped. Refresh to check the pull request status."
                            .into(),
                    };
                    let title = if job.status_action.is_some() {
                        "Status change failed"
                    } else {
                        "Merge failed"
                    };
                    self.choices.entry(n).or_default().operation_error = Some((title, message));
                }
            }
        }
    }
}

#[cfg(any(test, feature = "storybook"))]
impl State {
    pub(super) fn mock_merge(&mut self, number: u64) {
        self.operations.push(Job {
            status_action: None,
            dependencies: Vec::new(),
            number,
            repo: self.repo.clone(),
            root: self.git_root.clone(),
            catalog_stale: false,
            source: self.details.as_ref().and_then(|d| d.source.clone()),
            gate: github::SubmissionGate::default(),
            started: Instant::now()
                .checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY)
                .unwrap_or_else(Instant::now),
            worker: None,
        });
    }
}

#[cfg(feature = "storybook")]
impl State {
    pub(super) fn preview_status(&mut self, ctx: &egui::Context, action: Action) {
        let Some(n) = self.number() else { return };
        self.cancel_confirmation();
        self.mock_merge(n);
        if let Some(job) = self.operations.last_mut() {
            job.status_action = Some(action);
            job.started = Instant::now();
        }
        ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
    }

    pub(in crate::ui) fn tick_status_preview(&mut self, ctx: &egui::Context) {
        for index in (0..self.operations.len()).rev() {
            let job = &self.operations[index];
            let Some(action) = job.status_action else {
                continue;
            };
            let elapsed = job.started.elapsed().as_millis();
            if elapsed >= 1100 && job.gate.available() {
                job.gate.claim();
            }
            if elapsed < 2500 {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                continue;
            }
            let job = self.operations.swap_remove(index);
            if let Some(i) = self.list.iter().position(|p| p.number == job.number) {
                let status = match action {
                    Action::Close => {
                        self.preview_closed_status = self.list[i].status;
                        PullStatus::Closed
                    }
                    Action::Reopen => self.preview_closed_status,
                    Action::Ready => PullStatus::Open,
                    Action::Draft => PullStatus::Draft,
                };
                self.set_status(ctx, i, status);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pulls::Event;
    use std::sync::mpsc;

    fn pending() -> (State, mpsc::Sender<Result<Response, Failure>>) {
        let mut state = State::merging_sample();
        let (tx, rx) = mpsc::channel();
        state.operations[0].worker = Some(Worker::fixture(std::sync::Arc::default(), rx));
        (state, tx)
    }

    #[test]
    fn background_merge_updates_the_visible_history_even_for_unlisted_members() {
        let (mut state, tx) = pending();
        state.operations[0].number = 249;
        let mut history = State::merged_stack_sample();
        history.operations = state.operations;
        assert!(tx.send(Ok(Response::Merged(None))).is_ok());
        history.poll_operations(&egui::Context::default());
        let github::MergePlan::History { members, .. } = &history.details.unwrap().plan else {
            panic!("Expected stack history");
        };
        assert!(
            members
                .iter()
                .any(|p| p.number == 249 && p.status == PullStatus::Merged)
        );
    }

    #[test]
    fn dependency_merge_preserves_the_open_stack_but_invalidates_confirmation() {
        let (mut job, tx) = pending();
        job.operations[0].number = 247;
        let mut state = State::stack_sample();
        state.operations = job.operations;
        state.confirm = Some(crate::github::MergeRules::Enforce);
        assert!(tx.send(Ok(Response::Merged(None))).is_ok());
        state.poll_operations(&egui::Context::default());
        assert_eq!(state.current().unwrap().status, PullStatus::Open);
        assert!(state.confirm.is_none());
        let plan = &state.details.as_ref().unwrap().plan;
        assert!(!plan.ready());
        let github::MergePlan::History { members, .. } = plan else {
            panic!("Expected read-only stack while the base is stale");
        };
        assert_eq!(members[0].status, PullStatus::Merged);
        assert_eq!(members[1].status, PullStatus::Open);
    }

    #[test]
    fn stack_completion_updates_only_included_rows() {
        let (mut state, tx) = pending();
        state.details = State::stack_sample().details;
        for number in [247, 249] {
            let mut pull = state.list[0].clone();
            pull.number = number;
            state.list.push(pull);
        }
        state.operations[0].dependencies.push(247);
        assert!(state.operation(247).is_some() && state.operation(249).is_none());
        assert!(tx.send(Ok(Response::Merged(None))).is_ok());
        state.poll_operations(&egui::Context::default());
        assert_eq!(state.list[0].status, PullStatus::Merged);
        assert_eq!(state.list[1].status, PullStatus::Merged);
        assert_eq!(state.list[2].status, PullStatus::Open);
        let github::MergePlan::History { members, .. } = &state.details.unwrap().plan else {
            panic!("Expected history while refreshing");
        };
        assert_eq!(
            members.iter().map(|p| p.status).collect::<Vec<_>>(),
            [PullStatus::Merged, PullStatus::Merged, PullStatus::Open]
        );
    }

    #[test]
    fn background_merge_preserves_drafts_and_the_new_review() {
        let (mut state, tx) = pending();
        let ctx = egui::Context::default();
        state.handle(Event::Summary("unfinished".into()), &ctx, Path::new("."));
        let mut other = state.list[0].clone();
        other.number = 249;
        other.trusted = false;
        state.list.push(other);
        state.handle(Event::Open(1), &ctx, Path::new("."));
        assert!(tx.send(Ok(Response::Merged(None))).is_ok());
        state.poll(&ctx, &[]);
        assert_eq!(state.number(), Some(249));
        assert!(state.request_awaiting_trust.is_some());
        assert_eq!(
            state
                .open_pulls()
                .map(|(_, p)| p.number)
                .collect::<Vec<_>>(),
            [249]
        );
        state.handle(Event::Open(0), &ctx, Path::new("."));
        assert_eq!(state.details.as_ref().unwrap().review.summary, "unfinished");
    }

    #[test]
    fn late_merge_waits_for_original_repository_even_with_the_same_pr_number() {
        let (mut state, tx) = pending();
        let ctx = egui::Context::default();
        let repo = state.repo.clone();
        let list = state.list.clone();
        state.reset_project();
        state.apply_response(
            &ctx,
            &[],
            Ok(Response::List("other/project".into(), list.clone())),
        );
        assert!(tx.send(Ok(Response::Merged(None))).is_ok());
        state.poll(&ctx, &[]);
        assert!(state.has_pulls());
        state.reset_project();
        state.poll(&ctx, &[]);
        state.apply_response(&ctx, &[], Ok(Response::List(repo, list)));
        state.poll(&ctx, &[]);
        assert!(!state.has_pulls());
        assert_eq!(state.list[0].status, PullStatus::Merged);
    }

    #[test]
    fn failed_merge_leaves_other_review_alone() {
        let (mut state, tx) = pending();
        let ctx = egui::Context::default();
        state.handle(Event::Close, &ctx, Path::new("."));
        assert!(
            tx.send(Err(Failure::Message("Checks failed".into())))
                .is_ok()
        );
        state.poll(&ctx, &[]);
        assert!(state.has_pulls() && state.error.is_none() && !state.visible());
        assert_eq!(
            state.choices[&248]
                .operation_error
                .as_ref()
                .map(|(_, m)| m.as_str()),
            Some("Checks failed")
        );
    }
}
