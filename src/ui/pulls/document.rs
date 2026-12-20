//! Remote files are fetched on selection. A separate slot lets a cached PR
//! refresh its metadata without cancelling the file the user is reading.
use super::{Center, Changes, Failure, State, Worker, github};
use std::{sync::Arc, time::Instant};

#[derive(Default)]
pub(super) struct Load {
    file: Option<usize>,
    worker: Option<Worker<Result<(Center, String), Failure>>>,
    started: Option<Instant>,
    pub(super) error: Option<String>,
}

impl Load {
    pub(super) fn visible(&self) -> bool {
        self.worker.is_some()
            && self
                .started
                .is_some_and(|t| t.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY)
    }
}

impl Changes {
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

    fn install(&mut self, i: usize, center: Center, base: String) -> std::ops::Range<usize> {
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
        if self.recent.len() > 3
            && let Some(evicted) = self.recent.pop_front()
        {
            self.patches[evicted] = Center::None;
        }
        start..start + count
    }
}

impl State {
    pub(super) fn poll_document(&mut self, ctx: &egui::Context) {
        let Some(i) = self.file else { return };
        if self.document.file != Some(i) {
            self.document = Load::default();
            let Some(changes) = self.changes() else {
                return;
            };
            if !matches!(changes.patches.get(i), Some(Center::None)) {
                return;
            }
            let Some(api) = self.repositories.clone() else {
                return;
            };
            let repo = self.repo.clone();
            let revisions = changes.revisions.clone();
            let file = changes.files[i].clone();
            self.document.file = Some(i);
            self.document.started = Some(Instant::now());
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
            Ok(Ok((center, base))) => self.install_document(i, center, base),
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
        let local = self.visit.requested_hunk.take().unwrap_or(local);
        let range = changes.install(i, center, base);
        self.hunk = (!range.is_empty()).then(|| range.start + local.min(range.len() - 1));
        self.visit.changed = true;
        self.viewer.get_mut().reveal = self.hunk.is_some();
    }
}
