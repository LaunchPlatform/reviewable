//! Find state and the reducer that updates it. No painting and no egui input.

use super::FindOut;
use super::TextHit;

/// Which code frame the bar belongs to. Single is the unified diff or a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FindPlace {
    #[default]
    Single,
    Left,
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

#[derive(Default)]
struct FindPane {
    query: String,
    case_sensitive: bool,
    active: usize,
}

/// Open flag, per-side query, match cursor, and which side is showing the bar.
#[derive(Default)]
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
    pub fn is_open(&self) -> bool {
        self.showing.is_some()
    }

    pub fn showing(&self) -> Option<FindPlace> {
        self.showing
    }

    pub fn focused(&self) -> FindPlace {
        self.focused
    }

    pub fn query_on(&self, place: FindPlace) -> &str {
        &self.panes[place.index()].query
    }

    pub fn cursor_on(&self, place: FindPlace) -> usize {
        self.panes[place.index()].active
    }

    pub fn case_on(&self, place: FindPlace) -> bool {
        self.panes[place.index()].case_sensitive
    }

    pub fn wants_focus(&self) -> bool {
        self.request_focus
    }

    /// The place the bar shows on, or the focused side while it is closed.
    pub(in crate::ui) fn bar_place(&self) -> FindPlace {
        self.showing.unwrap_or(self.focused)
    }

    /// Whether `key` is the view the state last saw through [`FindOut::View`].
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
        apply(self, &FindOut::Focus { place });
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

    /// The 1-based row to reveal once after a step or an edit, then nothing until the next one.
    pub(in crate::ui) fn take_scroll_row(&mut self, hits: &[TextHit]) -> Option<u32> {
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
        Some(scroll_index(hits[index].row))
    }
}

/// Updates find state from one event. Search policy stays here, not in [`super::show`].
pub fn apply(state: &mut FindState, event: &FindOut) {
    match event {
        FindOut::Query(query) => {
            let Some(place) = state.showing else {
                return;
            };
            let pane = &mut state.panes[place.index()];
            pane.query.clone_from(query);
            pane.active = 0;
            state.pending_scroll = true;
        }
        FindOut::Case(on) => {
            let Some(place) = state.showing else {
                return;
            };
            let pane = &mut state.panes[place.index()];
            pane.case_sensitive = *on;
            pane.active = 0;
            state.pending_scroll = true;
        }
        FindOut::Next { count } => step_cursor(state, *count, false),
        FindOut::Previous { count } => step_cursor(state, *count, true),
        FindOut::Close => {
            state.showing = None;
            state.request_focus = false;
            state.pending_scroll = false;
            state.edit_id = None;
            state.bar_rect = None;
            state.hover_cursor = None;
        }
        FindOut::Open { place, selection } => {
            let index = place.index();
            let was_open = state.showing.is_some_and(|shown| shown.index() == index);
            if let Some(text) = selection {
                let pane = &mut state.panes[index];
                if pane.query != *text {
                    pane.query.clone_from(text);
                    pane.active = 0;
                }
            }
            state.showing = Some(*place);
            state.request_focus = true;
            state.focused = *place;
            // Reopening, or seeding the query from a selection, does not reveal a hit.
            // Next, previous, and edits still scroll.
            if !was_open || selection.is_some() {
                state.pending_scroll = false;
            }
        }
        FindOut::Focus { place } => {
            state.focused = *place;
        }
        FindOut::View { key, split } => {
            if state.view_key == *key {
                return;
            }
            state.view_key.clone_from(key);
            state.split = *split;
            for pane in &mut state.panes {
                pane.active = 0;
            }
            if !split {
                if state.showing == Some(FindPlace::Right) {
                    state.showing = None;
                    state.request_focus = false;
                    state.pending_scroll = false;
                    state.edit_id = None;
                    state.bar_rect = None;
                    state.hover_cursor = None;
                } else if state.showing == Some(FindPlace::Left) {
                    state.showing = Some(FindPlace::Single);
                }
                if matches!(state.focused, FindPlace::Left | FindPlace::Right) {
                    state.focused = FindPlace::Single;
                }
            }
            if let Some(place) = state.showing
                && !state.panes[place.index()].query.is_empty()
            {
                state.pending_scroll = true;
            }
        }
        FindOut::Focused => {
            state.request_focus = false;
        }
        FindOut::Region {
            rect,
            cursor,
            edit_id,
        } => {
            state.bar_rect = Some(*rect);
            state.hover_cursor = *cursor;
            state.edit_id = Some(*edit_id);
        }
    }
}

