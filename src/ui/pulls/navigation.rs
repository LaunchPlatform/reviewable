//! The PR and commit lists share a Zen level. Opening either leads to its changes.
use super::{CommitClick, Event, Failure, NavKey, State, Tab};
use crate::ui::nav::{NavMapModel, NavMotion, NavNodeLabel, StackedViewTab, ViewStack};

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Pulls,
    Commits(u64),
    Hunks(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct WheelRow {
    list: List,
    index: usize,
}

#[derive(Default)]
pub(super) struct Wheel {
    destination: Option<WheelRow>,
    motion: NavMotion,
}

impl State {
    pub(in crate::ui) fn wheel_row(&self) -> Option<WheelRow> {
        let pull = self.current()?;
        let (list, index) = if self.file.is_some() {
            (List::Hunks(pull.number), self.hunk?)
        } else if self.tab == Tab::Commits {
            (List::Commits(pull.number), self.cursor)
        } else {
            // A merged or filtered-out anchor disappears as soon as we leave it.
            // It cannot occupy the previous slot during a roll.
            if !pull.status.is_open() || !pull.matches(&self.filter) {
                return None;
            }
            (List::Pulls, self.selected?)
        };
        Some(WheelRow { list, index })
    }

    // A command can be rejected, or open a different file and reset the diff viewer.
    // Only animate a row change that actually happened on this list.
    pub(in crate::ui) fn finish_wheel_step(
        &mut self,
        from: Option<WheelRow>,
        key: NavKey,
        now: f64,
    ) {
        if !matches!(key, NavKey::J | NavKey::K) {
            self.wheel = Wheel::default();
            return;
        }
        let to = self.wheel_row();
        if self.wheel.destination != from {
            self.wheel = Wheel::default();
        }
        if let (Some(old), Some(new)) = (from, to)
            && old.list == new.list
            && old.index != new.index
        {
            self.wheel.destination = to;
            self.wheel.motion.step(key, now);
        }
    }

    fn open_neighbor(&self, key: NavKey) -> Option<Event> {
        let mut rows = self.filtered_pulls().map(|(i, _)| i);
        let index = match key {
            NavKey::Top => rows.next(),
            NavKey::Bottom => rows.next_back(),
            NavKey::J => rows.find(|&i| self.selected.is_none_or(|selected| i > selected)),
            NavKey::K => rows.rfind(|&i| self.selected.is_some_and(|selected| i < selected)),
            _ => None,
        };
        index.map(Event::Open)
    }

    #[cfg(test)]
    pub(in crate::ui) fn zen(&self, key: NavKey) -> Option<Event> {
        self.zen_at(Some(key), 1.)
    }

    pub(in crate::ui) fn zen_at(&self, pressed: Option<NavKey>, now: f64) -> Option<Event> {
        use NavKey::{Bottom, Enter, Escape, H, J, K, L, ShiftTab, Top, V};
        if self.file.is_some()
            && !self.unavailable()
            && self.pending_review.is_none()
            && self.browser.target.is_none()
        {
            return self.diff_key(pressed, now);
        }
        let key = pressed?;
        if self.unavailable() {
            return (key == Enter).then_some(
                if matches!(self.error, Some(Failure::SignIn | Failure::Access(_))) {
                    Event::Connect
                } else {
                    Event::Refresh
                },
            );
        }
        if self.pending_review.is_some() {
            return match key {
                H | Escape => Some(Event::Back),
                _ => self.open_neighbor(key),
            };
        }
        if self.browser.target.is_some() && self.viewer.borrow_mut().annotation_key(key) {
            return None;
        }
        if self.browser.target.is_some() {
            return matches!(key, H | Escape).then_some(Event::Back);
        }
        if self.commit.is_some() && self.file.is_none() {
            return matches!(key, H | Escape).then_some(Event::Tab(Tab::Commits));
        }
        if matches!(key, NavKey::Tab | ShiftTab) && (self.visible() || self.has_pulls()) {
            return Some(Event::Tab(if self.tab == Tab::Overview {
                Tab::Commits
            } else {
                Tab::Overview
            }));
        }
        if self.tab == Tab::Commits && self.visible() {
            let len = self.current()?.commits.len();
            return match key {
                H | Escape if self.anchor.is_some() => Some(Event::Anchor),
                H | Escape => Some(Event::Tab(Tab::Overview)),
                V if len > 0 => Some(Event::Anchor),
                L | Enter if self.cursor < len => Some(Event::Commit(
                    self.selected?,
                    self.cursor,
                    if self.anchor.is_some() {
                        CommitClick::RangeCompare
                    } else {
                        CommitClick::Single
                    },
                )),
                _ => move_index(key, Some(self.cursor), len).map(Event::Cursor),
            };
        }
        match key {
            L | Enter if self.visible() => Some(Event::Step(J)),
            L | Enter => self.open_neighbor(Top),
            J | K | Top | Bottom => self.open_neighbor(key),
            _ => None,
        }
    }

    // The current merged page can anchor the map, but never appears as a sibling.
    fn map_rows(&self) -> impl Iterator<Item = (usize, &super::Pull)> {
        self.list.iter().enumerate().filter(|(i, p)| {
            Some(*i) == self.selected || (p.status.is_open() && p.matches(&self.filter))
        })
    }

    fn map_index(&self) -> usize {
        self.map_rows()
            .position(|(i, _)| Some(i) == self.selected)
            .unwrap_or(0)
    }

    pub(in crate::ui) fn map(
        &self,
        anchor: egui::Rect,
        opacity: f32,
        now: f64,
    ) -> Option<NavMapModel<'static>> {
        if self.pending_review.is_some() || opacity <= 0. || self.list.is_empty() {
            return None;
        }
        let (_, p) = self.map_rows().nth(self.map_index())?;
        let pr = || format!("#{} {}", p.number, p.title);
        if let Some(file) = &self.browser.target {
            return Some(browser_map(anchor, opacity, pr(), &file.path));
        }
        let in_diff = self.file.is_some();
        if in_diff && let Some(model) = self.line_map(anchor, opacity, now) {
            return Some(model);
        }
        let commits = self.tab == Tab::Commits;
        let (title, other, index, count) = if in_diff {
            (
                "Hunks",
                "",
                self.hunk.unwrap_or(0),
                self.changes()?.hunks.len(),
            )
        } else if commits {
            ("Commits", "PRs", self.cursor, p.commits.len())
        } else {
            ("PRs", "Commits", self.map_index(), self.map_rows().count())
        };
        let row = |i: usize, key| {
            let text = if in_diff {
                let changes = self.changes()?;
                let &(file, h) = changes.hunks.get(i)?;
                format!("{} · hunk {}", changes.files[file].path, h + 1)
            } else if commits {
                let (id, subject) = p.commits.get(i)?;
                format!("{}  {subject}", crate::git::short_oid(id))
            } else {
                let (_, item) = self.map_rows().nth(i)?;
                format!("#{} {}", item.number, item.title)
            };
            Some(node(text, key))
        };
        let above = (1..=3)
            .rev()
            .filter_map(|n| row(index.checked_sub(n)?, Some(NavKey::K)))
            .collect();
        let below = (1..=3)
            .filter_map(|n| row(index + n, Some(NavKey::J)))
            .collect();
        Some(NavMapModel {
            anchor,
            opacity,
            ancestors: if in_diff || commits {
                vec![node(pr(), Some(NavKey::H))]
            } else {
                vec![]
            },
            list_progress: if in_diff && self.hunk.is_none() {
                None
            } else {
                crate::ui::nav::list_progress(index, count)
            },
            siblings_above: above,
            siblings_below: below,
            current: row(index, None).unwrap_or_else(|| node(format!("No {title}"), None)),
            child: (count > 0).then(|| {
                node(
                    if in_diff { "Lines" } else { "Changes" }.into(),
                    Some(NavKey::L),
                )
            }),
            view_stack: if in_diff {
                let revisions = &self.changes()?.revisions;
                Some(self.viewer.borrow().nav.layout_stack(
                    Some(self.repo.clone()),
                    &revisions.base,
                    &revisions.head,
                ))
            } else {
                Some(ViewStack {
                    current: title.into(),
                    context: Some(self.repo.clone()),
                    behind: vec![StackedViewTab {
                        label: other.into(),
                        key: NavKey::Tab,
                    }],
                })
            },
            extra_hint: if in_diff {
                Some((NavKey::NextFile, "next file · C-B previous".into()))
            } else {
                commits.then(|| (NavKey::V, "Range".into()))
            },
            visual_banner: self
                .anchor
                .and_then(|i| p.commits.get(i))
                .map(|(oid, _)| format!("Range from {}", crate::git::short_oid(oid))),
            wheel_boundaries: vec![],
            overflow: crate::ui::nav::MapOverflow::default(),
            notice: None,
            transition: if self.wheel.destination == self.wheel_row() {
                self.wheel.motion.transition_view(now)
            } else {
                None
            },
            key_flash: None,
        })
    }
}

fn node(title: String, key_hint: Option<NavKey>) -> NavNodeLabel {
    NavNodeLabel {
        title,
        detail: None,
        stat: None,
        key_hint,
    }
}

fn move_index(key: NavKey, current: Option<usize>, len: usize) -> Option<usize> {
    let index = match key {
        NavKey::J => current.map_or(0, |i| i + 1),
        NavKey::K => current?.checked_sub(1)?,
        NavKey::Top => 0,
        NavKey::Bottom => len.checked_sub(1)?,
        _ => return None,
    };
    (index < len).then_some(index)
}

fn browser_map(
    anchor: egui::Rect,
    opacity: f32,
    title: String,
    path: &str,
) -> NavMapModel<'static> {
    NavMapModel {
        anchor,
        opacity,
        ancestors: vec![node(title, Some(NavKey::H))],
        current: node(path.into(), None),
        list_progress: None,
        siblings_above: vec![],
        siblings_below: vec![],
        child: None,
        view_stack: None,
        extra_hint: None,
        visual_banner: None,
        wheel_boundaries: vec![],
        overflow: crate::ui::nav::MapOverflow::default(),
        notice: None,
        transition: None,
        key_flash: None,
    }
}
