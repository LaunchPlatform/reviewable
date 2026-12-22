//! Merge jobs outlive the view that started them. Only their own PR receives results.
use super::{Failure, PullStatus, Request, Response, State, Worker, github};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct Job {
    number: u64,
    pub(super) repo: String,
    root: PathBuf,
    pub(super) catalog_stale: bool,
    source: Option<github::Branch>,
    pub(super) gate: github::MergeGate,
    started: Instant,
    pub(super) worker: Option<Worker<Result<Response, Failure>>>,
}

impl Job {
    pub(super) fn visible(&self) -> bool {
        self.started.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY
    }
}

impl State {
    pub(in crate::ui) fn reset_project(&mut self) {
        for job in &mut self.merges {
            job.catalog_stale = true;
        }
        *self = Self {
            merges: std::mem::take(&mut self.merges),
            repositories: self.repositories.clone(),
            ..Self::default()
        };
    }

    pub(super) fn merging(&self, n: u64) -> Option<&Job> {
        self.merges
            .iter()
            .find(|job| job.number == n && job.repo.eq_ignore_ascii_case(&self.repo))
    }

    pub(super) fn current_merge(&self) -> Option<&Job> {
        self.merging(self.number()?)
    }

    pub(super) fn merge(&mut self, ctx: &egui::Context, root: &Path) {
        if !std::mem::take(&mut self.confirm) || self.current_merge().is_some() {
            return;
        }
        let Some(p) = self.current().filter(|p| p.status == PullStatus::Open) else {
            return;
        };
        let Some(d) = self.details.as_ref().filter(|d| !d.conflict) else {
            return;
        };
        let Some(method) = self.merge_method(p, d) else {
            return;
        };
        let cleanup = d
            .source
            .as_ref()
            .filter(|_| self.auto_delete(p, d))
            .map(|branch| self.cleanup(branch.clone(), root));
        let revision = github::Revision::new(p, method, cleanup);
        let mut job = Job {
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
        let api = self.repositories.clone();
        self.error = None;
        self.choices.entry(job.number).or_default().merge_error = None;
        match Worker::start("merge-pull", ctx.clone(), move |cancel| {
            github::execute(api.as_ref(), request, cancel)
        }) {
            Ok(worker) => {
                self.refresh = super::ListRefresh::default();
                job.worker = Some(worker);
                self.merges.push(job);
                ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            }
            Err(err) => self.error = Some(Failure::Message(err.to_string())),
        }
    }

    pub(in crate::ui) fn cancel_merge(&mut self) {
        let Some(n) = self.number() else { return };
        self.merges.retain(|job| {
            job.number != n || !job.repo.eq_ignore_ascii_case(&self.repo) || !job.gate.claim()
        });
    }

    pub(super) fn poll_merges(&mut self, ctx: &egui::Context) {
        if let Some(Ok(Some(catalog))) = Worker::poll(&mut self.catalog_reload) {
            self.refreshed_branches = Some(catalog);
        }
        for i in (0..self.merges.len()).rev() {
            // Leave replies queued while a different project is active or the
            // original list is still loading. PR numbers are only unique per repo.
            if !self.repo.eq_ignore_ascii_case(&self.merges[i].repo) {
                continue;
            }
            let Some(reply) = Worker::poll(&mut self.merges[i].worker) else {
                continue;
            };
            let job = self.merges.swap_remove(i);
            let n = job.number;
            match reply {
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
                    if let Some(index) = self.list.iter().position(|p| p.number == n) {
                        self.list[index].status = PullStatus::Merged;
                        self.list_revision = self.list_revision.wrapping_add(1);
                        self.choices.entry(n).or_default().merged_at = Some(ctx.input(|i| i.time));
                        if self.selected == Some(index)
                            && self.commit.is_none()
                            && self.pending_review.is_none()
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
                        _ => "GitHub worker stopped. Refresh to check the merge status.".into(),
                    };
                    self.choices.entry(n).or_default().merge_error = Some(message);
                }
            }
        }
    }
}

#[cfg(any(test, feature = "storybook"))]
impl State {
    pub(super) fn mock_merge(&mut self, number: u64) {
        self.merges.push(Job {
            number,
            repo: self.repo.clone(),
            root: self.git_root.clone(),
            catalog_stale: false,
            source: self.details.as_ref().and_then(|d| d.source.clone()),
            gate: github::MergeGate::default(),
            started: Instant::now()
                .checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY)
                .unwrap_or_else(Instant::now),
            worker: None,
        });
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
        state.merges[0].worker = Some(Worker::fixture(std::sync::Arc::default(), rx));
        (state, tx)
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
        assert!(state.pending_review.is_some());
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
        assert!(state.list[0].status == PullStatus::Merged);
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
            state.choices[&248].merge_error.as_deref(),
            Some("Checks failed")
        );
    }
}
