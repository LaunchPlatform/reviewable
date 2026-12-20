//! Desktop code-review application built on `eframe`/`egui` and [`reviewable_model`].

mod analysis;
pub mod cli;
pub mod diagnostics;
mod diff;
mod git;
mod github;
mod graph;
mod highlight;
mod parallel;
mod paths;
mod scope_headers;
mod search;
mod settings;
mod shell;
mod sourcekit;
mod symbols;
#[cfg(test)]
mod test_support;
mod timing;
pub mod ui;
mod worktree;

pub use analysis::providers::wait_for_pr_cleanup;

/// Converts a packed `u32` index into a `usize`.
pub(crate) fn idx(id: u32) -> usize {
    usize::try_from(id).expect("reviewable requires at least 32-bit pointer width")
}

/// Converts a bounded UI item count into an exact `f32` (saturating at `u16::MAX`).
pub(crate) fn count_f32(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

#[cfg(feature = "analysis-worker")]
pub use analysis::isolated::worker_main;
