//! Warm full files while the overview is visible. A separate slot lets a cached PR
//! refresh its metadata without cancelling the file the user is reading.
use super::{Center, Changes, Failure, State, Worker, github};
use std::sync::Arc;

const FILE_LIMIT: usize = 3;

#[derive(Default)]
pub(super) struct Load {
    file: Option<usize>,
    started: Option<std::time::Instant>,
    worker: Option<Worker<Result<(Center, String), Failure>>>,

    pub(super) error: Option<String>,
}

impl Load {
    pub(super) fn started_for(&self, i: usize) -> Option<std::time::Instant> {
        self.started
            .filter(|_| self.file == Some(i) && self.worker.is_some())
    }
    pub(super) fn select(&mut self, i: usize) {
        // Adopt an in-flight prefetch instead of restarting it.
        if self.file != Some(i) || self.error.is_some() {
            *self = Self::default();
        }
    }
}

impl Changes {
    fn next_file(&self, selected: Option<usize>) -> Option<usize> {
        let missing = |i: &usize| matches!(self.patches.get(*i), Some(Center::None));
        if let Some(i) = selected {
            // Always prioritize the requested file. Read ahead at most one file.
            return [i, i + 1].into_iter().find(missing);
        }
        if self.recent.len() >= FILE_LIMIT {
            return None;
        }
        (0..FILE_LIMIT).find(missing)
    }

    pub(super) fn index_file(&mut self, patch: Option<&str>) {
        let i = self.patches.len();
        let count = patch.map_or(1, |text| {
            crate::diff::hunk_marks(&crate::diff::parse_unified(text).lines)
                .len()
                .max(1)
        });
        self.files[i].hunk_count = count;
        self.hunks.extend((0..count).map(|h| (i, h)));
        self.patches.push(Center::None);
    }

    fn install(
        &mut self,
        i: usize,
        center: Center,
        base: String,
        selected: Option<usize>,
    ) -> std::ops::Range<usize> {
        self.revisions.base = base;
        self.revisions.find_merge_base = false;
        let count = match &center {
            Center::Diff { cache, .. } => cache.hunk_marks.len(),
            _ => 0,
        };
        let start = self.hunks.partition_point(|&(file, _)| file < i);
        let old = self.files[i].hunk_count;
        self.hunks
            .splice(start..start + old, (0..count).map(|h| (i, h)));
        self.files[i].hunk_count = count;
        self.patches[i] = center;
        self.recent.push_back(i);
        if self.recent.len() > FILE_LIMIT
            && let Some(slot) = self.recent.iter().position(|&j| Some(j) != selected)
            && let Some(evicted) = self.recent.remove(slot)
        {
            self.patches[evicted] = Center::None;
        }
        start..start + count
    }
}

impl State {
    pub(super) fn poll_document(&mut self, ctx: &egui::Context) {
        if !self.approved_once && !self.current().is_some_and(|p| p.trusted) {
            self.document = Load::default();
            return;
        }
        let Some(i) = self.changes().and_then(|c| c.next_file(self.file)) else {
            self.document = Load::default();
            return;
        };
        if self.document.file != Some(i) {
            self.document = Load::default();
            let Some(changes) = self.changes() else {
                return;
            };
            let Some(api) = self.repositories.clone() else {
                return;
            };
            let repo = self.repo.clone();
            let revisions = changes.revisions.clone();
            let file = changes.files[i].clone();
            self.document.file = Some(i);
            self.document.started = Some(std::time::Instant::now());
            ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            match Worker::start("pull-file", ctx.clone(), move |cancel| {
                github::document(&api, &repo, revisions, &file, cancel)
            }) {
                Ok(job) => self.document.worker = Some(job),
                Err(err) => self.document.error = Some(err.to_string()),
            }
        }
        let Some(result) = Worker::poll(&mut self.document.worker) else {
            return;
        };
        match result {
            Ok(Ok((center, base))) => {
                self.install_document(i, center, base);
                ctx.request_repaint();
            }
            Ok(Err(Failure::Message(msg))) => self.document.error = Some(msg),
            _ => {
                self.document.error =
                    Some("Could not load this file. Check your GitHub access.".into());
            }
        }
    }

    fn install_document(&mut self, i: usize, center: Center, base: String) {
        let changes = if let Some((_, changes)) = &mut self.commit {
            changes
        } else if let Some(details) = &mut self.details {
            Arc::make_mut(&mut details.changes)
        } else {
            return;
        };
        let local = self
            .hunk
            .and_then(|h| changes.hunks.get(h))
            .map_or(0, |&(_, h)| h);
        let range = changes.install(i, center, base, self.file);
        if self.file != Some(i) {
            // Read-ahead only touches files after the cursor, never its hunk.
            return;
        }
        let local = self.visit.requested_hunk.take().unwrap_or(local);
        self.hunk = (!range.is_empty()).then(|| range.start + local.min(range.len() - 1));
        self.visit.changed = true;
        self.viewer.get_mut().reveal = self.hunk.is_some();
    }
}

#[test]
fn commit_review_reopens_with_code_on_the_first_frame() {
    use super::{CommitSelection, Event, Tab};
    let mut state = State::sample();
    let ctx = egui::Context::default();
    let root = std::path::Path::new(".");
    let selection = CommitSelection::One {
        oid: "f0f0abc".into(),
    };
    state.commit = Some((selection.clone(), state.changes().unwrap().clone()));
    state.select_file(0);
    let id = state.review_document().unwrap().id();
    state.handle(Event::Tab(Tab::Commits), &ctx, root);
    state.load_commit(0, selection, &ctx);
    assert_eq!(state.review_document().map(Center::id), Some(id));
}
