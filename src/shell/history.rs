//! Per-tab views and the Back and Forward stacks.

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InternalPage {
    RustSource(u64),
    ShellCommand,
    Settings,
    AiModels,
    GitHub,
    PullRequest(u64),
}

impl InternalPage {
    pub(crate) fn address(self) -> String {
        match self {
            Self::RustSource(id) => format!("reviewable://rust-source/{id}"),
            Self::ShellCommand => "reviewable://shell-command".into(),
            Self::AiModels => "reviewable://settings/ai-models".into(),
            Self::Settings => "reviewable://settings".into(),
            Self::GitHub => "reviewable://settings/github".into(),
            Self::PullRequest(n) => format!("reviewable://pull/{n}"),
        }
    }

    pub(crate) fn title(self) -> String {
        match self {
            Self::RustSource(_) => "Rust source".into(),
            Self::ShellCommand => "Shell command (revw)".into(),
            Self::AiModels => "AI models".into(),
            Self::Settings => "User Settings".into(),
            Self::GitHub => "GitHub connection".into(),
            Self::PullRequest(n) => format!("Pull request #{n}"),
        }
    }

    pub(crate) fn snapshot(self) -> ViewSnapshot {
        ViewSnapshot {
            kind: ViewKind::Internal(self),
            address: self.address(),
            ..ViewSnapshot::blank()
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewKind {
    Internal(InternalPage),
    PullDiff(u64),
    PullCommits(u64),
    PullReview(u64),
    None,
    Diff,
    File,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReferenceSource {
    Commit(String),
    Worktree(String),
}

impl ViewKind {
    /// Routes remote visits to the PR workspace without opening a local Git path.
    pub(crate) fn workspace(self) -> Option<InternalPage> {
        match self {
            Self::Internal(page) => Some(page),
            Self::PullDiff(n) | Self::PullCommits(n) | Self::PullReview(n) => {
                Some(InternalPage::PullRequest(n))
            }
            _ => None,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullFile {
    pub path: String,
    pub line: u32,
    pub span: Option<(usize, usize)>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullVisit {
    pub title: String,
    pub branch: String,
    pub comment_id: Option<String>,
    pub diff_span: Option<(usize, usize)>,
    pub file: Option<PullFile>,
    pub repository: String,
    pub cursor: usize,
    pub anchor_oid: Option<String>,
}

/// The indexed source and exact occurrence kept by a reference visit.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReferenceTarget {
    pub(crate) source: ReferenceSource,
    /// Path in the indexed tree, which can differ from the tab's display path.
    pub(crate) source_path: String,
    pub(crate) span: (usize, usize),
    pub(crate) token: String,
}

/// The two trees whose rows a saved diff selection refers to. The Before
/// side is the merge base for three-dot comparisons.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffEndpoints {
    pub(crate) before_oid: String,
    pub(crate) after_oid: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct ViewSnapshot {
    #[serde(skip)]
    pub(crate) source: Option<std::sync::Arc<crate::analysis::hover::Source>>,
    pub(crate) pull: Option<PullVisit>,
    pub(crate) endpoints: Option<DiffEndpoints>,
    pub(crate) reference: Option<ReferenceTarget>,
    pub(crate) path: String,
    pub(crate) kind: ViewKind,
    pub(crate) line: u32,
    pub(crate) name: String,
    pub(crate) requested_head: String,
    pub(crate) requested_base: String,
    pub(crate) compare: crate::git::CompareKind,
    pub(crate) split: bool,
    pub(crate) before_pane_width_share: f32,
    pub(crate) highlight_source: Option<crate::diff::SourceSide>,
    pub(crate) hunk_at: u32,
    pub(crate) hunk_index: Option<usize>,
    /// `reviewable://` address of this view. Empty when the view has no place yet.
    pub(crate) address: String,
}

impl ViewSnapshot {
    /// A file in a PR snapshot has no comparison until opened as a diff.
    pub(crate) fn comparison_side(
        &self,
        side: crate::diff::SourceSide,
    ) -> Option<crate::diff::SourceSide> {
        (matches!(self.kind, ViewKind::Diff | ViewKind::PullDiff(_))
            && self.pull.as_ref().is_none_or(|p| p.file.is_none()))
        .then_some(side)
    }

    pub(crate) fn dependency(target: &crate::analysis::hover::Target) -> Option<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let source = target.external.clone()?;
        let mut view = InternalPage::RustSource(NEXT.fetch_add(1, Ordering::Relaxed)).snapshot();
        view.name.clone_from(&target.name);
        view.line = target.line;
        view.source = Some(source);
        Some(view)
    }

    pub(crate) fn blank() -> Self {
        Self {
            source: None,
            pull: None,
            endpoints: None,
            reference: None,
            path: String::new(),
            kind: ViewKind::None,
            line: 0,
            name: String::new(),
            requested_head: String::new(),
            requested_base: String::new(),
            compare: crate::git::CompareKind::Branches,
            split: false,
            before_pane_width_share: 0.5,
            highlight_source: None,
            hunk_at: 0,
            hunk_index: None,
            address: String::new(),
        }
    }

    fn pull_span(&self) -> Option<(usize, usize)> {
        let visit = self.pull.as_ref()?;
        visit
            .file
            .as_ref()
            .map_or(visit.diff_span, |file| file.span)
    }

    /// Same file, view, line, address, and compared revisions. Split layout is not a jump.
    pub(crate) fn same_place(&self, other: &Self) -> bool {
        self.path == other.path
            && self.kind == other.kind
            && self.highlight_source == other.highlight_source
            && self.endpoints == other.endpoints
            && self.reference == other.reference
            && self.pull_span() == other.pull_span()
            && self.line == other.line
            && self.name == other.name
            && self.address == other.address
            && self.requested_head == other.requested_head
            && self.requested_base == other.requested_base
            && self.compare == other.compare
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TabHistory {
    back: Vec<ViewSnapshot>,
    forward: Vec<ViewSnapshot>,
}

impl TabHistory {
    pub(crate) fn record_departure(&mut self, here: ViewSnapshot) {
        self.back.push(here);
        self.forward.clear();
    }

    pub(crate) fn go_back(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let previous = self.back.pop()?;
        self.forward.push(here);
        Some(previous)
    }

    pub(crate) fn go_forward(&mut self, here: ViewSnapshot) -> Option<ViewSnapshot> {
        let next = self.forward.pop()?;
        self.back.push(here);
        Some(next)
    }

    pub(crate) fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(crate) fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

/// Label for one history row: the symbol when the snapshot has one, then the file and line.
pub(crate) fn history_label(view: &ViewSnapshot) -> String {
    if let ViewKind::PullReview(n) = view.kind {
        return format!("PR #{n} review");
    }
    if let ViewKind::PullCommits(n) = view.kind {
        return format!("PR #{n} commits");
    }
    if let ViewKind::PullDiff(n) = view.kind {
        let scope = if view.compare == crate::git::CompareKind::Commits {
            if view.requested_base.is_empty() {
                format!(" · {}", crate::git::short_oid(&view.requested_head))
            } else {
                format!(
                    " · {}…{}",
                    crate::git::short_oid(&view.requested_base),
                    crate::git::short_oid(&view.requested_head)
                )
            }
        } else {
            String::new()
        };
        return format!("{} · PR #{n}{scope}", view.path);
    }
    if let ViewKind::Internal(page) = view.kind {
        return view.source.as_ref().map_or_else(
            || page.title(),
            |s| format!("{} · {}#L{}", view.name, s.label, view.line),
        );
    }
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
pub(crate) struct TabState {
    pub(crate) id: u64,
    pub(crate) history: TabHistory,
    pub(crate) view: ViewSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabStrip {
    tabs: Vec<TabState>,
    active: usize,
    next_id: u64,
}

impl TabStrip {
    pub(crate) fn new(view: ViewSnapshot) -> Self {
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

    pub(crate) fn active_index(&self) -> usize {
        self.active
    }

    pub(crate) fn active(&self) -> &TabState {
        &self.tabs[self.active]
    }

    pub(crate) fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active]
    }

    pub(crate) fn tabs(&self) -> &[TabState] {
        &self.tabs
    }

    pub(crate) fn can_back(&self) -> bool {
        self.active().history.can_back()
    }

    pub(crate) fn can_forward(&self) -> bool {
        self.active().history.can_forward()
    }

    /// Earlier views in this tab, newest first. That is the order Back visits.
    pub(crate) fn earlier(&self) -> Vec<ViewSnapshot> {
        self.active().history.back.iter().rev().cloned().collect()
    }

    /// Later views in this tab, nearest first. That is the order Forward visits.
    pub(crate) fn later(&self) -> Vec<ViewSnapshot> {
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
    pub(crate) fn select_earlier(&mut self, index: usize) -> Option<ViewSnapshot> {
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
    pub(crate) fn select_later(&mut self, index: usize) -> Option<ViewSnapshot> {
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

    /// Both ends matter when the user can still see and click the source.
    pub(crate) fn repeats_jump(&self, from: &ViewSnapshot, to: &ViewSnapshot) -> bool {
        let tab = self.active();
        tab.view.same_place(to)
            && tab
                .history
                .back
                .last()
                .is_some_and(|previous| previous.same_place(from))
    }

    /// Remember the current view, then show `destination` in this tab.
    pub(crate) fn record_jump(&mut self, destination: ViewSnapshot) {
        let here = self.tabs[self.active].view.clone();
        if here.same_place(&destination) {
            self.tabs[self.active].view = destination;
            return;
        }
        self.tabs[self.active].history.record_departure(here);
        self.tabs[self.active].view = destination;
    }

    pub(crate) fn go_back(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let previous = self.tabs[self.active].history.go_back(here)?;
        self.tabs[self.active].view = previous.clone();
        Some(previous)
    }

    pub(crate) fn go_forward(&mut self) -> Option<ViewSnapshot> {
        let here = self.tabs[self.active].view.clone();
        let next = self.tabs[self.active].history.go_forward(here)?;
        self.tabs[self.active].view = next.clone();
        Some(next)
    }

    /// A new tab starts with an empty jump list. It does not copy the old one.
    pub(crate) fn open_new(&mut self, view: ViewSnapshot) {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.tabs.push(TabState {
            id,
            history: TabHistory::default(),
            view,
        });
        self.active = self.tabs.len() - 1;
    }

    /// Move a tab to the target's position without navigating. Return the
    /// permutation for the host's parallel selection list.
    pub(crate) fn move_tab(&mut self, id: u64, target: u64) -> Option<(usize, usize)> {
        let from = self.tabs.iter().position(|tab| tab.id == id)?;
        let to = self.tabs.iter().position(|tab| tab.id == target)?;
        if from == to {
            return None;
        }
        let active = self.active().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.id == active)
            .expect("moving a tab preserves the active tab");
        Some((from, to))
    }

    pub(crate) fn select(&mut self, index: usize) -> Option<ViewSnapshot> {
        if index >= self.tabs.len() {
            return None;
        }
        self.active = index;
        Some(self.tabs[index].view.clone())
    }

    pub(crate) fn close(&mut self, index: usize) -> Option<ViewSnapshot> {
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

pub(crate) fn tab_label(view: &ViewSnapshot) -> String {
    let name = view
        .path
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("New tab");
    match view.kind {
        ViewKind::Internal(InternalPage::RustSource(_)) => format!("{} · Rust", view.name),
        ViewKind::Internal(page) => page.title(),
        ViewKind::PullReview(n) => format!("PR #{n} review"),
        ViewKind::PullCommits(n) => format!("PR #{n} commits"),
        ViewKind::PullDiff(n) if view.path.is_empty() => {
            format!(
                "#{n} · Commit {}",
                crate::git::short_oid(&view.requested_head)
            )
        }
        ViewKind::PullDiff(n) if view.pull.as_ref().is_some_and(|p| p.file.is_some()) => {
            format!("#{n} · {name}")
        }
        ViewKind::PullDiff(n) => format!("#{n} · {name} diff"),
        ViewKind::Diff => format!("{name} diff"),
        ViewKind::File => name.to_owned(),
        ViewKind::None => "New tab".to_owned(),
    }
}
