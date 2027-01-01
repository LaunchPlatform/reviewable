//! Vim-inspired keyboard navigation: levels, views, selection actions, and the floating map.
//!
//! [`NavState`] owns the current level, active views, visual line selection, transition
//! animations, keystroke flash, and idle auto-hide timer. [`show`] paints the floating
//! bottom-center navigation map from a borrowed [`NavMapModel`] and reports clicks in a
//! [`NavMapReport`]. Neither knows `ReviewApp` or `Session`.

mod free;
mod map;

pub(in crate::ui) use free::{Cursor, LineMode, source_line};
mod state;

pub(in crate::ui) use map::NavMapEvent;
pub(in crate::ui) use map::show;
pub(in crate::ui) use state::BranchItem;
pub(in crate::ui) use state::CommitItem;
pub(in crate::ui) use state::DEFAULT_PAGE_LINES;
pub(in crate::ui) use state::EdgeOverflow;
pub(in crate::ui) use state::FileItem;
pub(in crate::ui) use state::FileLanding;
pub(in crate::ui) use state::HunkItem;
pub(in crate::ui) use state::KeyFlashView;
pub(in crate::ui) use state::MapOverflow;
pub(in crate::ui) use state::NavContext;
pub(in crate::ui) use state::NavEffect;
pub(in crate::ui) use state::NavHover;
pub(in crate::ui) use state::NavKey;
pub(in crate::ui) use state::NavLevel;
pub(in crate::ui) use state::NavMapModel;
pub(in crate::ui) use state::NavMotion;
pub(in crate::ui) use state::NavNodeLabel;
pub(in crate::ui) use state::NavState;
#[cfg(feature = "storybook")]
pub(in crate::ui) use state::SelectionAction;
pub(in crate::ui) use state::StackedViewTab;
pub(in crate::ui) use state::TargetView;
pub(in crate::ui) use state::TransitionKind;
pub(in crate::ui) use state::TransitionView;
pub(in crate::ui) use state::ViewStack;
pub(in crate::ui) use state::ViewStep;
pub(in crate::ui) use state::WheelBoundary;
pub(in crate::ui) use state::ZenDiffView;
pub(in crate::ui) use state::list_progress;
