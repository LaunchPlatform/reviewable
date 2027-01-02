//! A worker that sends updates before its final result.
use super::{Worker, run_job};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

enum Message<U, T> {
    Update(U),
    Done(T),
}

/// One background job that reports updates of type `U` and ends with `T`.
///
/// Dropping it cancels the job and discards every message not yet polled, so
/// replacing the worker in a slot is enough to supersede the previous job.
pub(in crate::ui) struct StreamWorker<U, T> {
    worker: Worker<Message<U, T>>,
    ended: bool,
}

/// The running job's connection to its [`StreamWorker`].
pub(in crate::ui) struct Reporter<'a, U> {
    cancel: &'a AtomicBool,
    send: &'a (dyn Fn(U) + Sync),
}

impl<U> Reporter<'_, U> {
    /// Set once the owner drops the worker. Pass it to cancellable work.
    pub(in crate::ui) fn cancel_flag(&self) -> &AtomicBool {
        self.cancel
    }

    /// Queues an update and wakes the owner. Ignored after cancellation.
    pub(in crate::ui) fn report(&self, update: U) {
        (self.send)(update);
    }
}

/// The job ended without a result, for example because it panicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct Stopped;

/// Messages received since the previous poll, in the order they were sent.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::ui) struct Batch<U, T> {
    pub(in crate::ui) updates: Vec<U>,
    /// Present in the one poll that observes the end of the job.
    pub(in crate::ui) outcome: Option<Result<T, Stopped>>,
}

impl<U: Send + 'static, T: Send + 'static> StreamWorker<U, T> {
    /// Runs `work` on a named thread. `wake` follows each update and the end
    /// of the job, including a panic.
    pub(in crate::ui) fn spawn(
        name: &str,
        wake: impl Fn() + Send + Sync + 'static,
        work: impl FnOnce(&Reporter<'_, U>) -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        let wake = Arc::new(wake);
        let finish = Arc::clone(&wake);
        let worker = Worker::spawn_thread(
            name,
            move || finish(),
            move |flag, sender| {
                let send = |update| {
                    if !flag.load(Ordering::Relaxed) && sender.send(Message::Update(update)).is_ok()
                    {
                        wake();
                    }
                };
                let reporter = Reporter {
                    cancel: flag,
                    send: &send,
                };
                run_job(flag, sender, |_| Message::Done(work(&reporter)));
            },
        )?;
        Ok(Self {
            worker,
            ended: false,
        })
    }

    /// Drains queued messages without blocking. Polls after the outcome
    /// return an empty batch.
    pub(in crate::ui) fn poll(&mut self) -> Batch<U, T> {
        let mut updates = Vec::new();
        if self.ended {
            return Batch {
                updates,
                outcome: None,
            };
        }
        let outcome = loop {
            match self.worker.rx.try_recv() {
                Ok(Message::Update(update)) => updates.push(update),
                Ok(Message::Done(result)) => break Some(Ok(result)),
                Err(mpsc::TryRecvError::Empty) => break None,
                Err(mpsc::TryRecvError::Disconnected) => break Some(Err(Stopped)),
            }
        };
        self.ended = outcome.is_some();
        Batch { updates, outcome }
    }
}

/// Test control over a [`StreamWorker`] that runs no thread.
#[cfg(test)]
pub(in crate::ui) struct Fixture<U, T> {
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<Message<U, T>>,
}

#[cfg(test)]
impl<U, T> StreamWorker<U, T> {
    pub(in crate::ui) fn fixture() -> (Self, Fixture<U, T>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            cancel: Some(Arc::clone(&cancel)),
            rx,
        };
        let stream = Self {
            worker,
            ended: false,
        };
        (stream, Fixture { cancel, tx })
    }
}

#[cfg(test)]
impl<U, T> Fixture<U, T> {
    pub(in crate::ui) fn report(&self, update: U) {
        let _ = self.tx.send(Message::Update(update));
    }

    pub(in crate::ui) fn finish(&self, result: T) {
        let _ = self.tx.send(Message::Done(result));
    }

    pub(in crate::ui) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn waker() -> (impl Fn() + Send + Sync + 'static, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        (
            move || {
                let _ = tx.send(());
            },
            rx,
        )
    }

    fn wait_for_cancel(reporter: &Reporter<'_, u8>) {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while !reporter.cancel_flag().load(Ordering::Relaxed) {
            assert!(
                std::time::Instant::now() < deadline,
                "worker was never cancelled"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn updates_arrive_in_order_before_the_result_and_each_wakes_the_owner() {
        let (wake, woken) = waker();
        let (release, gate) = mpsc::channel::<()>();
        let mut worker = StreamWorker::spawn("stream-order", wake, move |reporter| {
            reporter.report(1);
            reporter.report(2);
            gate.recv_timeout(TIMEOUT).unwrap();
            reporter.report(3);
            "done"
        })
        .unwrap();

        woken.recv_timeout(TIMEOUT).unwrap();
        woken.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            worker.poll(),
            Batch {
                updates: vec![1, 2],
                outcome: None
            }
        );
        assert!(
            worker.poll().updates.is_empty(),
            "updates are delivered once"
        );

        release.send(()).unwrap();
        woken.recv_timeout(TIMEOUT).unwrap();
        woken.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            worker.poll(),
            Batch {
                updates: vec![3],
                outcome: Some(Ok("done"))
            }
        );
        assert_eq!(
            worker.poll().outcome,
            None,
            "a delivered result is not reported again as a stopped job"
        );
    }

    #[test]
    fn dropping_the_worker_cancels_the_job_and_silences_later_updates() {
        let (wake, woken) = waker();
        let (seen, observed) = mpsc::channel();
        let worker = StreamWorker::spawn("stream-cancel", wake, move |reporter| {
            reporter.report(1);
            wait_for_cancel(reporter);
            reporter.report(2);
            seen.send(()).unwrap();
        })
        .unwrap();

        woken.recv_timeout(TIMEOUT).unwrap();
        drop(worker);
        observed.recv_timeout(TIMEOUT).unwrap();
        woken.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            woken.recv_timeout(TIMEOUT),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "only the final wake follows cancellation"
        );
    }

    #[test]
    fn a_panic_keeps_earlier_updates_and_reports_that_the_job_stopped() {
        let (wake, woken) = waker();
        let mut worker: StreamWorker<u8, ()> =
            StreamWorker::spawn("stream-panic", wake, |reporter| {
                reporter.report(7);
                panic!("simulated worker failure");
            })
            .unwrap();

        woken.recv_timeout(TIMEOUT).unwrap();
        woken.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            worker.poll(),
            Batch {
                updates: vec![7],
                outcome: Some(Err(Stopped))
            }
        );
    }
}
