//! Path-free counters for one definition sweep. Store samples only on opt-in.
use crate::timing::detail;
use std::time::Instant;

use std::sync::atomic::{AtomicBool, Ordering};
pub(super) struct Stats<'a> {
    cancel: &'a AtomicBool,
    start: Instant,
    last: Instant,
    issued: usize,
    peak: usize,
    failed: usize,
    timeout: usize,
    cancelled: usize,
    samples: Vec<u128>,
    empty: usize,
    multiple: usize,
    rejected: usize,
}

impl<'a> Stats<'a> {
    pub(super) fn new(cancel: &'a AtomicBool) -> Self {
        let start = Instant::now();
        Self {
            cancel,
            start,
            last: start,
            issued: 0,
            peak: 0,
            failed: 0,
            timeout: 0,
            cancelled: 0,
            samples: Vec::new(),
            empty: 0,
            multiple: 0,
            rejected: 0,
        }
    }
    pub(super) fn sent(&mut self, pending: usize) {
        self.issued += 1;
        self.peak = self.peak.max(pending);
    }
    pub(super) fn timeout(&mut self) {
        self.timeout += 1;
    }
    pub(super) fn reply(
        &mut self,
        sent: Instant,
        message: &serde_json::Value,
        accepted: Option<&(String, u32)>,
    ) {
        self.samples.push(sent.elapsed().as_micros());
        if let Some(error) = message.get("error") {
            if matches!(error["code"].as_i64(), Some(-32802..=-32800)) {
                self.cancelled += 1;
            } else {
                self.failed += 1;
            }
        } else if accepted.is_none() {
            match &message["result"] {
                serde_json::Value::Null => self.empty += 1,
                serde_json::Value::Array(items) if items.is_empty() => self.empty += 1,
                serde_json::Value::Array(items) if items.len() > 1 => self.multiple += 1,
                _ => self.rejected += 1,
            }
        }
        if self.last.elapsed().as_secs() >= 2 {
            self.report();
            self.last = Instant::now();
        }
    }
    fn report(&self) {
        let replies = self.samples.len();
        let rate = u128::try_from(replies).unwrap_or_default() * 1000
            / self.start.elapsed().as_millis().max(1);
        detail(format_args!(
            "definitions issued={} replies={replies} completed={} failed={} cancelled={} timed_out={} pending={} peak={} replies_per_s={rate} elapsed_ms={}",
            self.issued,
            replies - self.failed - self.cancelled,
            self.failed,
            self.cancelled,
            self.timeout,
            self.issued - replies - self.timeout,
            self.peak,
            self.start.elapsed().as_millis()
        ));
    }
}
impl Drop for Stats<'_> {
    fn drop(&mut self) {
        self.report();
        detail(format_args!(
            "definitions empty={} multiple={} outside_or_invalid={}",
            self.empty, self.multiple, self.rejected
        ));
        let abandoned = self.issued - self.samples.len() - self.timeout;
        if abandoned > 0 {
            detail(format_args!(
                "abandoned={abandoned} job_cancelled={}",
                self.cancel.load(Ordering::Relaxed)
            ));
        }
        self.samples.sort_unstable();
        if let Some(max) = self.samples.last() {
            let percentile = |p: usize| self.samples[(self.samples.len() * p).div_ceil(100) - 1];
            detail(format_args!(
                "latency_us p50={} p95={} p99={} max={max}",
                percentile(50),
                percentile(95),
                percentile(99)
            ));
        }
    }
}
