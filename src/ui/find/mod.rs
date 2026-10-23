//! Find in the diff or file already loaded. This does not call git.
//!
//! [`search`] finds literal matches in text cells. [`show`] paints the floating
//! bar and reports events. [`apply`] updates [`FindState`]. The bar stays at the
//! upper right of one code frame. None of these know the review window.

mod bar;
mod search;
mod state;

pub use bar::FindMatch;
pub use bar::FindModel;
pub use bar::show;
pub use search::TextHit;
pub use search::find_in_line;
pub use search::search;
pub use state::FindPlace;
pub use state::FindState;
pub use state::apply;

/// Events from the bar, plus the shell actions that change [`FindState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindOut {
    Query(String),
    Case(bool),
    Next {
        count: usize,
    },
    Previous {
        count: usize,
    },
    Close,
    /// Find shortcut. Opening one side clears the bar on the other.
    /// `selection` replaces the query when the code view has a range selected.
    Open {
        place: FindPlace,
        selection: Option<String>,
    },
    /// Code focus moved. The open bar stays where it is.
    Focus {
        place: FindPlace,
    },
    View {
        key: String,
        split: bool,
    },
    /// The text field took the focus the shell asked for.
    Focused,
    Region {
        rect: egui::Rect,
        cursor: Option<egui::CursorIcon>,
        edit_id: egui::Id,
    },
}
