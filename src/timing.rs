//! Optional path-free review timings. Never write to stderr on the UI thread.
use std::{
    io::Write,
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
};

type Sample = (&'static str, Duration);
static SAMPLES: OnceLock<Option<mpsc::SyncSender<Sample>>> = OnceLock::new();

pub(crate) fn record(stage: &'static str, start: Instant) {
    if let Some(Some(tx)) = SAMPLES.get() {
        let _ = tx.try_send((stage, start.elapsed()));
    }
}

pub(crate) struct Stage(&'static str, Instant);
impl Stage {
    pub(crate) fn worker(name: &'static str) -> Self {
        SAMPLES.get_or_init(|| {
            if std::env::var("REVIEWABLE_CACHE_DIAGNOSTICS").as_deref() != Ok("1") {
                return None;
            }
            let (tx, rx) = mpsc::sync_channel::<Sample>(128);
            std::thread::Builder::new()
                .name("review-timing".into())
                .spawn(move || {
                    for (stage, duration) in rx {
                        let _ = writeln!(std::io::stderr().lock(), "review {stage} {duration:?}");
                    }
                })
                .ok()?;
            Some(tx)
        });
        Self(name, Instant::now())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        record(self.0, self.1);
    }
}

/// A separate channel for each request keeps superseded workers out of the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Starting,
    Metadata,
    Setup,
    Checking,
    Fetch,
    MergeBase,
    Objects,
    Changes,
    Ranges,
}

#[derive(Default)]
pub(crate) struct Progress(pub Option<mpsc::Sender<Phase>>);

impl Progress {
    pub(crate) fn enter(&self, phase: Phase) -> Stage {
        if let Some(tx) = &self.0 {
            let _ = tx.send(phase);
        }
        Stage::worker(match phase {
            Phase::Starting => "review-open",
            Phase::Metadata => "review-metadata",
            Phase::Setup => "open-store",
            Phase::Checking => "check-revisions",
            Phase::Fetch => "fetch",
            Phase::MergeBase => "resolve-base",
            Phase::Objects => "prepare-objects",
            Phase::Changes => "changed-files",
            Phase::Ranges => "review-ranges",
        })
    }
}
