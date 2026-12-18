//! Find state and the reducer that updates it. No painting and no egui input.

use super::FindChrome;
use super::FindEvent;
use super::FindMatch;
use super::FindModel;
use super::FindReport;
use super::TextHit;

/// Which code frame the bar belongs to. Single is the unified diff or a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FindPlace {
    /// Unified diff or plain file pane.
    #[default]
    Single,
    /// Left pane of a split diff.
    Left,
    /// Right pane of a split diff.
    Right,
}

impl FindPlace {
    /// Pane side of this place: 1 for the right pane, 0 otherwise.
    pub fn side(self) -> u8 {
        match self {
            Self::Right => 1,
            Self::Single | Self::Left => 0,
        }
    }

    fn index(self) -> usize {
        usize::from(self.side())
    }
}

#[derive(Debug, Default)]
struct FindPane {
    query: String,
    case_sensitive: bool,
    active: usize,
}

/// What the host did: the find shortcut, a code focus change, or a new view.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FindAction {
    /// Find shortcut. Opening one side clears the bar on the other.
    /// `selection` replaces the query when the code view has a range selected.
    Open {
        /// Pane that receives the find bar.
        place: FindPlace,
        /// Optional selected text used to seed the query.
        selection: Option<String>,
    },
    /// Code focus moved. The open bar stays where it is.
    Focus {
        /// Newly focused pane.
        place: FindPlace,
    },
    /// The open file or diff mode changed. `key` names the view.
    View {
        /// Unique identifier for the displayed view.
        key: String,
        /// Whether the new view displays two panes side by side.
        split: bool,
    },
}

/// Open flag, per-side query, match cursor, and which side is showing the bar.
#[derive(Debug, Default)]
pub struct FindState {
    panes: [FindPane; 2],
    showing: Option<FindPlace>,
    focused: FindPlace,
    split: bool,
    request_focus: bool,
    pending_scroll: bool,
    bar_rect: Option<egui::Rect>,
    hover_cursor: Option<egui::CursorIcon>,
    edit_id: Option<egui::Id>,
    view_key: String,
}

