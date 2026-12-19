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
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let result = work(&flag);
                if !flag.load(Ordering::Relaxed) && tx.send(result).is_ok() {
                    ctx.request_repaint();
                }
            })?;
        Ok(Self { cancel, rx })
    }

    pub(super) fn poll(slot: &mut Option<Self>) -> Option<T> {
        let result = slot.as_ref()?.rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        *slot = None;
        result.ok()
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
