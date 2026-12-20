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
