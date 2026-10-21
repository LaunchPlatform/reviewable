//! Per-tab views and the Back and Forward stacks.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    None,
    Diff,
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSnapshot {
    pub path: String,
    pub kind: ViewKind,
    pub line: u32,
    pub name: String,
    pub review: String,
    pub base: String,
    pub split: bool,
    pub split_ratio: f32,
    pub hunk_at: u32,
    /// `reviewable://` address of this view. Empty when the view has no place yet.
    pub address: String,
}

impl ViewSnapshot {
    pub fn blank() -> Self {
        Self {
            path: String::new(),
            kind: ViewKind::None,
            line: 0,
            name: String::new(),
            review: String::new(),
            base: String::new(),
            split: false,
            split_ratio: 0.5,
            hunk_at: 0,
            address: String::new(),
        }
    }

    /// Same file, view, line, address, and branches. Split layout is not a jump.
    pub fn same_place(&self, other: &Self) -> bool {
        self.path == other.path
            && self.kind == other.kind
            && self.line == other.line
            && self.name == other.name
            && self.address == other.address
            && self.review == other.review
            && self.base == other.base
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabHistory {
    back: Vec<ViewSnapshot>,
    forward: Vec<ViewSnapshot>,
}

impl TabHistory {
    pub fn record_departure(&mut self, here: ViewSnapshot) {
        self.back.push(here);
        self.forward.clear();
    }

    pub fn go_back(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let previous = self.back.pop()?;
        self.forward.push(here);
        Some(previous)
    }

    pub fn go_forward(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let next = self.forward.pop()?;
        self.back.push(here);
        Some(next)
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

/// Label for one history row: the symbol when the snapshot has one, then the file and line.
pub fn history_label(view: &ViewSnapshot) -> String {
    if view.kind == ViewKind::None || view.path.is_empty() {
        return "New tab".to_owned();
    }
    let location = if view.line > 0 {
        let path = &view.path;
        let line = view.line;
        format!("{path}:{line}")
    } else {
        view.path.clone()
    };
    let marked = if view.kind == ViewKind::Diff {
        format!("{location} diff")
    } else {
        location
    };
    if view.name.is_empty() {
        marked
    } else {
        let name = &view.name;
        format!("{name} · {marked}")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabState {
    pub id: u64,
    pub history: TabHistory,
    pub view: ViewSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabStrip {
    tabs: Vec<TabState>,
    active: usize,
    next_id: u64,
}

impl TabStrip {
    pub fn new(view: ViewSnapshot) -> Self {
        Self {
            tabs: vec![TabState {
                id: 1,
                history: TabHistory::default(),
                view,
            }],
            active: 0,
            next_id: 2,
        }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active(&self) -> &TabState {
        &self.tabs[self.active]
    }

    pub fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active]
    }

    pub fn tabs(&self) -> &[TabState] {
        &self.tabs
    }

    pub fn can_back(&self) -> bool {
        self.active().history.can_back()
    }

    pub fn can_forward(&self) -> bool {
        self.active().history.can_forward()
    }

    /// Earlier views in this tab, newest first. That is the order Back visits.
    pub fn earlier(&self) -> Vec<ViewSnapshot> {
        self.active().history.back.iter().rev().cloned().collect()
    }

    /// Later views in this tab, nearest first. That is the order Forward visits.
    pub fn later(&self) -> Vec<ViewSnapshot> {
        self.active()
            .history
            .forward
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    /// Restore an earlier view. `index` is into [`Self::earlier`].
    ///
    /// Views between the chosen entry and the current one stay on the forward list,
    /// so Back and Forward still walk the same stack.
    pub fn select_earlier(&mut self, index: usize) -> Option<ViewSnapshot> {
        let tab = &mut self.tabs[self.active];
        let len = tab.history.back.len();
        if index >= len {
            return None;
        }
        let back_index = len - 1 - index;
        let mut back = std::mem::take(&mut tab.history.back);
        let chosen = back.remove(back_index);
        let skipped = back.split_off(back_index);
        tab.history.back = back;
        let here = std::mem::replace(&mut tab.view, chosen.clone());
        tab.history.forward.push(here);
        tab.history.forward.extend(skipped.into_iter().rev());
        Some(chosen)
    }

    /// Restore a later view. `index` is into [`Self::later`].
    ///
    /// Views between the current one and the chosen entry stay on the back list,
    /// so Back and Forward still walk the same stack.
    pub fn select_later(&mut self, index: usize) -> Option<ViewSnapshot> {
        let tab = &mut self.tabs[self.active];
        let len = tab.history.forward.len();
        if index >= len {
            return None;
        }
        let forward_index = len - 1 - index;
        let mut forward = std::mem::take(&mut tab.history.forward);
        let chosen = forward.remove(forward_index);
        let skipped = forward.split_off(forward_index);
        tab.history.forward = forward;
        let here = std::mem::replace(&mut tab.view, chosen.clone());
        tab.history.back.push(here);
        tab.history.back.extend(skipped.into_iter().rev());
        Some(chosen)
    }

    /// Remember the current view, then show `destination` in this tab.
    pub fn record_jump(&mut self, destination: ViewSnapshot) {
        let here = self.tabs[self.active].view.clone();
        if here.same_place(&destination) {
            self.tabs[self.active].view = destination;
            return;
        }
        self.tabs[self.active].history.record_departure(here);
        self.tabs[self.active].view = destination;
    }

    pub fn go_back(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let previous = self.tabs[self.active].history.go_back(here)?;
        self.tabs[self.active].view = previous.clone();
        Some(previous)
    }

    pub fn go_forward(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let next = self.tabs[self.active].history.go_forward(here)?;
        self.tabs[self.active].view = next.clone();
        Some(next)
    }

    /// A new tab starts with an empty jump list. It does not copy the old one.
    pub fn open_new(&mut self, view: ViewSnapshot) {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.tabs.push(TabState {
            id,
            history: TabHistory::default(),
            view,
        });
        self.active = self.tabs.len() - 1;
    }

    pub fn select(&mut self, index: usize) -> Option<ViewSnapshot> {
        if index >= self.tabs.len() {
            return None;
        }
        self.active = index;
        Some(self.tabs[index].view.clone())
    }

    pub fn close(&mut self, index: usize) -> Option<ViewSnapshot> {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return None;
        }
        self.tabs.remove(index);
        if self.active > index {
            self.active -= 1;
        } else if self.active == index {
            self.active = index.min(self.tabs.len() - 1);
        }
        Some(self.tabs[self.active].view.clone())
    }
}

pub fn tab_label(view: &ViewSnapshot) -> String {
    let name = view
        .path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("New tab");
    match view.kind {
        ViewKind::Diff => format!("{name} diff"),
        ViewKind::File => name.to_owned(),
        ViewKind::None => "New tab".to_owned(),
    }
}
