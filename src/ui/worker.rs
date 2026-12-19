//! One outstanding result per slot. Dropping a slot stops the producer.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

pub(super) struct Worker<T> {
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<T>,
}

impl<T: Send + 'static> Worker<T> {
    pub(super) fn start(
        name: &str,
        ctx: egui::Context,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn(name, move || ctx.request_repaint(), work)
    }

    pub(super) fn spawn(
        name: &str,
        wake: impl FnOnce() + Send + 'static,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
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
                let result = work(&flag);
                if !flag.load(Ordering::Relaxed) {
                    let _ = sender.send(result);
                }
            })?;
        Ok(Self { cancel, rx })
    }

    #[cfg(test)]
    pub(super) fn fixture(cancel: Arc<AtomicBool>, rx: mpsc::Receiver<T>) -> Self {
        Self { cancel, rx }
    }

    pub(super) fn poll(slot: &mut Option<Self>) -> Option<Result<T, mpsc::TryRecvError>> {
        let result = slot.as_ref()?.rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        *slot = None;
        Some(result)
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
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

#[cfg(test)]
mod tests {
    use super::Worker;
    use std::sync::mpsc;
    use std::time::Duration;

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
