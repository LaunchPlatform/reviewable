//! Code viewer mini-map component: miniature syntax/diff line overview with clickable hunks.
//!
//! Bitmap rasterization and hunk extraction run off the UI thread via [`build_minimap`].
//! [`show`] paints either a single bar (unified diff or read-only file) or two aligned bars
//! (base and change in split diff mode) next to the code scrollbar and returns [`MinimapEvent`].
//! The rail width follows the split reveal, so the bars and the gap open and close with the panes.

mod controller;
mod model;
mod track;
mod widget;

pub(in crate::ui) use model::MinimapData;
pub(in crate::ui) use model::MinimapInput;
pub(in crate::ui) use model::MinimapMode;
#[cfg(feature = "storybook")]
pub(in crate::ui) use model::build_minimap;
pub(in crate::ui) use model::build_minimap_with_tick;
pub(in crate::ui) use widget::MIN_CODE_WIDTH;
pub(in crate::ui) use widget::MinimapEvent;
pub(in crate::ui) use widget::MinimapLoadState;
pub(in crate::ui) use widget::MinimapProps;
pub(in crate::ui) use widget::MinimapTextureCache;
pub(in crate::ui) use widget::MinimapViewport;
pub(in crate::ui) use widget::rail_width;
pub(in crate::ui) use widget::show;
pub(in crate::ui) use widget::widget_width;

#[cfg(feature = "storybook")]
pub(in crate::ui) use widget::SWATCHES;