fn step_cursor(state: &mut FindState, count: usize, backward: bool) {
    if count == 0 {
        return;
    }
    let Some(place) = state.showing else {
        return;
    };
    let pane = &mut state.panes[place.index()];
    pane.active = if backward {
        prev_match(count, pane.active)
    } else {
        next_match(count, pane.active)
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
    use super::FindOut;
    use super::FindPlace;
    use super::FindState;
    use super::TextHit;
    use super::apply;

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
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.is_open());
        apply(&mut find, &FindOut::Close);
        assert!(!find.is_open());
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(find.showing().is_none());
    }

    #[test]
    fn opening_find_on_one_split_side_clears_the_other() {
        let mut find = FindState::default();
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Left,
                selection: None,
            },
        );
        apply(&mut find, &FindOut::Query("left-only".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        apply(&mut find, &FindOut::Next { count: 3 });
        apply(
            &mut find,
            &FindOut::Open {
                place: FindPlace::Right,
                selection: None,
            },
        );
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.focused(), FindPlace::Right);
        assert_eq!(find.query_on(FindPlace::Left), "left-only");
        assert_eq!(find.query_on(FindPlace::Right), "");
        assert_eq!(find.cursor_on(FindPlace::Left), 2);
        apply(&mut find, &FindOut::Query("right-only".to_owned()));
        apply(
            &mut find,
            &FindOut::Focus {
                place: FindPlace::Left,
            },
        );
        assert_eq!(find.showing(), Some(FindPlace::Right));
        assert_eq!(find.query_on(find.focused()), "left-only");
        apply(
            &mut find,
            &FindOut::Focus {
                place: FindPlace::Right,
            },
        );
        assert_eq!(find.query_on(find.focused()), "right-only");
    }

    #[test]
    fn opening_find_twice_keeps_asking_for_focus() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.wants_focus());
        open(&mut find, None);
        assert!(find.wants_focus());
        apply(&mut find, &FindOut::Focused);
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
        apply(
            find,
            &FindOut::Open {
                place: FindPlace::Single,
                selection,
            },
        );
    }

    #[test]
    fn close_then_open_keeps_the_match_and_does_not_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        let hits = hits();
        assert_eq!(find.take_scroll_row(&hits), Some(super::scroll_index(8)));
        let cursor = find.cursor_on(FindPlace::Single);
        assert_eq!(cursor, 1);
        apply(&mut find, &FindOut::Close);
        open(&mut find, None);
        assert!(find.is_open());
        assert_eq!(find.cursor_on(FindPlace::Single), cursor);
        assert_eq!(find.query_on(FindPlace::Single), "alpha");
        assert!(find.wants_focus());
        assert!(find.take_scroll_row(&hits).is_none());
    }

    #[test]
    fn open_with_selection_replaces_the_query_without_reveal() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        apply(&mut find, &FindOut::Next { count: 3 });
        let hits = hits();
        assert!(find.take_scroll_row(&hits).is_some());
        apply(&mut find, &FindOut::Close);
        open(&mut find, Some("picked".to_owned()));
        assert_eq!(find.query_on(FindPlace::Single), "picked");
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(find.wants_focus());
        assert!(find.take_scroll_row(&hits).is_none());
    }

    #[test]
    fn open_without_selection_keeps_the_query() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("kept".to_owned()));
        assert!(find.take_scroll_row(&hits()).is_some());
        apply(&mut find, &FindOut::Close);
        open(&mut find, None);
        assert_eq!(find.query_on(FindPlace::Single), "kept");
        assert!(find.take_scroll_row(&hits()).is_none());
    }

    #[test]
    fn next_still_advances_while_the_bar_is_open() {
        let mut find = FindState::default();
        open(&mut find, None);
        apply(&mut find, &FindOut::Query("alpha".to_owned()));
        let hits = hits();
        assert!(find.take_scroll_row(&hits).is_some());
        open(&mut find, None);
        assert_eq!(find.cursor_on(FindPlace::Single), 0);
        assert!(find.take_scroll_row(&hits).is_none());
        apply(&mut find, &FindOut::Next { count: 3 });
        assert_eq!(find.cursor_on(FindPlace::Single), 1);
        assert_eq!(find.take_scroll_row(&hits), Some(super::scroll_index(8)));
    }
}
