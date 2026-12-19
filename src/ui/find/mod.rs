//! Find in the diff or file already loaded. This does not call git.
//!
//! [`search()`] finds literal matches in text cells. [`show`] paints the floating
//! bar from a [`FindModel`] and returns a [`FindReport`]: the user's
//! [`FindEvent`]s plus where the bar painted. [`FindState`] applies that report
//! and the host's [`FindAction`]s. The bar stays at the upper right of one code
//! frame. None of these know the review window.

pub(super) mod bar;
mod search;
mod state;

pub use bar::FindChrome;
pub use bar::FindEvent;
pub use bar::FindMatch;
pub use bar::FindModel;
pub use bar::FindReport;
pub use bar::show;
pub use search::CaseMatching;
pub use search::SearchMatches;
pub use search::TextHit;
pub use search::find_in_line;
pub use search::search;
pub use search::search_with_lines;
pub use state::FindAction;
pub(in crate::ui) use state::FindAnchor;
pub use state::FindPlace;
pub use state::FindState;
