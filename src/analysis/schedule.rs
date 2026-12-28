//! One bounded snapshot inventory. Priority changes only move cursors into
//! existing slot lists and never enqueue additional work.
use super::{AnalysisQuery, SemanticLink};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default, Debug)]
pub(crate) struct Focus(Arc<Mutex<(String, String)>>);

impl Focus {
    pub(crate) fn update(&self, file: &str, target: &str) {
        if let Ok(mut current) = self.0.try_lock() {
            if current.0 != file {
                file.clone_into(&mut current.0);
            }
            if current.1 != target {
                target.clone_into(&mut current.1);
            }
        }
    }
}

pub(crate) struct Sweep<'a> {
    pub(crate) publish: &'a mut dyn FnMut(Vec<SemanticLink>) -> Result<(), ()>,
}

#[derive(Default)]
struct List {
    slots: Vec<usize>,
    cursor: usize,
}

impl List {
    fn next(&mut self, sent: &[bool]) -> Option<usize> {
        while let Some(&slot) = self.slots.get(self.cursor) {
            self.cursor += 1;
            if !sent[slot] {
                return Some(slot);
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Schedule<'a> {
    all: List,
    files: HashMap<&'a str, List>,
    names: HashMap<&'a str, List>,
    sent: Vec<bool>,
    issued: usize,
}

impl<'a> Schedule<'a> {
    pub(super) fn new(
        queries: &'a [AnalysisQuery],
        focus: Option<&Focus>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Self {
        let mut schedule = Self {
            sent: vec![false; queries.len()],
            ..Self::default()
        };
        let mut seen = HashSet::new();
        for (slot, q) in queries.iter().enumerate() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            if !seen.insert((q.file.as_str(), q.start)) {
                continue;
            }
            schedule.all.slots.push(slot);
            if focus.is_some() {
                schedule.files.entry(&q.file).or_default().slots.push(slot);
                schedule.names.entry(&q.name).or_default().slots.push(slot);
            }
        }
        schedule
    }

    pub(super) fn total(&self) -> usize {
        self.all.slots.len()
    }

    pub(super) fn next(&mut self, focus: Option<&Focus>) -> Option<usize> {
        // Reserve every fourth dispatch for the original unresolved-first order.
        let priority = focus.filter(|_| self.issued % 4 != 3).and_then(|focus| {
            let current = focus.0.try_lock().ok()?;
            let file = self.files.get_mut(current.0.as_str());
            let target = self.names.get_mut(current.1.as_str());
            let (first, second) = if self.issued % 4 == 1 {
                (target, file)
            } else {
                (file, target)
            };
            drop(current);
            first
                .and_then(|l| l.next(&self.sent))
                .or_else(|| second.and_then(|l| l.next(&self.sent)))
        });
        let slot = priority.or_else(|| self.all.next(&self.sent))?;
        self.sent[slot] = true;
        self.issued += 1;
        Some(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_visible_files_preserves_fairness_and_drains_the_tail() {
        let queries: Vec<_> = (0..5000)
            .map(|start| AnalysisQuery {
                file: format!("{}.rs", start / 1000),
                name: if start == 3500 {
                    "selected".into()
                } else {
                    "method".into()
                },
                start,
                end: start + 1,
                macro_call: false,
            })
            .collect();
        let focus = Focus::default();
        let mut schedule = Schedule::new(
            &queries,
            Some(&focus),
            &std::sync::atomic::AtomicBool::default(),
        );
        focus.update("4.rs", "selected");
        let mut order = Vec::new();
        while let Some(slot) = schedule.next(Some(&focus)) {
            order.push(slot);
            if order.len() == 2 {
                focus.update("2.rs", "selected");
            }
        }
        assert_eq!(&order[..4], &[4000, 3500, 2000, 0]);
        order.sort_unstable();
        assert_eq!(order, (0..5000).collect::<Vec<_>>());
    }
}
