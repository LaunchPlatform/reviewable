use crate::analysis::{
    TrustChoice,
    hover::Client,
    recovery::{Job, Mode, Update},
};
use crate::symbols::SymbolIndex;
use crate::ui::ReviewApp;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Instant;

pub(in crate::ui) struct Refresh {
    // Each request owns a fresh channel. Dropping it retires all later replies.
    index: Weak<SymbolIndex>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Update>,
    pub(super) started: Instant,
    pub(super) title: &'static str,
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl ReviewApp {
    fn recovery_index(&self) -> Option<&Arc<SymbolIndex>> {
        let session = self.session.as_ref()?;
        if session.trust != TrustChoice::Trusted {
            return None;
        }
        if self.in_review() {
            self.pulls.recovery_index(session.trust)
        } else if self.analysis_wait.is_none() {
            Some(&session.index)
        } else {
            None
        }
    }

    pub(super) fn recover_dependencies(&mut self, client: &Weak<Client>, mode: Mode) {
        if self.dependency_refresh.is_some() {
            return;
        }
        let Some(index) = self.recovery_index() else {
            self.error = Some("Wait for Rust analysis to finish and try again.".into());
            return;
        };
        let Some(server) = index
            .rust_hover
            .as_ref()
            .filter(|s| Weak::ptr_eq(client, &Arc::downgrade(s)))
        else {
            return;
        };
        let Some(ctx) = self.repaint_ctx.get().cloned() else {
            return;
        };
        let (updates, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let wake = ctx.clone();
        if !server.recovery.submit(Job {
            index: Arc::clone(index),
            mode,
            cancel: Arc::clone(&cancel),
            updates,
            wake: Box::new(move || wake.request_repaint()),
        }) {
            self.error = Some(
                "Could not refresh Rust dependencies. Retry or reopen the project or PR.".into(),
            );
            return;
        }
        self.dependency_refresh = Some(Refresh {
            index: Arc::downgrade(index),
            cancel,
            rx,
            started: Instant::now(),
            title: if mode == Mode::Fetch {
                "Downloading Rust dependencies…"
            } else {
                "Reloading Cargo workspace…"
            },
        });
        ctx.request_repaint_after(self.progress_show_delay());
    }

    pub(super) fn poll_dependencies(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.dependency_refresh.take() else {
            return;
        };
        if !self
            .recovery_index()
            .is_some_and(|current| Weak::ptr_eq(&job.index, &Arc::downgrade(current)))
        {
            return;
        }
        loop {
            match job.rx.try_recv() {
                Ok(Update::Reloading) => job.title = "Reloading Cargo workspace…",
                Ok(Update::Refreshing) => job.title = "Refreshing Rust navigation…",
                Ok(Update::Done(Ok(index))) => {
                    if self.in_review() {
                        self.pulls.install_recovery(ctx, index);
                    } else if let Some(session) = &mut self.session {
                        session.index = index;
                        session.inspections.refresh_async(ctx, &session.index);
                        self.edge_cursor = None;
                    }
                    break;
                }
                Ok(Update::Done(Err(reason))) => {
                    self.error = Some(reason.into());
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("Rust dependency refresh stopped.".into());
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.dependency_refresh = Some(job);
                    break;
                }
            }
        }
    }
}