impl FindState {
    /// The model for the open bar, or `None` while it is closed.
    /// `matches` are the hits on the showing side and `anchor` is that pane.
    /// `clear_scrollbar` starts false; the host sets it for a pane beside the scrollbar.
    pub fn model<'a>(
        &'a self,
        matches: &'a [FindMatch<'a>],
        anchor: egui::Rect,
    ) -> Option<FindModel<'a>> {
        let place = self.showing?;
        Some(FindModel {
            query: self.query_on(place),
            place,
            active: self.cursor_on(place),
            matches,
            anchor,
            case_sensitive: self.case_on(place),
            request_focus: self.request_focus,
            clear_scrollbar: false,
        })
    }

    /// Applies one frame of the bar. `match_count` is the number of matches the model had.
    /// With no chrome, because the bar closed or was not shown, the bar rect is cleared.
    pub fn on_report(&mut self, report: &FindReport, match_count: usize) {
        for event in &report.events {
            self.on_event(event, match_count);
        }
        if report.took_focus {
            self.request_focus = false;
        }
        match report.chrome {
            Some(chrome) if self.is_open() => self.set_chrome(chrome),
            _ => self.clear_bar_chrome(),
        }
    }

    /// Applies one bar event. Search policy stays here, not in [`super::show`].
    pub fn on_event(&mut self, event: &FindEvent, match_count: usize) {
        match event {
            FindEvent::Query(query) => {
                let Some(place) = self.showing else {
                    return;
                };
                let pane = &mut self.panes[place.index()];
                pane.query.clone_from(query);
                pane.active = 0;
                self.pending_scroll = true;
            }
            FindEvent::Case(on) => {
                let Some(place) = self.showing else {
                    return;
                };
                let pane = &mut self.panes[place.index()];
                pane.case_sensitive = *on;
                pane.active = 0;
                self.pending_scroll = true;
            }
            FindEvent::Step { backward } => {
                let direction = if *backward {
                    StepDirection::Backward
                } else {
                    StepDirection::Forward
                };
                step_cursor(self, match_count, direction);
            }
            FindEvent::Close => self.close(),
        }
    }

    /// Applies one host action.
    pub fn on_action(&mut self, action: &FindAction) {
        match action {
            FindAction::Open { place, selection } => {
                let index = place.index();
                let was_open = self.showing.is_some_and(|shown| shown.index() == index);
                if let Some(text) = selection {
                    let pane = &mut self.panes[index];
                    if pane.query != *text {
                        pane.query.clone_from(text);
                        pane.active = 0;
                    }
                }
                self.showing = Some(*place);
                self.request_focus = true;
                self.focused = *place;
                // Reopening, or seeding the query from a selection, does not reveal a hit.
                // Next, previous, and edits still scroll.
                if !was_open || selection.is_some() {
                    self.pending_scroll = false;
                }
            }
            FindAction::Focus { place } => {
                self.focused = *place;
            }
            FindAction::View { key, split } => {
                if self.view_key == *key {
                    return;
                }
                self.view_key.clone_from(key);
                self.split = *split;
                for pane in &mut self.panes {
                    pane.active = 0;
                }
                if !split {
                    if self.showing == Some(FindPlace::Right) {
                        self.close();
                    } else if self.showing == Some(FindPlace::Left) {
                        self.showing = Some(FindPlace::Single);
                    }
                    if matches!(self.focused, FindPlace::Left | FindPlace::Right) {
                        self.focused = FindPlace::Single;
                    }
                }
                if let Some(place) = self.showing
                    && !self.panes[place.index()].query.is_empty()
                {
                    self.pending_scroll = true;
                }
            }
        }
    }

    fn close(&mut self) {
        self.showing = None;
        self.request_focus = false;
        self.pending_scroll = false;
        self.edit_id = None;
        self.clear_bar_chrome();
    }

    fn set_chrome(&mut self, chrome: FindChrome) {
        self.bar_rect = Some(chrome.rect);
        self.hover_cursor = chrome.cursor;
        self.edit_id = Some(chrome.edit_id);
    }

    /// Returns whether the find bar is currently open.
    pub fn is_open(&self) -> bool {
        self.showing.is_some()
    }

    /// Returns the pane currently hosting the find bar, if open.
    pub fn showing(&self) -> Option<FindPlace> {
        self.showing
    }

    /// Returns the pane that currently has focus.
    pub fn focused(&self) -> FindPlace {
        self.focused
    }

    /// Returns the search query stored for `place`.
    pub fn query_on(&self, place: FindPlace) -> &str {
        &self.panes[place.index()].query
    }

    /// Returns the active match index stored for `place`.
    pub fn cursor_on(&self, place: FindPlace) -> usize {
        self.panes[place.index()].active
    }

    /// Returns whether case-sensitive search is enabled for `place`.
    pub fn case_on(&self, place: FindPlace) -> bool {
        self.panes[place.index()].case_sensitive
    }

    /// Returns whether the bar should focus its query field on the next frame.
    pub fn wants_focus(&self) -> bool {
        self.request_focus
    }

    /// The place the bar shows on, or the focused side while it is closed.
    pub(in crate::ui) fn bar_place(&self) -> FindPlace {
        self.showing.unwrap_or(self.focused)
    }

    /// Whether `key` is the view the state last saw through [`FindAction::View`].
    pub(in crate::ui) fn same_view(&self, key: &str) -> bool {
        self.view_key == key
    }

    /// The query field from the last painted frame.
    pub(in crate::ui) fn edit_id(&self) -> Option<egui::Id> {
        self.edit_id
    }

    /// Code focus moved to `side`. Split view maps 0 to Left.
    pub(in crate::ui) fn focus_side(&mut self, side: u8) {
        let place = if side == 1 {
            FindPlace::Right
        } else if self.split {
            FindPlace::Left
        } else {
            FindPlace::Single
        };
        self.on_action(&FindAction::Focus { place });
    }

    /// Screen rect of the bar painted this frame, when it is open.
    pub(in crate::ui) fn bar_rect(&self) -> Option<egui::Rect> {
        self.bar_rect
    }

    /// Whether `pos` is over the bar painted last frame.
    pub(in crate::ui) fn covers_pointer(&self, pos: egui::Pos2) -> bool {
        self.bar_rect
            .is_some_and(|rect| rect.expand(2.0).contains(pos))
    }

    /// Cursor the bar wants while the pointer is over it.
    pub(in crate::ui) fn hover_cursor(&self) -> Option<egui::CursorIcon> {
        self.hover_cursor
    }

    pub(in crate::ui) fn clear_bar_chrome(&mut self) {
        self.bar_rect = None;
        self.hover_cursor = None;
    }

    /// Keeps the match cursor inside `count` hits.
    pub(in crate::ui) fn clamp_cursor(&mut self, count: usize) {
        let Some(place) = self.showing else {
            return;
        };
        let pane = &mut self.panes[place.index()];
        if count == 0 {
            pane.active = 0;
        } else if pane.active >= count {
            pane.active = count - 1;
        }
    }

    /// Index of the hit to paint as current, if the bar is open and has hits.
    pub(in crate::ui) fn paint_active(&self, count: usize) -> Option<usize> {
        let place = self.showing?;
        if count == 0 {
            None
        } else {
            Some(self.cursor_on(place).min(count - 1))
        }
    }

    /// The row to reveal once after a step or an edit, then nothing until the next one.
    pub(in crate::ui) fn take_scroll_row(&mut self, hits: &[TextHit]) -> Option<FindAnchor> {
        if !self.pending_scroll || hits.is_empty() {
            self.pending_scroll = false;
            return None;
        }
        let Some(place) = self.showing else {
            self.pending_scroll = false;
            return None;
        };
        let index = self.cursor_on(place).min(hits.len() - 1);
        self.pending_scroll = false;
        let hit = &hits[index];
        Some(FindAnchor {
            line: scroll_index(hit.row),
            start: hit.start,
            side: hit.side,
            index,
        })
    }
}

