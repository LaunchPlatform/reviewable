//! Opt-in, local UI timings. Only the worker aggregates samples and writes stderr.
use std::io::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Summary {
    latest: Mutex<Option<String>>,
    dropped: AtomicUsize,
}

#[derive(Clone)]
struct Sender {
    queue: mpsc::SyncSender<Sample>,
    summary: Arc<Summary>,
}

/// Each recording owns its channel. Dropping it stops the worker without
/// waiting for stderr, and a restart gets a fresh summary and drop count.
#[derive(Default)]
pub(super) struct Recorder {
    sender: Option<Sender>,
    summary: Arc<Summary>,
}

impl Recorder {
    pub(super) fn enabled(&self) -> bool {
        self.sender.is_some()
    }

    pub(super) fn latest(&self) -> Option<String> {
        self.summary.latest.try_lock().ok()?.clone()
    }

    pub(super) fn toggle(&mut self) -> std::io::Result<()> {
        if self.sender.take().is_some() {
            return Ok(());
        }
        let (queue, rx) = mpsc::sync_channel(256);
        let summary = Arc::new(Summary::default());
        let worker = Arc::clone(&summary);
        std::thread::Builder::new()
            .name("ui-metrics".into())
            .spawn(move || report(&rx, &worker))?;
        self.summary = Arc::clone(&summary);
        self.sender = Some(Sender { queue, summary });
        Ok(())
    }

    pub(super) fn begin(&self) -> Pass {
        Pass {
            start: self.sender.as_ref().map(|_| Instant::now()),
            ..Pass::default()
        }
    }
}

#[derive(Default)]
pub(super) struct Pass {
    start: Option<Instant>,
    retry: bool,
    pub(super) top: Duration,
    pub(super) status: Duration,
    pub(super) sidebar: Duration,
    pub(super) document: Duration,
    pub(super) tool_dock: Duration,
}

struct Sample {
    frame: u64,
    total: Duration,
    pass: Pass,
    causes: Vec<egui::RepaintCause>,
}

pub(super) struct Clock(Option<Instant>);

impl Clock {
    pub(super) fn elapsed(self) -> Duration {
        self.0.map_or(Duration::ZERO, |start| start.elapsed())
    }
}

impl Pass {
    pub(super) fn clock(&self) -> Clock {
        Clock(self.start.map(|_| Instant::now()))
    }

    pub(super) fn finish(self, ctx: &egui::Context, recorder: &Recorder) {
        if let Some(tx) = &recorder.sender {
            self.submit(ctx, tx);
        }
    }

    fn submit(self, ctx: &egui::Context, tx: &Sender) {
        let Some(start) = self.start else { return };
        let sample = Sample {
            total: start.elapsed(),
            frame: ctx.cumulative_frame_nr(),
            pass: self,
            causes: ctx.repaint_causes(),
        };
        ctx.plugin_or_default::<Pending>().lock().0 = Some((sample, tx.clone()));
    }
}

// A plugin such as the copy menu can request a retry after paint_ui returns.
// Keep the original timings but wait for egui's final pass decision.
#[derive(Default)]
struct Pending(Option<(Sample, Sender)>);

