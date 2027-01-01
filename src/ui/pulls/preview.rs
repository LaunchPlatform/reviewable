//! Read-only access to a trusted, pinned comparison while metadata refreshes.
//! This slot cannot supply review permissions, comments or merge state.
use super::{Changes, State, Worker, github, snapshot};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Preview {
    worker: Option<Worker<Option<Changes>>>,
    pub changes: Option<Changes>,
}

impl State {
    pub(super) fn start_preview(&mut self, ctx: &egui::Context, request: &github::Request) {
        self.preview = Preview::default();
        let github::Request::Details(repo, number, None, Some(author)) = request else {
            return;
        };
        let Some(pull) = self.current() else { return };
        if self.one_time_access
            || self.details.is_some()
            || self.commit.is_some()
            || !pull.trusted
            || !pull.status.is_open()
            || pull.number != *number
            || pull.identity.as_ref() != Some(author.as_ref())
            || repo != &self.repo
        {
            return;
        }
        let target = pull.into();
        let repo = repo.clone();
        let root = self.git_root.clone();
        self.preview.worker = Worker::start("cached-pr", ctx.clone(), move |cancel| {
            let _timer = crate::timing::Stage::worker("cached-pr");
            snapshot::cached(&root, &repo, &target, cancel)
        })
        .ok();
    }

    pub(super) fn poll_preview(&mut self) {
        if self.worker.is_some()
            && self.details.is_none()
            && self.commit.is_none()
            && self.current().is_some_and(|p| p.trusted)
            && let Some(Ok(Some(changes))) = Worker::poll(&mut self.preview.worker)
        {
            self.preview.changes = Some(changes);
            self.restore_file();
        }
    }

    pub(super) fn promote_preview(&mut self, details: &mut super::Details) {
        let Some(changes) = self.preview.changes.take() else {
            return;
        };
        // Keep already painted documents, but requeue a read that raced
        // fetching a missing blob in a partial clone.
        self.document = super::document::Load::default();
        self.warming = super::document::Warming::default();
        details.changes = Arc::new(changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pulls::Event;
    use std::path::Path;

    fn previewing() -> State {
        let mut state = State::sample();
        state.details = None;
        state.worker = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        state.preview.worker = Some(Worker::fixture(Arc::default(), rx));
        tx.send(Some((*State::sample().details.unwrap().changes).clone()))
            .ok()
            .unwrap();
        state.poll_preview();
        state.handle(Event::File(0), &egui::Context::default(), Path::new("."));
        state
    }

    #[test]
    fn preview_is_read_only_until_matching_metadata_arrives() {
        let mut state = previewing();
        assert!(state.details.is_none());
        assert_eq!(state.changes().unwrap().files[0].path, "src/nav.rs");
        assert!(state.blocked(&Event::Comment));
        assert!(state.blocked(&Event::SubmitReview));
        assert!(state.blocked(&Event::EditPending(0, "revised".into())));
        assert!(state.blocked(&Event::EditInline(0, "revised".into())));
        assert!(state.blocked(&Event::Merge));
        let mut fresh = State::sample();
        let mut details = fresh.details.take().unwrap();
        Arc::make_mut(&mut details.changes).patches.clear();
        state.install_details(&egui::Context::default(), fresh.list.remove(0), details);
        assert!(state.preview.changes.is_none());
        assert_eq!(state.file, Some(0));
        assert_eq!(state.details.unwrap().changes.patches.len(), 2);
    }

    #[test]
    fn returning_to_overview_keeps_the_preview() {
        let mut state = previewing();
        state.switch_view(crate::ui::pulls::PrTab::Overview, &egui::Context::default());
        assert!(state.changes().is_some());
        state.close_review();
        assert!(state.changes().is_none());
    }

    #[test]
    fn moved_head_drops_preview_and_follows_the_path() {
        let mut state = previewing();
        let mut fresh = State::sample();
        let mut details = fresh.details.take().unwrap();
        let changes = Arc::make_mut(&mut details.changes);
        changes.files.reverse();
        changes.patches.clear();
        fresh.list[0].head_oid = "moved".into();
        state.install_details(&egui::Context::default(), fresh.list.remove(0), details);
        assert_eq!(state.file, Some(1));
        assert!(state.preview.changes.is_none());
        assert!(state.changes().unwrap().patches.is_empty());
    }
}

#[test]
fn preview_follows_backward_navigation() {
    let mut state = State::sample();
    state.preview.changes = Some((*state.details.take().unwrap().changes).clone());
    state.select_file(1);
    state.select_file(0);
    assert!(state.changes().unwrap().direction < 0);
}
