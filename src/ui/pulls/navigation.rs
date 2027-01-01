//! The PR and commit lists share a Zen level. Opening either leads to its changes.
use super::{CommitClick, Event, Failure, NavKey, PrTab, State};
use crate::ui::command_panel::{ZenList, ZenRow, ZenTarget};
use crate::ui::nav::{
    NavLevel, NavMapModel, NavMotion, NavNodeLabel, StackedViewTab, TransitionKind, TransitionView,
    ViewStack, ViewStep, ZenDiffView,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Pulls,
    Commits(u64),
    Hunks(u64, ZenDiffView),
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct HudPosition {
    list: List,
    row: Option<usize>,
    composer: Option<crate::shell::ComposerMode>,
}

#[derive(Default)]
pub(super) struct Hud {
    destination: Option<HudPosition>,
    motion: NavMotion,
    pending_commit: Option<u64>,
}

impl State {
    pub(in crate::ui) fn hud_position(&self) -> HudPosition {
        let (list, row) = match self.current() {
            Some(pull) if self.file.is_some() => {
                let viewer = self.viewer.borrow();
                if matches!(viewer.nav.level(), NavLevel::Line | NavLevel::Selection) {
                    (List::Lines, None)
                } else {
                    (List::Hunks(pull.number, viewer.nav.file_view()), self.hunk)
                }
            }
            Some(pull) if self.tab == PrTab::Commits => {
                (List::Commits(pull.number), Some(self.cursor))
            }
            // A merged or filtered-out anchor disappears when we leave it.
            Some(pull) if pull.status.is_open() && pull.matches(&self.filter) => {
                (List::Pulls, self.selected)
            }
            _ => (List::Pulls, None),
        };
        HudPosition {
            list,
            row,
            composer: self.viewer.borrow().zen_composer_mode(),
        }
    }

    // Commands can be rejected or reset the diff viewer. Animate the resulting HUD
    // position only after the command has run. Line mode owns its own motion.
    pub(in crate::ui) fn finish_hud_key(&mut self, from: HudPosition, key: NavKey, now: f64) {
        use TransitionKind::{LevelIn, LevelOut, SiblingNext, SiblingPrev, ViewSwitch};
        let to = self.hud_position();
        self.hud.pending_commit = (matches!(key, NavKey::L | NavKey::Enter)
            && matches!(to.list, List::Commits(_))
            && self.commit.is_some()
            && self.worker.is_some())
        .then_some(self.generation);
        if to.list == List::Lines && to.composer.is_none() {
            self.hud = Hud::default();
            return;
        }
        let motion = &mut self.hud.motion;
        if self.hud.destination != Some(from) {
            *motion = NavMotion::default();
        }
        self.hud.destination = Some(to);
        if from != to {
            let sibling = from.list == to.list && from.row.is_some() && to.row.is_some();
            match key {
                NavKey::J if sibling => motion.begin_sibling_motion(SiblingNext, now),
                NavKey::K if sibling => motion.begin_sibling_motion(SiblingPrev, now),
                NavKey::Tab => motion.start_transition(ViewSwitch(ViewStep::Next), now),
                NavKey::ShiftTab => motion.start_transition(ViewSwitch(ViewStep::Prev), now),
                NavKey::L | NavKey::Enter => motion.start_transition(LevelIn, now),
                NavKey::H | NavKey::Escape
                    if matches!(from.list, List::Commits(_)) && to.list == List::Pulls =>
                {
                    motion.start_transition(ViewSwitch(ViewStep::Prev), now);
                }
                NavKey::H | NavKey::Escape => motion.start_transition(LevelOut, now),
                _ => *motion = NavMotion::default(),
            }
        }
        motion.flash(key, now);
    }

    pub(super) fn enter_loaded_commit(&mut self, now: f64) {
        if self.hud.pending_commit.take() == Some(self.generation) && self.file.is_some() {
            self.hud.destination = Some(self.hud_position());
            self.hud
                .motion
                .start_transition(TransitionKind::LevelIn, now);
        }
    }

    pub(in crate::ui) fn composer_tab(&mut self, key: NavKey, now: f64) -> bool {
        let Some(from) = self.hud.destination else {
            return false;
        };
        let mode = self.viewer.borrow().zen_composer_mode();
        if mode.is_none() || mode == from.composer || from.composer.is_none() {
            return false;
        }
        self.finish_hud_key(from, key, now);
        true
    }

    fn hud_transition(&self, now: f64) -> Option<TransitionView> {
        let transition = self.hud.motion.transition_view(now)?;
        (self.hud.destination == Some(self.hud_position())).then_some(transition)
    }

    pub(in crate::ui) fn zen_list(&self) -> Option<ZenList> {
        if self.unavailable()
            || self.request_awaiting_trust.is_some()
            || self.browser.target.is_some()
        {
            return None;
        }
        if let Some(controls) = self.diff_controls() {
            return (controls.level == NavLevel::Hunk && self.review_document().is_some())
                .then_some(ZenList::Hunks);
        }
        (self.commit.is_none() && self.tab != PrTab::Commits).then_some(ZenList::Pulls)
    }

    pub(in crate::ui) fn zen_rows(&self) -> Vec<ZenRow> {
        self.filtered_pulls()
            .map(|(_, pull)| ZenRow {
                label: format!(
                    "#{} {}{}  @{}  {} → {}",
                    pull.number,
                    pull.stack
                        .map_or_else(String::new, |entry| format!(" {}  ", entry.label())),
                    pull.title,
                    pull.author,
                    pull.head_branch,
                    pull.base_branch
                ),
                target: ZenTarget::Pull(pull.number),
            })
            .collect()
    }

    pub(in crate::ui) fn zen_open(&self, number: u64) -> Option<Event> {
        self.filtered_pulls()
            .find(|(_, p)| p.number == number)
            .map(|(i, _)| Event::Open(i))
    }

    pub(in crate::ui) fn zen_hunk(&self, id: u64, index: usize) -> Option<Event> {
        if self.review_document()?.id() != id {
            return None;
        }
        let file = self.file?;
        let hunks = &self.changes()?.hunks;
        let to = hunks.binary_search(&(file, index)).ok()?;
        self.viewer.borrow_mut().reveal = true;
        Some(Event::Hunk {
            from: self.hunk,
            to,
        })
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
            && self.request_awaiting_trust.is_none()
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
        if self.request_awaiting_trust.is_some() {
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
            return matches!(key, H | Escape).then_some(Event::SelectPrTab(PrTab::Commits));
        }
        if matches!(key, NavKey::Tab | ShiftTab) && (self.visible() || self.has_pulls()) {
            return Some(Event::SelectPrTab(match (self.tab, key == ShiftTab) {
                (PrTab::Overview, false) | (PrTab::Review, true) => PrTab::Commits,
                (PrTab::Commits, false) | (PrTab::Overview, true) => PrTab::Review,
                (PrTab::Review, false) | (PrTab::Commits, true) => PrTab::Overview,
            }));
        }
        if self.tab == PrTab::Review && matches!(key, H | Escape) {
            return Some(Event::SelectPrTab(PrTab::Overview));
        }
        if self.tab == PrTab::Commits && self.visible() {
            let len = self.current()?.commits.len();
            return match key {
                H | Escape if self.anchor.is_some() => Some(Event::Anchor),
                H | Escape => Some(Event::SelectPrTab(PrTab::Overview)),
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
        let mut model = self.list_map(anchor, opacity, now)?;
        if let Some(mode) = self.viewer.borrow().zen_composer_mode() {
            let context = model.view_stack.and_then(|stack| stack.context);
            model.view_stack = Some(crate::ui::nav::NavState::mode_stack(mode, context));
            if let Some(tr) = self.hud_transition(now) {
                model.transition = Some(tr);
                model.key_flash = self.hud.motion.key_flash_view(now);
            }
        }
        Some(model)
    }

    fn list_position(
        &self,
        commit_count: usize,
    ) -> Option<(&'static str, &'static str, usize, usize)> {
        Some(if self.file.is_some() {
            (
                "Hunks",
                "",
                self.hunk.unwrap_or(0),
                self.changes()?.hunks.len(),
            )
        } else if self.tab == PrTab::Commits {
            ("Commits", "Review", self.cursor, commit_count)
        } else if self.tab == PrTab::Review {
            ("Review", "PRs", self.map_index(), self.map_rows().count())
        } else {
            ("PRs", "Commits", self.map_index(), self.map_rows().count())
        })
    }

    fn list_map(&self, anchor: egui::Rect, opacity: f32, now: f64) -> Option<NavMapModel<'static>> {
        if self.request_awaiting_trust.is_some() || opacity <= 0. || self.list.is_empty() {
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
        let commits = self.tab == PrTab::Commits;
        let (title, other, index, count) = self.list_position(p.commits.len())?;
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
                    &revisions.before_oid,
                    &revisions.after_oid,
                ))
            } else {
                Some(ViewStack {
                    annotation: None,
                    current: title.into(),
                    context: Some(self.repo.clone()),
                    behind: vec![StackedViewTab {
                        annotation: None,
                        label: other.into(),
                        key: NavKey::Tab,
                    }],
                })
            },
            show_composer_hints: in_diff && self.hunk_can_compose(),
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
            transition: self.hud_transition(now),
            key_flash: self.hud.motion.key_flash_view(now),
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
        show_composer_hints: false,
        extra_hint: None,
        visual_banner: None,
        wheel_boundaries: vec![],
        overflow: crate::ui::nav::MapOverflow::default(),
        notice: None,
        transition: None,
        key_flash: None,
    }
}
