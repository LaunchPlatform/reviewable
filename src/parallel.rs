//! Bounded CPU work inside an existing cancellable background job.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

pub(crate) fn workers(setting: &str) -> usize {
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    limit(std::env::var(setting).ok().as_deref(), cpus)
}

fn limit(value: Option<&str>, cpus: usize) -> usize {
    value
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map_or_else(|| cpus.saturating_sub(1).clamp(1, 16), |n| n.min(64))
}

/// Pull inputs on the caller (gitoxide repositories are thread-local).
/// Report completions immediately but publish results in snapshot order.
pub(crate) fn map<T: Send, R: Send, S: Default>(
    inputs: impl ExactSizeIterator<Item = T>,
    cancel: &AtomicBool,
    work: impl Fn(&mut S, T) -> R + Sync,
    progress: impl FnMut(usize),
) -> Option<Vec<R>> {
    map_with(
        workers("REVIEWABLE_INDEX_THREADS"),
        inputs,
        cancel,
        work,
        progress,
    )
}

fn map_with<T: Send, R: Send, S: Default>(
    workers: usize,
    inputs: impl ExactSizeIterator<Item = T>,
    cancel: &AtomicBool,
    work: impl Fn(&mut S, T) -> R + Sync,
    mut progress: impl FnMut(usize),
) -> Option<Vec<R>> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let total = inputs.len();
    let count = workers.min(total);
    std::thread::scope(|scope| {
        let (jobs, queue) = mpsc::channel::<(usize, T)>();
        let queue = std::sync::Arc::new(Mutex::new(queue));
        let (done, results) = mpsc::channel();
        let mut active = 0;
        let threads = if count > 1 { count } else { 0 };
        for _ in 0..threads {
            let (queue, done, work) = (std::sync::Arc::clone(&queue), done.clone(), &work);
            if std::thread::Builder::new()
                .name("reviewable-index-file".into())
                .spawn_scoped(scope, move || {
                    let mut state = S::default();
                    loop {
                        let job = queue.lock().expect("index queue poisoned").recv();
                        let Ok((slot, input)) = job else { break };
                        let value =
                            (!cancel.load(Ordering::Relaxed)).then(|| work(&mut state, input));
                        if done.send((slot, value)).is_err() {
                            break;
                        }
                    }
                })
                .is_err()
            {
                break;
            }
            active += 1;
        }
        drop(done);
        drop(queue);
        if active == 0 {
            let mut state = S::default();
            return inputs
                .enumerate()
                .map(|(i, input)| {
                    if cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    let result = work(&mut state, input);
                    progress(i + 1);
                    (!cancel.load(Ordering::Relaxed)).then_some(result)
                })
                .collect();
        }
        let mut output: Vec<_> = (0..total).map(|_| None).collect();
        let mut completed = 0;
        let mut receive = || {
            let (slot, value) = results.recv().ok()?;
            output[slot] = Some(value?);
            completed += 1;
            progress(completed);
            Some(())
        };
        // Keep at most two source buffers per worker in flight. Closing
        // the queue before draining also releases idle workers on failure.
        let capacity = 2 * active;
        for (slot, input) in inputs.enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if slot >= capacity {
                receive()?;
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
            }
            jobs.send((slot, input)).ok()?;
        }
        drop(jobs);
        for _ in 0..total.min(capacity) {
            receive()?;
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        output.into_iter().collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_leave_headroom_and_bound_overrides() {
        assert_eq!(limit(None, 1), 1);
        assert_eq!(limit(Some("0"), 32), 16);
        assert_eq!(limit(Some("invalid"), 128), 16);
        assert_eq!(limit(Some("24"), 32), 24);
        assert_eq!(limit(Some("999"), 32), 64);
    }

    #[test]
    fn workers_overlap_but_publish_in_input_order() {
        let gate = std::sync::Barrier::new(2);
        let mut progress = Vec::new();
        let output = map_with(
            2,
            0..8_usize,
            &AtomicBool::new(false),
            |(): &mut (), slot| {
                if slot < 2 {
                    gate.wait();
                }
                slot * slot
            },
            |n| progress.push(n),
        );
        assert_eq!(output, Some(vec![0, 1, 4, 9, 16, 25, 36, 49]));
        assert_eq!(progress, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn cancelling_stops_read_ahead_and_discards_partial_results() {
        let cancel = AtomicBool::new(false);
        let mut reads = 0;
        let inputs = (0..100).inspect(|_| reads += 1);
        let output = map_with(
            2,
            inputs,
            &cancel,
            |(): &mut (), i| i,
            |_| cancel.store(true, Ordering::Relaxed),
        );
        assert!(output.is_none());
        assert!(reads < 100, "the producer kept reading after cancellation");
    }
}
