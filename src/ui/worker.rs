//! One outstanding result per slot. Dropping a slot stops the producer.
//! [`StreamWorker`] also carries updates sent before that result.
mod stream;

use crate::diagnostics::{Level, event, scope};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
#[cfg(test)]
pub(super) use stream::Fixture;
pub(super) use stream::{Reporter, StreamWorker};

fn run_job<T>(flag: &AtomicBool, sender: &mpsc::Sender<T>, work: impl FnOnce(&AtomicBool) -> T) {
    let _scope = scope("worker", "start");
    let result = work(flag);
    if flag.load(Ordering::Relaxed) {
        event(Level::Debug, "worker", "cancelled");
    } else if sender.send(result).is_err() {
        event(Level::Debug, "worker", "stale");
    } else {
        event(Level::Trace, "worker", "delivered");
    }
}

pub(super) struct Worker<T> {
    cancel: Option<Arc<AtomicBool>>,
    rx: mpsc::Receiver<T>,
}

impl<T: Send + 'static> Worker<T> {
    pub(super) fn start(
        name: &str,
        ctx: egui::Context,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(name, move || ctx.request_repaint(), move |flag| work(flag))
    }

    pub(super) fn spawn(
        name: &str,
        wake: impl FnOnce() + Send + 'static,
        work: impl FnOnce(&Arc<AtomicBool>) -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_thread(name, wake, move |flag, sender| {
            run_job(flag, sender, |_| work(flag));
        })
    }

    fn spawn_thread(
        name: &str,
        wake: impl FnOnce() + Send + 'static,
        run: impl FnOnce(&Arc<AtomicBool>, &mpsc::Sender<T>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Drop the channel before waking on unwind as well as success.
                let _wake = WakeOnDrop(Some(wake));
                let sender = tx;
                run(&flag, &sender);
            })
            .inspect_err(|_| event(Level::Error, "worker", "spawn_failed"))?;
        Ok(Self {
            cancel: Some(cancel),
            rx,
        })
    }

    #[cfg(any(test, feature = "storybook"))]
    pub(super) fn fixture(cancel: Arc<AtomicBool>, rx: mpsc::Receiver<T>) -> Self {
        Self {
            cancel: Some(cancel),
            rx,
        }
    }

    /// Only for a parent worker awaiting a parallel step. Never block the UI.
    pub(super) fn wait_on_worker(self, parent_cancel: &AtomicBool) -> Option<T> {
        while !parent_cancel.load(Ordering::Relaxed) {
            match self.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(result) => return Some(result),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        None
    }

    pub(super) fn poll(slot: &mut Option<Self>) -> Option<Result<T, mpsc::TryRecvError>> {
        let result = slot.as_ref()?.rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        // A delivered result can transfer ownership of a child worker.
        // Only an abandoned request should signal cancellation.
        if result.is_ok() {
            slot.as_mut()?.cancel = None;
        }
        *slot = None;
        Some(result)
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

struct WakeOnDrop<F: FnOnce()>(Option<F>);
impl<F: FnOnce()> Drop for WakeOnDrop<F> {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Visible,
    Inspect,
    Prefetch,
    Project,
}

struct Task {
    priority: Priority,
    cancel: Arc<AtomicBool>,
    run: Box<dyn FnOnce() + Send>,
}
type Queue = (std::sync::Mutex<Vec<Task>>, std::sync::Condvar);
static QUEUE: Queue = (std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new());
static POOL: std::sync::OnceLock<std::io::Result<()>> = std::sync::OnceLock::new();

fn dispatch(lane: usize) {
    let (lock, wake) = &QUEUE;
    loop {
        let mut tasks = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let task = loop {
            if let Some(i) = tasks
                .iter()
                .position(|t| lane != 0 || t.priority == Priority::Visible)
            {
                break tasks.remove(i);
            }
            tasks = wake
                .wait(tasks)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        };
        drop(tasks);
        if !task.cancel.load(Ordering::Relaxed) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task.run));
        }
    }
}

impl<T: Send + 'static> Worker<T> {
    /// Limit review CPU jobs to four, reserving a lane for visible documents.
    pub(super) fn queued(
        priority: Priority,
        ctx: egui::Context,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        POOL.get_or_init(|| {
            for i in 0..4 {
                std::thread::Builder::new()
                    .name(format!("review-{i}"))
                    .spawn(move || dispatch(i))?;
            }
            Ok(())
        })
        .as_ref()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let queued = std::time::Instant::now();
        let task = Task {
            priority,
            cancel: Arc::clone(&cancel),
            run: Box::new(move || {
                crate::timing::record(
                    match priority {
                        Priority::Visible => "queue-visible",
                        Priority::Prefetch => "queue-prefetch",
                        _ => "queue-analysis",
                    },
                    queued,
                );
                let _wake = WakeOnDrop(Some(move || ctx.request_repaint()));
                let sender = tx;
                run_job(&flag, &sender, work);
            }),
        };
        let mut tasks = QUEUE
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let i = tasks.partition_point(|t| t.priority <= priority);
        tasks.insert(i, task);
        QUEUE.1.notify_all();
        Ok(Self {
            cancel: Some(cancel),
            rx,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::Worker;
    use std::sync::mpsc;
    use std::time::Duration;
    #[cfg(test)]
    #[test]
    fn disconnected_is_terminal_and_distinct_from_pending() {
        let (tx, rx) = mpsc::channel::<()>();
        let mut slot = Some(Worker::fixture(std::sync::Arc::default(), rx));
        assert!(Worker::poll(&mut slot).is_none());
        drop(tx);
        assert_eq!(
            Worker::poll(&mut slot),
            Some(Err(mpsc::TryRecvError::Disconnected))
        );
        assert!(slot.is_none());
    }

    #[test]
    fn wake_follows_delivery_and_poll_consumes_once() {
        let (tx, rx) = mpsc::channel();
        let mut slot =
            Some(Worker::spawn("delivery", move || tx.send(()).unwrap(), |_| 42).unwrap());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(Worker::poll(&mut slot), Some(Ok(42)));
        assert!(slot.is_none());
        assert_eq!(Worker::poll(&mut slot), None);
    }
}
