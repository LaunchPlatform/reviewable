//! Merge jobs outlive the view that started them. Only their own PR receives results.
use super::{Failure, PullStatus, Request, Response, State, Worker, github};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct Job {
    number: u64,
    repo: String,
    root: PathBuf,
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
                self.generation += 1;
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
        for i in (0..self.merges.len()).rev() {
            let Some(reply) = Worker::poll(&mut self.merges[i].worker) else {
                continue;
            };
            let job = self.merges.swap_remove(i);
            if !self.repo.eq_ignore_ascii_case(&job.repo) {
                continue;
            }
            let n = job.number;
            match reply {
                Ok(Ok(Response::Merged(report))) => {
                    // A refresh started before completion can still contain this open PR.
                    self.generation += 1;
                    if self.git_root == job.root {
                        self.apply_pull_cleanup(n, job.source, report);
                    }
                    if let Some(index) = self.list.iter().position(|p| p.number == n) {
                        self.list[index].status = PullStatus::Merged;
                        self.list_revision = self.list_revision.wrapping_add(1);
                        self.choices.entry(n).or_default().merged_at = Some(Instant::now());
                        self.cache.retain(|(number, _)| *number != n);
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
            source: self.details.as_ref().and_then(|d| d.source.clone()),
            gate: github::MergeGate::default(),
            started: Instant::now()
                .checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY)
                .unwrap_or_else(Instant::now),
            worker: None,
        });
    }
}