/// One find hit to bring on screen, including where it sits inside the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct FindAnchor {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) start: usize,
    pub(in crate::ui) side: u8,
    pub(in crate::ui) index: usize,
}

#[derive(Clone, Copy)]
enum StepDirection {
    Forward,
    Backward,
}

fn step_cursor(state: &mut FindState, count: usize, direction: StepDirection) {
    if count == 0 {
        return;
    }
    let Some(place) = state.showing else {
        return;
    };
    let pane = &mut state.panes[place.index()];
    pane.active = match direction {
        StepDirection::Backward => prev_match(count, pane.active),
        StepDirection::Forward => next_match(count, pane.active),
    };
    state.pending_scroll = true;
}

fn next_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    current.saturating_add(1) % count
}

fn prev_match(count: usize, current: usize) -> usize {
    if count == 0 {
        return 0;
    }
    if current == 0 || current >= count {
        count - 1
    } else {
        current - 1
    }
}

fn scroll_index(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX - 1).saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::FindAction;

    fn scrolled_line(find: &mut FindState, hits: &[TextHit]) -> Option<u32> {
        find.take_scroll_row(hits).map(|anchor| anchor.line)
    }

    use super::FindEvent;
    use super::FindPlace;
    use super::FindState;
    use super::TextHit;

    #[test]
    fn next_wraps_and_previous_wraps_back() {
        let mut at = 0;
        at = super::next_match(2, at);
        assert_eq!(at, 1);
        at = super::next_match(2, at);
        assert_eq!(at, 0);
        assert_eq!(super::prev_match(2, 0), 1);
    }

    #[test]
    fn close_clears_open_and_keeps_the_query() {
        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: None,
        });
        find.on_event(&FindEvent::Query("kept".to_owned()), 0);
        assert!(find.is_open());
        find.on_event(&FindEvent::Close, 0);
        assert!(!find.is_open());
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(find.showing().is_none());
    }

    #[test]
    fn opening_find_on_one_split_side_clears_the_other() {
        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Left,
            selection: None,
        });
        find.on_event(&FindEvent::Query("left-only".to_owned()), 0);
        find.on_event(&FindEvent::Step { backward: false }, 3);
        find.on_event(&FindEvent::Step { backward: false }, 3);
        find.on_action(&FindAction::Open {
            place: FindPlace::Right,
            selection: None,
        });
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.focused(), FindPlace::Right);
        assert_eq!(find.query_on(FindPlace::Left), "left-only");
        assert_eq!(find.query_on(FindPlace::Right), "");
        assert_eq!(find.cursor_on(FindPlace::Left), 2);
        find.on_event(&FindEvent::Query("right-only".to_owned()), 0);
        find.on_action(&FindAction::Focus {
            place: FindPlace::Left,
        });
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.query_on(find.focused()), "left-only");
        find.on_action(&FindAction::Focus {
            place: FindPlace::Right,
        });
        assert_eq!(find.query_on(find.focused()), "right-only");
    }

    #[test]
    fn opening_find_twice_keeps_asking_for_focus() {
        let mut find = FindState::default();
        open(&mut find, None);
        find.on_event(&FindEvent::Query("kept".to_owned()), 0);
        assert!(find.wants_focus());
        open(&mut find, None);
        assert!(find.wants_focus());
        find.on_report(
            &super::FindReport {
                took_focus: true,
                ..Default::default()
            },
            0,
        );
        assert!(!find.wants_focus());
    }

    fn hits() -> Vec<TextHit> {
        [(2, 1, 5), (8, 0, 4), (11, 3, 7)]
            .into_iter()
            .map(|(row, start, end)| TextHit {
                row,
                side: 0,
                start,
                end,
            })
            .collect()
    }

    fn open(find: &mut FindState, selection: Option<String>) {
        find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection,
        });
    }

    #[test]
    fn close_then_open_keeps_the_match_and_does_not_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        find.on_event(&FindEvent::Query("alpha".to_owned()), 0);
        find.on_event(&FindEvent::Step { backward: false }, 3);
        let hits = hits();
        assert_eq!(
            scrolled_line(&mut find, &hits),
            Some(super::scroll_index(8))
        );
        let cursor = find.cursor_on(FindPlace::Single);
        assert_eq!(cursor, 1);
        find.on_event(&FindEvent::Close, 0);
        open(&mut find, None);
        assert!(find.is_open());
        assert_eq!(find.cursor_on(FindPlace::Single), cursor);
        assert_eq!(find.query_on(FindPlace::Single), "alpha");
        assert!(find.wants_focus());
        assert!(scrolled_line(&mut find, &hits).is_none());
    }

    #[test]
    fn open_with_selection_replaces_the_query_without_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        find.on_event(&FindEvent::Query("alpha".to_owned()), 0);
        find.on_event(&FindEvent::Step { backward: false }, 3);
        let hits = hits();
        assert!(scrolled_line(&mut find, &hits).is_some());
        find.on_event(&FindEvent::Close, 0);
        open(&mut find, Some("picked".to_owned()));
        assert_eq!(find.query_on(FindPlace::Single), "picked");
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(find.wants_focus());
        assert!(scrolled_line(&mut find, &hits).is_none());
    }

    #[test]
    fn open_without_selection_keeps_the_query() {
        let mut find = FindState::default();
        open(&mut find, None);
        find.on_event(&FindEvent::Query("kept".to_owned()), 0);
        assert!(scrolled_line(&mut find, &hits()).is_some());
        find.on_event(&FindEvent::Close, 0);
        open(&mut find, None);
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(scrolled_line(&mut find, &hits()).is_none());
    }

    #[test]
    fn next_still_advances_while_the_bar_is_open() {
        let mut find = FindState::default();
        open(&mut find, None);
        find.on_event(&FindEvent::Query("alpha".to_owned()), 0);
        let hits = hits();
        assert!(scrolled_line(&mut find, &hits).is_some());
        open(&mut find, None);
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(scrolled_line(&mut find, &hits).is_none());
        find.on_event(&FindEvent::Step { backward: false }, 3);
        assert_eq!(find.cursor_on(FindPlace::Single), 1);
        assert_eq!(
            scrolled_line(&mut find, &hits),
            Some(super::scroll_index(8))
        );
    }

    #[test]
    fn a_report_keeps_the_bar_rect_only_while_the_bar_stays_open() {
        let mut find = FindState::default();
        open(&mut find, None);
        let chrome = super::FindChrome {
            rect: egui::Rect::from_min_size(egui::pos2(100.0, 10.0), egui::vec2(200.0, 30.0)),
            cursor: Some(egui::CursorIcon::Text),
            edit_id: egui::Id::unique("query"),
        };
        let inside = egui::pos2(150.0, 20.0);
        find.on_report(
            &super::FindReport {
                events: Vec::new(),
                took_focus: true,
                chrome: Some(chrome),
            },
            0,
        );
        assert!(find.covers_pointer(inside));
        assert_eq!(find.hover_cursor(), Some(egui::CursorIcon::Text));
        assert_eq!(find.edit_id(), Some(chrome.edit_id));
        assert!(!find.wants_focus());

        find.on_report(&super::FindReport::default(), 0);
        assert!(!find.covers_pointer(inside));
        assert_eq!(find.edit_id(), Some(chrome.edit_id));

        find.on_report(
            &super::FindReport {
                events: vec![FindEvent::Close],
                took_focus: false,
                chrome: Some(chrome),
            },
            0,
        );
        assert!(!find.is_open());
        assert!(!find.covers_pointer(inside));
        assert!(find.edit_id().is_none());
    }
}