impl egui::Plugin for Pending {
    fn debug_name(&self) -> &'static str {
        "UI metrics"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some((mut sample, tx)) = self.0.take() else {
            return;
        };
        let platform = &output.platform_output;
        sample.pass.retry = platform.requested_discard()
            && platform.num_completed_passes < ctx.options(|o| o.max_passes.get());
        if tx.queue.try_send(sample).is_err() {
            tx.summary.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct Window {
    deadline: Option<Instant>,
    retry: bool,
    frames: Vec<[Duration; 6]>,
    last: Option<u64>,
    passes: usize,
    requests: std::collections::BTreeMap<(&'static str, u32), usize>,
}

impl Window {
    // Use the end of the first pass as the frame timestamp. A slow stderr
    // consumer can receive several seconds of samples in one burst.
    fn add(&mut self, sample: Sample) -> Option<Self> {
        let captured = sample.pass.start.expect("only enabled passes are sent") + sample.total;
        let previous = (self.last != Some(sample.frame)
            && self.deadline.is_some_and(|end| captured >= end))
        .then(|| std::mem::take(self));
        self.deadline
            .get_or_insert(captured + Duration::from_secs(1));
        self.retry = sample.pass.retry;
        if self.last.replace(sample.frame) != Some(sample.frame) {
            self.frames.push([Duration::ZERO; 6]);
        }
        self.passes += 1;
        let frame = self
            .frames
            .last_mut()
            .expect("a pass starts or continues a frame");
        let pass = sample.pass;
        frame[0] += sample.total;
        frame[1] += pass.sidebar;
        frame[2] += pass.document;
        frame[3] += pass.tool_dock;
        frame[4] += pass.top;
        frame[5] += pass.status;
        for cause in sample.causes {
            // Never print arbitrary paths or reason text.
            let source = cause
                .file
                .strip_prefix("src/ui/")
                .or_else(|| cause.file.strip_prefix("src\\ui\\"))
                .unwrap_or("external");
            *self.requests.entry((source, cause.line)).or_default() += 1;
        }
        previous
    }

    fn summary(&self, elapsed: Duration) -> String {
        let n = self.frames.len();
        let hz = f64::from(u32::try_from(n).unwrap_or(u32::MAX)) / elapsed.as_secs_f64();
        let p95 = |column: usize| {
            let mut times: Vec<_> = self.frames.iter().map(|f| f[column]).collect();
            times.sort_unstable();
            times[(95 * n).div_ceil(100) - 1].as_secs_f64() * 1000.0
        };
        let over = |rate: u32| {
            self.frames
                .iter()
                .filter(|f| f[0] > Duration::from_secs(1) / rate)
                .count()
        };
        let peak = self
            .frames
            .iter()
            .map(|f| f[0])
            .max()
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0;
        let request = self
            .requests
            .iter()
            .max_by_key(|(_, count)| *count)
            .map_or_else(
                || "none".to_owned(),
                |((file, line), count)| format!("{file}:{line}x{count}"),
            );
        format!(
            "UI {hz:.1} fps {n} frames/{} passes | p95 ms total {:.2} sidebar {:.2} document {:.2} tool_dock {:.2} top {:.2} status {:.2} | max {peak:.2} | over 60/120 Hz {}/{} | top request {request}",
            self.passes,
            p95(0),
            p95(1),
            p95(2),
            p95(3),
            p95(4),
            p95(5),
            over(60),
            over(120)
        )
    }
}

// A previous session may still be blocked on a full stderr pipe. Only
// one worker may wait on it. New sessions still publish to Diagnostics.
static TERMINAL_WRITE: Mutex<()> = Mutex::new(());

fn print_window(window: &Window, shared: &Summary) {
    let summary = window.summary(Duration::from_secs(1));
    let dropped = shared.dropped.swap(0, Ordering::Relaxed);
    let line = format!("{summary} | dropped {dropped}");
    if let Ok(mut latest) = shared.latest.lock() {
        *latest = Some(line.clone());
    }
    if let Ok(_guard) = TERMINAL_WRITE.try_lock() {
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }
}

fn report(rx: &mpsc::Receiver<Sample>, shared: &Summary) {
    let mut window = Window::default();
    loop {
        // A discarded pass is incomplete. Wait for its retry even when
        // the reporting deadline falls between the two passes.
        let sample = if let Some(end) = window.deadline
            && !window.retry
        {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(sample) => sample,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    print_window(&window, shared);
                    window = Window::default();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            let Ok(sample) = rx.recv() else { return };
            sample
        };
        if let Some(previous) = window.add(sample) {
            print_window(&previous, shared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_terminal_does_not_block_the_next_recording() {
        let guard = TERMINAL_WRITE.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut window = Window::default();
            window.frames.push([Duration::ZERO; 6]);
            let shared = Summary::default();
            print_window(&window, &shared);
            tx.send(shared.latest.into_inner().unwrap()).unwrap();
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(guard);
        worker.join().unwrap();
        assert!(result.unwrap().is_some(), "missing in-app summary");
    }

    #[test]
    fn discard_after_paint_keeps_the_worker_waiting_for_the_retry() {
        let (queue, rx) = mpsc::sync_channel(4);
        let tx = Sender {
            queue,
            summary: Arc::default(),
        };
        let ctx = egui::Context::default();
        ctx.on_end_pass(
            "late discard",
            std::sync::Arc::new(|ctx| {
                if ctx.current_pass_index() == 0 {
                    ctx.request_discard("restore selection");
                }
            }),
        );
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let pass = Pass {
                start: Some(Instant::now()),
                ..Pass::default()
            };
            pass.submit(ui.ctx(), &tx);
        });
        output.textures_delta.clear();
        assert_eq!(output.platform_output.num_completed_passes, 2);
        assert!(
            rx.try_recv().unwrap().pass.retry,
            "first pass was discarded by a plugin"
        );
        assert!(
            !rx.try_recv().unwrap().pass.retry,
            "last pass was displayed"
        );
    }

    #[test]
    fn a_retry_past_the_deadline_still_counts_as_one_slow_frame() {
        let origin = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        let mut window = Window::default();
        let mut add = |frame, offset, millis, retry| {
            window.add(Sample {
                frame,
                total: Duration::from_millis(millis),
                pass: Pass {
                    start: Some(origin + Duration::from_millis(offset)),
                    retry,
                    ..Pass::default()
                },
                causes: Vec::new(),
            })
        };
        assert!(add(0, 0, 1, false).is_none());
        assert!(add(1, 985, 10, true).is_none());
        assert!(add(1, 995, 8, false).is_none());
        let summary = add(2, 1004, 2, false)
            .unwrap()
            .summary(Duration::from_secs(1));
        assert!(summary.contains("2 frames/3 passes"), "{summary}");
        assert!(
            summary.contains("max 18.00 | over 60/120 Hz 1/1"),
            "{summary}"
        );
        let current = window.summary(Duration::from_secs(1));
        assert!(
            current.contains("1 frames/1 passes") && current.contains("max 2.00"),
            "{current}"
        );
    }

    #[test]
    fn multiple_passes_share_a_budget_and_outliers_remain_visible() {
        let mut window = Window::default();
        let origin = Instant::now();
        let mut add = |frame, millis| {
            let _ = window.add(Sample {
                frame,
                total: Duration::from_millis(millis),
                pass: Pass {
                    start: Some(origin),
                    ..Pass::default()
                },
                causes: Vec::new(),
            });
        };
        add(0, 10);
        add(0, 8);
        add(1, 9);
        for frame in 2..40 {
            add(frame, 2);
        }
        let summary = window.summary(Duration::from_secs(1));
        assert!(
            summary.contains("40.0 fps 40 frames/41 passes"),
            "{summary}"
        );
        assert!(summary.contains("p95 ms total 2.00"), "{summary}");
        assert!(
            summary.contains("max 18.00 | over 60/120 Hz 1/2"),
            "{summary}"
        );
    }
}
