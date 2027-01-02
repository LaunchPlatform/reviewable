//! Pull request workspace. Its remote patches never replace the local Git session.
mod analysis;
mod diff_nav;
mod document;
mod file_comment;
pub(super) mod file_preview;
mod github;
mod images;
mod lifecycle;
mod markdown;
mod navigation;
mod operations;
mod preview;
mod ranges;
mod refresh;
mod reviews;
mod snapshot;
mod source_index;
pub(super) mod tree;
mod view;
mod visit;

use super::commits::{CommitClick, CommitSelection};
use super::nav::NavKey;
use super::worker::Worker;
use super::{DiffOrigin, SourceDocument};
use crate::git::ChangedFile;
use crate::github::{MergeMethod, MergeRules};
use github::{Details, Failure, Request, Response};
use markdown::Markdown;
use refresh::ListRefresh;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
#[cfg(any(test, feature = "storybook"))]
pub(super) use view::page;
#[cfg(feature = "storybook")]
pub(super) use view::{CopyLabels, action_colors};
pub(super) use view::{
    cleanup_status, page_with_history, pr_sidebar, review_files, review_git, review_header, status,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PullStatus {
    #[default]
    Open,
    Draft,
    Merged,
    Closed,
    Unavailable,
}

impl PullStatus {
    fn from_state(state: &str) -> Self {
        match state {
            "OPEN" => Self::Open,
            "MERGED" => Self::Merged,
            "CLOSED" => Self::Closed,
            _ => Self::Unavailable,
        }
    }

    fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StackEntry {
    number: u64,
    position: u64,
    size: u64,
}

impl StackEntry {
    fn label(self) -> String {
        format!("Stack {} · {}/{}", self.number, self.position, self.size)
    }
}

#[derive(Clone, Default)]
struct Pull {
    stack: Option<StackEntry>,
    pending_count: usize,
    number: u64,
    title: String,
    author: String,
    avatar_url: Option<String>,
    identity: Option<crate::settings::PrAuthor>,
    trusted: bool,
    base_branch: String,
    base_oid: String,
    head_branch: String,
    cross_repository: bool,
    head_oid: String,
    status: PullStatus,
    commit_total: usize,
    commits: Vec<(String, String)>,
}

impl Pull {
    fn matches(&self, filter: &str) -> bool {
        if filter.trim().is_empty() {
            return true;
        }
        let title = self.title.to_lowercase();
        let author = self.author.to_lowercase();
        let branch = self.head_branch.to_lowercase();
        let base = self.base_branch.to_lowercase();
        let number = self.number.to_string();
        filter.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            if let Some(login) = word.strip_prefix('@') {
                author.contains(login)
            } else if let Some(id) = word.strip_prefix('#') {
                number.contains(id)
            } else {
                title.contains(&word)
                    || author.contains(&word)
                    || number.contains(&word)
                    || branch.contains(&word)
                    || base.contains(&word)
            }
        })
    }
}

#[derive(Clone, Default)]
struct Revisions {
    before_oid: String,
    after_oid: String,
    store: Option<Arc<crate::git::review::Store>>,
}

#[derive(Clone, Default)]
struct Changes {
    direction: isize,
    revisions: Revisions,
    recent: std::collections::VecDeque<usize>,
    prefetched: Vec<usize>,

    files: Vec<ChangedFile>,
    patches: Vec<SourceDocument>,
    // Shared across document installs and metadata refreshes for exactly
    // this cached PR comparison. A changed base or head creates a new slot.
    review_ranges: Arc<std::sync::OnceLock<ranges::Map>>,
    hunks: Vec<(usize, usize)>,
}

impl Changes {
    #[cfg(any(test, feature = "storybook"))]
    fn add_patch(&mut self, patch: &str) {
        let Some(file) = self.files.last_mut() else {
            return;
        };
        let parsed = crate::diff::parse_unified(patch);
        let slot = Arc::make_mut(&mut self.review_ranges);
        slot.get_or_init(Default::default);
        if let Some(map) = slot.get_mut() {
            map.insert(file.path.clone(), ranges::Ranges::from_patch(&parsed.lines));
        }
        let center = SourceDocument::diff(file.path.clone(), parsed, DiffOrigin::GitHub);
        if let SourceDocument::Diff { cache, .. } = &center {
            file.hunk_count = cache.hunk_marks.len();
            let index = self.patches.len();
            self.hunks.extend((0..file.hunk_count).map(|h| (index, h)));
        }
        self.patches.push(center);
    }
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub(super) enum PrTab {
    #[default]
    Overview,
    Commits,
    Review,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Event {
    Refresh,
    CancelRefresh,
    Filter(String),
    Connect,
    Settings,
    Back,
    ReviewOnce,
    TrustAuthor,
    AllowImages,
    AllowRepoImages,
    Expand(u64),
    Open(usize),
    OpenTab(usize),
    OpenStackPull {
        number: u64,
        title: String,
        new_tab: bool,
    },
    OpenReview(usize, bool),
    ReviewComment(Box<crate::shell::ViewSnapshot>, bool),
    Commit(usize, usize, CommitClick),
    Cursor(usize),
    Anchor,
    LeaveReview,
    RetryTree,
    RetryReview,
    RetryRanges,
    CancelChanges(u64),
    Browse(crate::shell::PullFile, bool),
    Predict(usize),
    File(usize),
    FileTab(usize),
    Step(NavKey),
    Hunk {
        from: Option<usize>,
        to: usize,
    },
    SelectPrTab(PrTab),
    ConfirmClose,
    ChangeStatus(lifecycle::Action),
    ChooseMethod(MergeMethod),
    AutoDelete(bool),
    Confirm,
    SetMergeRules(MergeRules),
    Cancel,
    CancelOperation,
    Merge,
    DeleteBranch,
    SwitchAndRetry(u64),
    Edit(String),
    Comment,
    SendLine,
    ToggleThread(usize),
    EditInline(usize, String),
    EditPending(usize, String),
    DeleteInline(usize),
    DeletePending(usize),
    SetVerdict(reviews::Verdict),
    Summary(String),
    SetAttribution(bool),
    SubmitReview,
    ReloadReview,
    Close,
}

#[derive(Default)]
struct MergeChoice {
    merge_wait: Option<github::MergeWait>,
    operation_error: Option<(&'static str, String)>,
    finished_at: Option<f64>,
    method: Option<MergeMethod>,
    delete: Option<bool>,
    local_retry: Option<github::Branch>,
    notice: Option<CleanupNotice>,
}

pub(super) struct WorkingTreeSummary {
    pub(super) branch: String,
    pub(super) tree: crate::worktree::TreeNode,
    pub(super) truncated: bool,
}

struct CleanupNotice {
    message: String,
    switch: bool,
}

#[derive(Default, PartialEq, Eq)]
struct MergeDefaults {
    delete: bool,
    local: bool,
}

#[derive(Default)]
pub(super) struct State {
    refresh: ListRefresh,
    git_root: std::path::PathBuf,
    source_index: source_index::PrSourceIndexState,
    parked: Option<Box<source_index::Parked>>,
    browser: source_index::Browser,
    predicted: Option<usize>,
    document: document::Load,
    warming: document::Warming,
    preview: preview::Preview,
    request_awaiting_trust: Option<Request>,
    one_time_access: bool,
    visit_store: Option<Arc<crate::git::review::Store>>,
    visit: visit::Visit,
    repo: String,
    list: Vec<Pull>,
    pub(super) list_revision: u64,
    filter: String,
    authors: Pictures,
    lookup: Option<u64>,
    expanded: HashSet<u64>,
    selected: Option<usize>,
    // Background requests must not scroll the list back to the selection.
    selection_generation: u64,
    details: Option<Box<Details>>,
    cache: std::collections::VecDeque<(u64, Box<Details>)>,
    commit: Option<(CommitSelection, Changes)>,
    commit_cache: std::collections::VecDeque<(u64, CommitSelection, Changes)>,
    cursor: usize,
    anchor: Option<usize>,
    file: Option<usize>,
    hunk: Option<usize>,
    hud: navigation::Hud,
    viewer: std::cell::RefCell<super::text_view::PatchState>,
    tab: PrTab,
    worker: Option<Worker<Result<Response, Failure>>>,
    pictures: Pictures,
    images: images::Images,
    error: Option<Failure>,
    writing: bool,
    operations: Vec<operations::Job>,
    catalog_reload: Option<Worker<Option<crate::git::BranchCatalog>>>,
    writes: Vec<reviews::Job>,
    review_stage: reviews::Stage,
    confirm: Option<MergeRules>,
    confirm_close: Option<u64>,
    #[cfg(feature = "storybook")]
    preview_closed_status: PullStatus,
    file_comments: file_comment::Policy,
    page_width: crate::settings::PrPageWidth,
    custom_page_width: u16,
    github_review_attribution: crate::settings::GithubReviewAttribution,
    defaults: MergeDefaults,
    pub(super) checkout: Option<WorkingTreeSummary>,
    pub(super) refreshed_branches: Option<crate::git::BranchCatalog>,
    choices: HashMap<u64, MergeChoice>,
    repositories: Option<Arc<crate::github::Repositories>>,
    draft: String,
    drafts: HashMap<u64, String>,
    draft_repo: String,
    generation: u64,
    phase: crate::timing::Phase,
    phases: Option<std::sync::mpsc::Receiver<crate::timing::Phase>>,
    started: Option<std::time::Instant>,
}

#[derive(Default)]
struct Pictures {
    textures: std::collections::HashMap<String, egui::TextureHandle>,
    pending: Option<std::sync::mpsc::Receiver<(String, egui::ColorImage)>>,
    worker: Option<Worker<()>>,
}

impl Pictures {
    fn stop(&mut self) {
        self.worker = None;
        self.pending = None;
    }

    fn start(&mut self, ctx: &egui::Context, author: &str, urls: &HashMap<String, String>) {
        self.stop();
        let mut missing: HashSet<_> = urls
            .values()
            .filter(|url| !self.textures.contains_key(*url))
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        // Include inline reviewers while bounding the number of avatar requests.
        if self.textures.len() + missing.len() > 256 {
            let visible: HashSet<_> = urls.values().collect();
            self.textures.retain(|url, _| visible.contains(url));
        }
        let first = urls.get(author).and_then(|url| missing.take(url));
        let (send, receive) = std::sync::mpsc::channel();
        self.pending = Some(receive);
        let wake = ctx.clone();
        self.worker = Worker::start("pull-avatars", ctx.clone(), move |cancel| {
            for url in first.into_iter().chain(missing).take(256) {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if let Some(image) = crate::github::avatar::fetch(&url) {
                    let size = [crate::idx(image.width()), crate::idx(image.height())];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &image);
                    if send.send((url, image)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            }
        })
        .ok();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let _ = Worker::poll(&mut self.worker);
        if let Some(rx) = &self.pending {
            for (url, image) in rx.try_iter() {
                self.textures.insert(
                    url,
                    ctx.load_texture("PR avatar", image, egui::TextureOptions::LINEAR),
                );
            }
        }
        if self.worker.is_none() {
            self.pending = None;
        }
    }
}

impl State {
    pub(super) fn set_view(&mut self, wrap: super::text_view::LineWrap, nav: super::NavMode) {
        self.set_zen(nav);
        self.viewer.get_mut().wrap = wrap;
    }
    pub(super) fn progress_visible(&self) -> bool {
        self.worker.is_some() && self.progress_due()
    }

    fn progress_due(&self) -> bool {
        self.started
            .is_some_and(|start| start.elapsed() >= super::app::PROGRESS_SHOW_DELAY)
    }

    pub(super) fn repository(&self) -> &str {
        &self.repo
    }
    pub(super) fn number(&self) -> Option<u64> {
        Some(self.current()?.number)
    }
    pub(super) fn visible(&self) -> bool {
        self.selected.is_some()
    }

    // Keep each stack at its first (newest) listing. Reorder the underlying
    // rows once so the sidebar, keyboard navigation and Zen agree.
    fn group_stacks(&mut self) {
        if !self.list.iter().any(|p| p.stack.is_some()) {
            return;
        }
        let selected = self.number();
        let mut first = HashMap::new();
        let order: HashMap<_, _> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let key = p.stack.map_or((i, 0), |entry| {
                    (*first.entry(entry.number).or_insert(i), entry.position)
                });
                (p.number, key)
            })
            .collect();
        self.list.sort_by_key(|p| order[&p.number]);
        self.selected = selected.and_then(|n| self.list.iter().position(|p| p.number == n));
    }

    // Details include the full stack, even when only a subset is in the list.
    // An insertion can change sibling positions without moving the selected PR.
    fn sync_stack(&mut self, plan: &github::MergePlan) -> bool {
        let Some(entry) = self.current().and_then(|p| p.stack) else {
            return false;
        };
        let (below, above): (&[_], &[_]) = match plan {
            github::MergePlan::Stack {
                pulls, remaining, ..
            } => (pulls, remaining),
            github::MergePlan::History { members, .. } => (members, &[]),
            _ => return false,
        };
        let positions: HashMap<_, _> = below
            .iter()
            .chain(above)
            .zip(1_u64..)
            .map(|(p, position)| (p.number, position))
            .collect();
        let mut changed = false;
        for p in &mut self.list {
            let next = match positions.get(&p.number) {
                Some(&position) => Some(StackEntry { position, ..entry }),
                None if p.stack.is_some_and(|old| old.number == entry.number) => None,
                None => continue,
            };
            changed |= p.stack != next;
            p.stack = next;
        }
        changed
    }

    // Keep stable indices for the active page, even after its row disappears.
    fn open_pulls(&self) -> impl DoubleEndedIterator<Item = (usize, &Pull)> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, p)| p.status.is_open())
    }

    fn filtered_pulls(&self) -> impl DoubleEndedIterator<Item = (usize, &Pull)> {
        self.open_pulls().filter(|(_, p)| p.matches(&self.filter))
    }

    pub(super) fn preview_open(&self, target: &str) -> Option<Event> {
        if !self.repo.eq_ignore_ascii_case("LaunchPlatform/reviewable") {
            return None;
        }
        let branch = target.strip_prefix("refs/heads/");
        let number = target.parse::<u64>().ok();
        let mut matches = self.open_pulls().filter(|(_, pull)| match branch {
            Some(name) => !pull.cross_repository && pull.head_branch == name,
            None => Some(pull.number) == number,
        });
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(Event::Open(index))
    }

    pub(super) fn has_pulls(&self) -> bool {
        self.open_pulls().next().is_some()
    }
    pub(super) fn started(&self) -> bool {
        self.generation > 0
    }
    pub(super) fn unavailable(&self) -> bool {
        self.repo.is_empty()
    }
    fn current(&self) -> Option<&Pull> {
        self.list.get(self.selected?)
    }
    fn changes(&self) -> Option<&Changes> {
        if self.request_awaiting_trust.is_some() {
            return None;
        }
        if let Some((_, c)) = &self.commit {
            return Some(c);
        }
        self.details
            .as_ref()
            .map(|d| d.changes.as_ref())
            .or(self.preview.changes.as_ref())
    }

    fn step(&mut self, key: NavKey) {
        let Some(changes) = self.changes() else {
            return;
        };
        let next = match (key, self.hunk) {
            (NavKey::J, Some(i)) => Some(i + 1),
            (NavKey::K, Some(i)) => i.checked_sub(1),
            (NavKey::J, None) => changes
                .hunks
                .iter()
                .position(|&(f, _)| self.file.is_none_or(|file| f >= file)),
            (NavKey::K, None) => changes
                .hunks
                .iter()
                .rposition(|&(f, _)| self.file.is_some_and(|file| f < file)),
            _ => None,
        };
        if let Some(i) = next
            && let Some(&(file, _)) = changes.hunks.get(i)
        {
            let last = key == NavKey::K
                && self.file != Some(file)
                && matches!(changes.patches.get(file), Some(SourceDocument::None));
            if self.file != Some(file) {
                self.select_file(file);
                self.visit.requested_hunk = last.then_some(usize::MAX);
            }
            self.hunk = Some(i);
            self.viewer.get_mut().reset_navigation();
            self.viewer.get_mut().reveal = true;
        }
    }

    // Available before the asynchronously prepared symbol index.
    pub(super) fn before_oid(&self) -> Option<&str> {
        self.before_path()?;
        Some(&self.changes()?.revisions.before_oid)
    }

    pub(super) fn before_path(&self) -> Option<&str> {
        if self.visit.pending.is_some() || self.browser.target.is_some() {
            return None;
        }
        let file = self.changes()?.files.get(self.file?)?;
        Some(file.old_path.as_deref().unwrap_or(&file.path))
    }

    pub(super) fn review_document(&self) -> Option<&SourceDocument> {
        if self.visit.pending.is_some() {
            return None;
        }
        if self.browser.target.is_some() {
            return self.browser.center.as_ref();
        }
        self.changes()?
            .patches
            .get(self.file?)
            .filter(|c| matches!(c, SourceDocument::Diff { .. }))
    }

    pub(super) fn has_review_source(&self) -> bool {
        self.review_document().is_some() || self.viewer.borrow().has_project_inspection()
    }

    pub(super) fn take_inspection_request(&self) -> bool {
        self.viewer.borrow_mut().take_inspection_request()
    }

    pub(super) fn show_tool_dock(
        &self,
        ui: &mut egui::Ui,
        state: &mut super::tool_dock::ToolDockState,
    ) {
        use crate::ui::type_hover::Phase;
        let mut viewer = self.viewer.borrow_mut();
        viewer.project = self.project_index();
        let processing = matches!(
            self.project_phase(crate::ui::app::PROGRESS_SHOW_DELAY),
            Some(Phase::Preparing | Phase::Indexing | Phase::Analyzing(_))
        );
        viewer.show_tool_dock(ui, self.review_document(), state, processing.into());
    }

    fn select_file(&mut self, i: usize) {
        let start = std::time::Instant::now();
        self.document
            .measure_selection(i, self.changes(), self.predicted);
        self.browser = source_index::Browser::default();
        self.visit.requested_hunk = None;
        if self.file != Some(i) {
            self.viewer.get_mut().switch_file();
        }
        if let Some(previous) = self.file.filter(|p| *p != i) {
            if let Some((_, c)) = &mut self.commit {
                c.direction = if i < previous { -1 } else { 1 };
            } else if let Some(d) = &mut self.details {
                Arc::make_mut(&mut d.changes).direction = if i < previous { -1 } else { 1 };
            } else if let Some(c) = &mut self.preview.changes {
                c.direction = if i < previous { -1 } else { 1 };
            }
        }
        self.viewer.get_mut().start_timing(start);
        self.predicted = None;
        self.warming.navigate(start);
        self.document.select(i);
        self.hunk = self
            .changes()
            .and_then(|c| c.hunks.iter().position(|&(f, _)| f == i));
        self.file = Some(i);
        self.viewer.get_mut().reset_navigation();
        self.viewer.get_mut().reveal = true;
    }

    pub(super) fn author_awaiting_trust(&self) -> Option<&crate::settings::PrAuthor> {
        self.request_awaiting_trust.as_ref()?;
        self.current()?.identity.as_ref()
    }

    pub(super) fn sync_trust(&mut self, grants: &[crate::settings::PrAuthor]) {
        for pull in &mut self.list {
            let trusted = pull
                .identity
                .as_ref()
                .is_some_and(|key| grants.contains(key));
            if pull.trusted && !trusted {
                self.viewer.get_mut().forget_reviews(pull.number);
                self.viewer.get_mut().clear_cached_review();
                self.cache.retain(|(n, _)| *n != pull.number);
                self.commit_cache.retain(|(n, _, _)| *n != pull.number);
            }
            pull.trusted = trusted;
        }
        if self.current().is_some_and(|p| !p.trusted)
            && !self.one_time_access
            && self.request_awaiting_trust.is_none()
        {
            self.source_index = source_index::PrSourceIndexState::default();
            self.save_draft();
            if !self.writes.is_empty() {
                self.writes.clear();
                self.review_stage = reviews::Stage::Sending;
                self.writing = false;
            }
            if !self.writing {
                self.worker = None;
            }
            self.end_image_access();
            self.details = None;
            self.pictures.stop();
            self.reset_page();
            self.selected = None;
            self.visit.tab = None;
        }
    }

    fn start(&mut self, ctx: &egui::Context, request: Request) {
        self.confirm_close = None;
        self.review_stage = reviews::Stage::Sending;
        if let Request::List(root) = &request {
            self.git_root.clone_from(root);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut checkout = snapshot::PrComparisonLoader {
            parent: Arc::default(),
            progress: crate::timing::Progress(Some(tx)),
            root: self.git_root.clone(),
            retention: if self.one_time_access {
                crate::git::review::Retention::Session
            } else {
                crate::git::review::Retention::Persistent
            },
            target: self.current().map(Into::into),
            store: self
                .details
                .as_ref()
                .and_then(|d| d.changes.revisions.store.clone())
                .or_else(|| self.visit_store.clone()),
        };
        let metadata = matches!(request, Request::List(_) | Request::Lookup(..));
        self.lookup = if let Request::Lookup(_, n) = &request {
            Some(*n)
        } else {
            None
        };
        if !metadata
            && self
                .current()
                .is_some_and(|p| p.status == PullStatus::Unavailable)
        {
            return;
        }
        let api = self.repositories.clone();
        self.error = None;
        self.generation += 1;
        if !metadata && !self.one_time_access && !self.current().is_some_and(|p| p.trusted) {
            self.worker = None;
            self.request_awaiting_trust = Some(request);
            return;
        }
        self.start_preview(ctx, &request);
        self.phase = crate::timing::Phase::Starting;
        self.phases = Some(rx);
        self.started = Some(std::time::Instant::now());
        self.writing = matches!(
            request,
            Request::DeleteBranch(..)
                | Request::RetryLocal(..)
                | Request::Comment(..)
                | Request::WriteReview(..)
        );
        // Replacing the worker drops its receiver and cancels the old generation.
        let wake = ctx.clone();
        self.worker = match Worker::spawn(
            "pull-request",
            move || wake.request_repaint(),
            move |cancel| {
                checkout.parent = Arc::clone(cancel);
                let _open = matches!(
                    request,
                    Request::Details(..) | Request::Commit(..) | Request::Compare(..)
                )
                .then(|| checkout.progress.enter(crate::timing::Phase::Starting));
                github::execute_with(api.as_ref(), request, &checkout, cancel)
            },
        ) {
            Ok(worker) => Some(worker),
            Err(err) => {
                self.writing = false;
                self.error = Some(Failure::Message(err.to_string()));
                None
            }
        };
        // The empty pane needs immediate feedback. Keep quiet refreshes delayed.
        if self.loading_changes() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(super::app::PROGRESS_SHOW_DELAY);
        }
    }

    fn needs_initial_list(&self) -> bool {
        self.unavailable() && !self.started()
    }

    fn sync_access(
        &mut self,
        api: Option<&Arc<crate::github::Repositories>>,
        ctx: &egui::Context,
        root: &Path,
    ) {
        match (&self.repositories, api) {
            (None, None) => return,
            (Some(old), Some(new)) if Arc::ptr_eq(old, new) => {
                // A project reset retains the account but drops the previous list.
                if self.needs_initial_list() {
                    self.start(ctx, Request::List(root.to_owned()));
                }
                return;
            }
            _ => {}
        }
        // Token rotation for an unchanged installation should preserve the review.
        if let (Some(old), Some(new)) = (&self.repositories, api)
            && old.account_id == new.account_id
        {
            self.operations.retain(|job| new.allows(&job.repo));
            if new.allows(&self.repo) {
                self.repositories = api.cloned();
                // A late 401 from the previous token cannot revoke the new session.
                let retry = matches!(self.refresh.error, Some(Failure::Network));
                self.refresh = ListRefresh::default();
                if retry {
                    self.refresh_list(ctx, root);
                }
                return;
            }
        } else {
            self.operations.clear();
        }
        // Drop the foreground workers when their account or access changes.
        *self = Self {
            operations: std::mem::take(&mut self.operations),
            repositories: api.cloned(),
            ..Self::default()
        };
        if api.is_some() {
            self.start(ctx, Request::List(root.to_owned()));
        }
    }

    pub(super) fn sync_github(
        &mut self,
        connection: &super::app::github::Connection,
        ctx: &egui::Context,
        root: &Path,
    ) {
        if !connection.view.has_network_error() {
            if connection.view.busy.is_some()
                && connection.repositories.is_some()
                && (self.repositories.is_none() || self.needs_initial_list())
            {
                // A newly opened sidebar must wait for the replacement client too.
                self.error = None;
                return;
            }
            self.refresh.checking_access = connection
                .view
                .busy
                .filter(|_| matches!(self.refresh.error, Some(Failure::Network)));
            self.sync_access(connection.repositories.as_ref(), ctx, root);
            if connection.repositories.is_none() {
                self.error = (!connection.checking_access()).then_some(Failure::SignIn);
            }
            return;
        }
        // The last client may predate token rotation. Discard its pending list
        // reply and wait for verified access before refreshing cached rows.
        if self.unavailable() {
            self.worker = None;
            self.error = Some(Failure::Network);
        } else {
            self.refresh = ListRefresh::default();
            self.refresh.error = Some(Failure::Network);
        }
    }

    pub(super) fn poll_viewer(&mut self, ctx: &egui::Context) {
        self.viewer.get_mut().poll(ctx);
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, grants: &[crate::settings::PrAuthor]) {
        self.poll_viewer(ctx);
        self.poll_review(ctx, grants);
        self.poll_operations(ctx);
        self.poll_refresh(ctx, grants);
        self.poll_preview();
        self.poll_document(ctx);
        self.poll_ranges();
    }

    fn apply_cleanup(&mut self, report: Option<github::CleanupReport>) {
        let Some(n) = self.number() else { return };
        self.apply_pull_cleanup(
            n,
            self.details.as_ref().and_then(|d| d.source.clone()),
            report,
        );
    }

    fn apply_pull_cleanup(
        &mut self,
        n: u64,
        source: Option<github::Branch>,
        report: Option<github::CleanupReport>,
    ) -> bool {
        use github::CleanupReport;
        let updated = matches!(
            report,
            Some(CleanupReport::Refreshed(_) | CleanupReport::RemovedWithWarning(..))
        );
        if updated {
            self.catalog_reload = None;
            for job in &mut self.operations {
                job.catalog_stale = true;
            }
        }
        let choice = self.choices.entry(n).or_default();
        choice.local_retry = None;
        let switch = matches!(report, Some(CleanupReport::CheckedOut(_)));
        let message = match report {
            Some(CleanupReport::Warning(msg) | CleanupReport::CheckedOut(msg)) => {
                choice.local_retry = source;
                Some(msg)
            }
            Some(CleanupReport::Skipped(msg)) => Some(msg.into()),
            Some(CleanupReport::Refreshed(catalog)) => {
                self.refreshed_branches = Some(catalog);
                None
            }
            Some(CleanupReport::RemovedWithWarning(catalog, msg)) => {
                self.refreshed_branches = catalog;
                Some(msg)
            }
            None => None,
        };
        choice.notice = message.map(|message| CleanupNotice { message, switch });
        updated
    }

    fn cleanup_notice(&self, n: u64) -> Option<&CleanupNotice> {
        if self.number() != Some(n) || self.request_awaiting_trust.is_some() {
            return None;
        }
        let choice = self.choices.get(&n)?;
        if choice.local_retry.is_some() && self.local_retry().is_none() {
            return None;
        }
        choice.notice.as_ref()
    }

    pub(super) fn has_cleanup_notice(&self, n: u64) -> bool {
        self.cleanup_notice(n).is_some()
    }

    fn poll_review(&mut self, ctx: &egui::Context, grants: &[crate::settings::PrAuthor]) {
        self.poll_writes(ctx, grants);
        self.pictures.poll(ctx);
        self.authors.poll(ctx);
        // The animated bar already schedules repaints. Drain only the active
        // request and display its latest stage, skipping short-lived steps.
        if let Some(rx) = &self.phases
            && let Some(phase) = rx.try_iter().last()
        {
            self.phase = phase;
        }
        let Some(reply) = Worker::poll(&mut self.worker) else {
            return;
        };
        self.phases = None;
        self.writing = false;
        let result =
            reply.unwrap_or_else(|_| Err(Failure::Message("GitHub worker stopped.".into())));
        if std::mem::take(&mut self.review_stage) == reviews::Stage::Refreshing {
            self.finish_writes();
            if result.is_err() {
                self.mark_review_stale();
                return;
            }
        }
        if result.is_err() && self.preview.changes.is_some() {
            let pending = self.file.and_then(|_| self.snapshot());
            self.reset_page();
            self.visit.pending = pending;
        }
        self.apply_response(ctx, grants, result);
        self.preview = preview::Preview::default();
    }

    fn apply_response(
        &mut self,
        ctx: &egui::Context,
        grants: &[crate::settings::PrAuthor],
        result: Result<Response, Failure>,
    ) {
        match result {
            Err(Failure::SignIn) => {
                *self = Self {
                    operations: std::mem::take(&mut self.operations),
                    error: Some(Failure::SignIn),
                    generation: self.generation,
                    repositories: self.repositories.clone(),
                    ..Self::default()
                };
            }
            Err(error) => self.error = Some(error),
            Ok(Response::List(repo, mut list)) => {
                self.prepare_list(&repo, &mut list, grants);
                if !self.draft_repo.eq_ignore_ascii_case(&repo) {
                    self.choices.clear();
                    self.drafts.clear();
                    self.draft_repo.clone_from(&repo);
                }
                self.repo = repo;
                self.list = list;
                self.group_stacks();
                self.list_revision = self.list_revision.wrapping_add(1);
                let authors = self
                    .open_pulls()
                    .filter_map(|(_, p)| Some((p.author.clone(), p.avatar_url.clone()?)))
                    .collect();
                let first = self.list.first().map_or("", |p| p.author.as_str());
                self.authors.start(ctx, first, &authors);
                self.sync_trust(grants);
                if let Some(i) = self.selected
                    && self.worker.is_none()
                    && self.request_awaiting_trust.is_none()
                    && self.commit.is_none()
                {
                    self.start(ctx, self.details_request(i));
                }
            }
            Ok(Response::Found(pull)) => {
                self.list.push(*pull);
                self.group_stacks();
                self.list_revision = self.list_revision.wrapping_add(1);
                self.sync_trust(grants);
            }
            Ok(Response::Details(pull, details)) => self.install_details(ctx, *pull, details),
            Ok(Response::Commit(changes)) => {
                if let Some((_, c)) = &mut self.commit {
                    if self.one_time_access {
                        self.visit_store.clone_from(&changes.revisions.store);
                    }
                    *c = changes;
                    if !c.files.is_empty() && self.browser.target.is_none() {
                        self.select_file(0);
                    }
                    self.restore_file();
                    self.enter_loaded_commit(ctx.input(|input| input.time));
                    self.visit.changed = true;
                }
            }
            Ok(Response::Closed) => {
                self.end_visit();
                self.source_index = source_index::PrSourceIndexState::default();
                if let Some(i) = self.selected {
                    self.list[i].status = PullStatus::Unavailable;
                    self.list_revision = self.list_revision.wrapping_add(1);
                    let n = self.list[i].number;
                    self.viewer.get_mut().forget_reviews(n);
                    self.commit_cache.retain(|(num, _, _)| *num != n);
                    self.commit = None;
                }
                self.reset_page();
                self.details = None;
                self.error = Some(Failure::Message(
                    "This pull request is unavailable or its identity changed. Refresh the PRs list."
                        .into(),
                ));
            }
            Ok(Response::Merged(_) | Response::MergeWaiting(_) | Response::StatusChanged(..)) => {
                unreachable!("background operation")
            }
            Ok(Response::Switched(checkout, report)) => {
                self.checkout = Some(checkout);
                self.apply_cleanup(report);
            }
            Ok(Response::BranchDeleted(report)) => {
                self.apply_cleanup(report);
                if let Some(details) = &mut self.details {
                    details.deletable = None;
                }
            }

            Ok(Response::Reviewed) => self.refresh_after_review(ctx),
            Ok(Response::Commented(login, time, body)) => {
                self.draft.clear();
                if let Some(details) = &mut self.details {
                    details.comments.push((login, time, body));
                }
            }
        }
    }

    fn set_status(&mut self, ctx: &egui::Context, index: usize, status: PullStatus) {
        let pull = &mut self.list[index];
        pull.status = status;
        self.list_revision = self.list_revision.wrapping_add(1);
        self.choices.entry(pull.number).or_default().finished_at =
            (!status.is_open()).then(|| ctx.input(|i| i.time));
    }

    fn mark_review_stale(&mut self) {
        if let Some(d) = &mut self.details {
            d.review.stale = true;
        }
    }

    fn refresh_after_review(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.selected {
            self.start(ctx, self.details_request(i));
        }
        if self.worker.is_some() {
            self.review_stage = reviews::Stage::Refreshing;
            self.writing = true;
        } else {
            self.writing = false;
            self.finish_writes();
            self.mark_review_stale();
        }
    }

    fn install_details(&mut self, ctx: &egui::Context, mut pull: Pull, mut details: Box<Details>) {
        let Some(index) = self.selected else { return };
        let prior = &self.list[index];
        if prior.number != pull.number {
            return;
        }
        self.choices.entry(pull.number).or_default().merge_wait = None;
        let stack_changed = prior.stack != pull.stack;
        let row_changed = prior.status != pull.status
            || prior.title != pull.title
            || prior.author != pull.author
            || prior.head_branch != pull.head_branch
            || prior.base_branch != pull.base_branch;
        if prior.status != pull.status
            || prior.head_oid != pull.head_oid
            || prior.base_branch != pull.base_branch
            || prior.title != pull.title
            || prior.head_branch != pull.head_branch
            || self.details.as_ref().is_some_and(|old| {
                old.rules != details.rules
                    || old.queue_enabled != details.queue_enabled
                    || old.plan != details.plan
                    || old.conflict != details.conflict
                    || old.methods != details.methods
                    || old.source != details.source
                    || old.deletable != details.deletable
            })
        {
            self.confirm = None;
        }
        if prior.head_oid != pull.head_oid
            || prior.base_oid != pull.base_oid
            || prior.base_branch != pull.base_branch
            || self.preview.changes.as_ref().is_some_and(|c| {
                c.revisions.before_oid != details.changes.revisions.before_oid
                    || c.revisions.after_oid != details.changes.revisions.after_oid
            })
        {
            // A force-push or retarget can reorder files, hunks and commit rows.
            let path = self
                .file
                .and_then(|i| self.changes()?.files.get(i))
                .map(|f| f.path.clone());
            self.visit.changed = true;
            self.reset_page();
            self.source_index = source_index::PrSourceIndexState::default();
            self.file = path.and_then(|p| details.changes.files.iter().position(|f| f.path == p));
            self.cursor = 0;
            self.anchor = None;
        } else if let Some(previous) = &mut self.details {
            // A file may have finished loading while metadata was being refreshed.
            details.changes = Arc::clone(&previous.changes);
            if previous.ranges.worker.is_some() {
                details.ranges = std::mem::take(&mut previous.ranges);
            }
            details.discussion_error = previous.discussion_error.take();
            details.review.restore_edits(&mut previous.review);
            if previous.review.edited {
                details.review.summary.clone_from(&previous.review.summary);
                details.review.verdict = previous.review.verdict;
                details.review.edited = true;
            }
        }
        self.promote_preview(&mut details);
        self.pictures.start(ctx, &pull.author, &details.avatars);
        pull.trusted = self.list[index].trusted;
        self.list[index] = pull;
        let siblings_changed = self.sync_stack(&details.plan);
        if stack_changed || siblings_changed {
            self.group_stacks();
        }
        if row_changed || stack_changed || siblings_changed {
            self.list_revision = self.list_revision.wrapping_add(1);
        }
        self.details = Some(details);
        self.start_ranges(ctx);
        self.install_threads();
        self.restore_file();
    }

    fn details_request(&self, index: usize) -> Request {
        let pull = &self.list[index];
        let cached = self.details.as_ref().map(|details| github::CachedDiff {
            head: pull.head_oid.clone(),
            base: pull.base_oid.clone(),
            changes: Arc::clone(&details.changes),
        });
        Request::Details(
            self.repo.clone(),
            pull.number,
            cached,
            pull.identity.clone().map(Box::new),
        )
    }

    fn end_image_access(&mut self) {
        self.images.end_visit();
        *self.viewer.get_mut().preview() = file_preview::Preview::default();
    }

    fn end_visit(&mut self) {
        self.end_image_access();
        if self.one_time_access {
            self.source_index = source_index::PrSourceIndexState::default();
            if let Some(n) = self.number() {
                self.viewer.get_mut().forget_reviews(n);
            }
            self.viewer.get_mut().clear_cached_review();
            self.visit_store = None;
            self.one_time_access = false;
            self.details = None;
            self.pictures.stop();
        }
    }

    fn park_details(&mut self) {
        self.request_awaiting_trust = None;
        self.end_visit();
        if !self.current().is_some_and(|p| p.trusted) {
            self.details = None;
        }
        if let (Some(n), Some(mut details)) = (self.number(), self.details.take()) {
            details.ranges = ranges::Load::default();
            self.cache.push_front((n, details));
            self.cache.truncate(6);
        }
    }

    pub(super) fn loading_list(&self) -> bool {
        self.worker.is_some() && (self.repo.is_empty() || self.lookup.is_some())
    }

    pub(super) fn writing(&self) -> bool {
        self.writing
    }

    fn save_draft(&mut self) {
        if let Some(n) = self.number()
            && !self.draft.is_empty()
        {
            self.drafts.insert(n, std::mem::take(&mut self.draft));
        }
    }

    fn select_pull(&mut self, index: usize) {
        if self.selected != Some(index) {
            self.save_draft();
            self.park_details();
            self.selected = Some(index);
            self.selection_generation += 1;
            self.cursor = 0;
            self.anchor = None;
            self.pictures.stop();
            let n = self.list[index].number;
            self.details = self
                .cache
                .iter()
                .position(|(number, _)| *number == n)
                .and_then(|slot| self.cache.remove(slot))
                .map(|(_, details)| details);
            self.draft = self
                .drafts
                .remove(&self.list[index].number)
                .unwrap_or_default();
        }
    }

    fn park_commit(&mut self) {
        if let Some((selection, changes)) = self.commit.take()
            && !changes.files.is_empty()
            && let Some(pull) = self.current().filter(|p| p.trusted)
        {
            self.commit_cache
                .push_front((pull.number, selection, changes));
            self.commit_cache.truncate(4);
        }
    }

    fn reset_page(&mut self) {
        self.confirm_close = None;
        self.preview = preview::Preview::default();
        self.browser = source_index::Browser::default();
        self.source_index.catalog = Arc::default();
        self.predicted = None;
        self.document = document::Load::default();
        self.warming = document::Warming::default();
        self.visit.pending = None;
        self.visit.requested_hunk = None;
        self.park_commit();
        self.file = None;
        self.hunk = None;
        self.confirm = None;
        self.viewer.get_mut().clear_document();
    }

    fn pick(&self, index: usize, i: usize, click: CommitClick) -> Option<CommitSelection> {
        let commits = &self.list.get(index)?.commits;
        let (oid, _) = commits.get(i)?;
        let previous = if self.selected == Some(index) {
            self.anchor
                .and_then(|a| commits.get(a))
                .map(|(oid, _)| CommitSelection::One { oid: oid.clone() })
                .or_else(|| self.commit.as_ref().map(|(selection, _)| selection.clone()))
                .or_else(|| {
                    // After returning from a diff the highlighted row is still the endpoint.
                    (self.tab == PrTab::Commits)
                        .then(|| commits.get(self.cursor))
                        .flatten()
                        .map(|(oid, _)| CommitSelection::One { oid: oid.clone() })
                })
                .unwrap_or_default()
        } else {
            CommitSelection::None
        };
        // GitHub returns oldest first. Git's selection model indexes newest first.
        let order = commits
            .iter()
            .rev()
            .enumerate()
            .map(|(i, (id, _))| (id.clone(), i))
            .collect();
        Some(previous.select(oid, click, &[], Some(&order)))
    }

    fn select_commit_row(&mut self, index: usize, clicked: usize, selection: &CommitSelection) {
        self.tab = if selection.is_active() {
            PrTab::Commits
        } else {
            PrTab::Overview
        };
        self.cursor = match selection {
            CommitSelection::One { oid } => self.list[index]
                .commits
                .iter()
                .position(|(id, _)| id == oid)
                .unwrap_or(clicked),
            _ => clicked,
        };
    }

    fn load_commit(&mut self, index: usize, selection: CommitSelection, ctx: &egui::Context) {
        self.reset_page();
        self.select_pull(index);
        let n = self.list[index].number;
        self.expanded.insert(n);
        self.tab = PrTab::Commits;
        self.anchor = None;
        // Commit and range endpoints are immutable. Cache only comparisons from trusted authors.
        if self.list[index].trusted
            && let Some(slot) = self
                .commit_cache
                .iter()
                .position(|(number, sel, _)| *number == n && *sel == selection)
            && let Some((_, _, changes)) = self.commit_cache.remove(slot)
        {
            self.worker = None;
            self.error = None;
            self.request_awaiting_trust = None;
            self.commit = Some((selection, changes));
            self.select_file(0);
            self.visit.changed = true;
            return;
        }
        let request = self.review_request(index, &selection);
        if selection.is_active() {
            self.commit = Some((selection, Changes::default()));
        }
        self.start(ctx, request);
    }

    fn review_request(&self, index: usize, selection: &CommitSelection) -> Request {
        match selection {
            CommitSelection::None => self.details_request(index),
            CommitSelection::One { oid } => Request::Commit(self.repo.clone(), oid.clone()),
            CommitSelection::Pair {
                base_oid, head_oid, ..
            } => Request::Compare(self.repo.clone(), base_oid.clone(), head_oid.clone()),
        }
    }

    fn switch_view(&mut self, tab: PrTab, ctx: &egui::Context) {
        if self.selected.is_none() {
            let first = self.filtered_pulls().next().map(|(i, _)| i);
            if let Some(i) = first {
                self.select_pull(i);
                self.start(ctx, self.details_request(i));
            }
        }
        let from_commit = self.commit.is_some();
        let preview = std::mem::take(&mut self.preview);
        self.reset_page();
        self.preview = preview;
        self.tab = tab;
        self.anchor = None;
        if let Some(n) = self.number() {
            if tab == PrTab::Commits {
                self.expanded.insert(n);
            }
            if from_commit && let Some(i) = self.selected {
                self.start(ctx, self.details_request(i));
            }
        }
    }

    pub(super) fn write_blocks(&self, event: &Event) -> bool {
        use reviews::Kind;
        if !self.writing || *event == Event::CancelOperation {
            return false;
        }
        if self.writes.is_empty() {
            return true;
        }
        match event {
            Event::Summary(_) | Event::SetVerdict(_) | Event::SetAttribution(_) => {
                self.sending(Kind::Verdict)
            }
            Event::Comment | Event::Edit(_) => self.sending(Kind::Discussion),
            Event::SubmitReview => self.batch_busy(),
            Event::SendLine
            | Event::EditPending(..)
            | Event::EditInline(..)
            | Event::DeletePending(_)
            | Event::DeleteInline(_)
            | Event::ToggleThread(_)
            | Event::File(_)
            | Event::Step(_)
            | Event::Predict(_)
            | Event::Hunk { .. }
            | Event::Cursor(_)
            | Event::Anchor
            | Event::Expand(_)
            | Event::RetryRanges
            | Event::AllowImages
            | Event::AllowRepoImages
            | Event::Filter(_)
            | Event::SelectPrTab(_)
            | Event::Cancel
            | Event::ChooseMethod(_)
            | Event::AutoDelete(_)
            | Event::ReviewComment(..)
            | Event::FileTab(_)
            | Event::Browse(..) => false,
            Event::OpenReview(i, false) => self.selected != Some(*i),
            _ => true,
        }
    }

    fn blocked(&self, event: &Event) -> bool {
        if self.preview.changes.is_some() && *event == Event::RetryReview {
            return true;
        }
        if (self.preview.changes.is_some() || self.current_operation().is_some())
            && matches!(
                event,
                Event::Comment
                    | Event::ConfirmClose
                    | Event::ChangeStatus(_)
                    | Event::Merge
                    | Event::Confirm
                    | Event::SetMergeRules(_)
                    | Event::DeleteBranch
                    | Event::SwitchAndRetry(_)
                    | Event::SendLine
                    | Event::SubmitReview
                    | Event::EditPending(..)
                    | Event::EditInline(..)
                    | Event::DeletePending(_)
                    | Event::DeleteInline(_)
                    | Event::ToggleThread(_)
                    | Event::ReloadReview
            )
        {
            return true;
        }
        self.request_awaiting_trust.is_some()
            && !matches!(
                event,
                Event::TrustAuthor
                    | Event::ReviewOnce
                    | Event::Open(_)
                    | Event::OpenTab(_)
                    | Event::OpenReview(..)
                    | Event::Commit(..)
                    | Event::Close
                    | Event::Refresh
                    | Event::CancelRefresh
                    | Event::Expand(_)
            )
    }

    pub(super) fn sync_pull_settings(&mut self, settings: &crate::settings::UserSettings) {
        self.images.set_rules(&settings.markdown_resources);
        self.page_width = settings.pr_page_width;
        self.custom_page_width = settings.custom_pr_width;
        self.github_review_attribution = settings.github_review_attribution;
        self.file_comments = if settings.allow_outside_diff_file_comments {
            file_comment::Policy::Quote
        } else {
            file_comment::Policy::RequireHunk
        };
        let defaults = MergeDefaults {
            delete: settings.delete_branch_after_merge,
            local: settings.delete_local_branch,
        };
        if self.defaults != defaults {
            self.confirm = None;
            self.defaults = defaults;
        }
    }

    fn merge_method(&self, p: &Pull, d: &Details) -> Option<MergeMethod> {
        self.choices
            .get(&p.number)
            .and_then(|choice| choice.method)
            .filter(|method| d.methods.contains(method))
            .or_else(|| d.methods.first().copied())
    }

    fn auto_delete(&self, p: &Pull, d: &Details) -> bool {
        d.source.is_some()
            && self
                .choices
                .get(&p.number)
                .and_then(|choice| choice.delete)
                .unwrap_or(self.defaults.delete)
    }

    fn cleanup(&self, branch: github::Branch, root: &Path) -> github::Cleanup {
        github::Cleanup {
            branch,
            local: self.defaults.local.then(|| root.to_owned()),
        }
    }

    fn local_retry(&self) -> Option<&github::Branch> {
        let p = self.current()?;
        let d = self.details.as_ref()?;
        let branch = self.choices.get(&p.number)?.local_retry.as_ref()?;
        (self.defaults.local
            && p.status == PullStatus::Merged
            && d.deletable.is_none()
            && d.source.as_ref() == Some(branch))
        .then_some(branch)
    }

    fn switch_and_retry(&mut self, n: u64, ctx: &egui::Context, root: &Path) {
        if self.cleanup_notice(n).is_some_and(|notice| notice.switch)
            && let Some(branch) = self.local_retry().cloned()
        {
            self.confirm = None;
            self.start(
                ctx,
                Request::RetryLocal(
                    self.repo.clone(),
                    n,
                    branch,
                    root.to_owned(),
                    github::Retry::Switch,
                ),
            );
        }
    }

    fn delete_branch(&mut self, ctx: &egui::Context, root: &Path) {
        if self.confirm.take().is_some()
            && let Some(p) = self.current().filter(|p| p.status == PullStatus::Merged)
        {
            if let Some(branch) = self.local_retry() {
                self.start(
                    ctx,
                    Request::RetryLocal(
                        self.repo.clone(),
                        p.number,
                        branch.clone(),
                        root.to_owned(),
                        github::Retry::Local,
                    ),
                );
            } else if let Some(branch) = self.details.as_ref().and_then(|d| d.deletable.clone()) {
                self.start(
                    ctx,
                    Request::DeleteBranch(self.repo.clone(), p.number, self.cleanup(branch, root)),
                );
            }
        }
    }

    fn needs_changes(&self) -> bool {
        self.current().is_some()
            && self.request_awaiting_trust.is_none()
            && !self.loading_list()
            && !self.writing
            && self
                .changes()
                .is_none_or(|c| self.commit.is_some() && c.files.is_empty())
    }

    fn loading_changes(&self) -> bool {
        self.worker.is_some() && self.needs_changes()
    }

    fn cancel_changes(&mut self, generation: u64) {
        if generation == self.generation && self.loading_changes() {
            // Drop signals the fetch and disconnects even a reply already in flight.
            self.worker = None;
            self.phases = None;
            self.preview = preview::Preview::default();
            self.started = None;
            self.generation += 1;
            self.error = Some(Failure::Message(
                "Loading changed files was cancelled.".into(),
            ));
        }
    }

    fn retry_review(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.selected {
            // Resume in place so a restored file or browser target survives retry.
            let selection = self
                .commit
                .as_ref()
                .map_or(&CommitSelection::None, |(sel, _)| sel);
            self.start(ctx, self.review_request(i, selection));
        }
    }

    fn toggle_commits(&mut self, number: u64) {
        if !self.expanded.insert(number) {
            self.expanded.remove(&number);
        }
    }

    pub(super) fn set_filter(&mut self, query: String) {
        self.filter = query;
        self.list_revision = self.list_revision.wrapping_add(1);
    }

    fn open_pull(&mut self, i: usize, tab: PrTab, ctx: &egui::Context) {
        if i >= self.list.len() {
            return;
        }
        self.end_visit();
        self.reset_page();
        self.select_pull(i);
        self.anchor = None;
        self.tab = tab;
        self.start(ctx, self.details_request(i));
    }

    fn set_merge_rules(&mut self, rules: MergeRules) {
        if self.confirm.is_some() && self.details.as_ref().is_some_and(|d| d.rules.can_bypass) {
            self.confirm = Some(rules);
        }
    }

    fn cancel_confirmation(&mut self) {
        self.confirm = None;
        self.confirm_close = None;
    }

    pub(super) fn handle(&mut self, event: Event, ctx: &egui::Context, root: &Path) {
        if event == Event::Close {
            // A write can outlive its tab. Image permission cannot.
            self.end_image_access();
        }
        if self.write_blocks(&event) || self.blocked(&event) {
            return;
        }
        // Sidebar commands select the file before the shell creates the tab,
        // so they bypass the tab check in visit restoration.
        if matches!(event, Event::FileTab(_) | Event::Browse(_, true)) {
            self.viewer.get_mut().clear_document();
        }
        match event {
            Event::AllowImages => self.images.once = true,
            Event::TrustAuthor | Event::ReviewOnce => self.start_approved_request(ctx),
            Event::RetryRanges => self.start_ranges(ctx),
            Event::RetryReview => self.retry_review(ctx),
            Event::ReloadReview => self.refresh_after_review(ctx),
            Event::CancelChanges(generation) => self.cancel_changes(generation),
            Event::RetryTree => self.source_index = source_index::PrSourceIndexState::default(),
            Event::Browse(file, _) => self.browse(file),
            Event::Filter(query) => self.set_filter(query),
            Event::Refresh => self.refresh_list(ctx, root),
            Event::CancelRefresh => self.refresh = ListRefresh::default(),
            Event::Expand(n) => self.toggle_commits(n),
            Event::ReviewComment(view, _) => {
                self.viewer.get_mut().split = view.split;
                self.visit.pending = Some(*view);
                self.restore_file();
            }
            Event::Open(i) | Event::OpenTab(i) => self.open_pull(i, PrTab::Overview, ctx),
            Event::OpenReview(i, false)
                if self.selected == Some(i)
                    && self.details.is_some()
                    && self.request_awaiting_trust.is_none() =>
            {
                self.switch_view(PrTab::Review, ctx);
            }
            Event::OpenReview(i, _) => self.open_pull(i, PrTab::Review, ctx),
            Event::Commit(index, i, click) => {
                if let Some(selection) = self.pick(index, i, click) {
                    self.load_commit(index, selection.clone(), ctx);
                    self.select_commit_row(index, i, &selection);
                }
            }
            Event::Cursor(i) => self.cursor = i,
            Event::Anchor => self.anchor = self.anchor.is_none().then_some(self.cursor),
            Event::Predict(i) => {
                if self.file != Some(i) && self.changes().is_some_and(|c| i < c.files.len()) {
                    self.predicted = Some(i);
                    ctx.request_repaint();
                }
            }
            Event::File(i) | Event::FileTab(i) => self.select_file(i),
            Event::Step(key) => self.step(key),
            Event::Hunk { from, to } => {
                // A key queued before this paint may already have changed files.
                if self.hunk == from
                    && self
                        .changes()
                        .and_then(|c| c.hunks.get(to))
                        .is_some_and(|&(file, _)| self.file == Some(file))
                {
                    self.hunk = Some(to);
                }
            }
            Event::SelectPrTab(tab) => self.switch_view(tab, ctx),
            Event::Confirm => self.confirm = Some(MergeRules::Enforce),
            Event::SetMergeRules(rules) => self.set_merge_rules(rules),
            Event::ConfirmClose => self.confirm_close = self.number(),
            Event::Cancel => self.cancel_confirmation(),
            Event::CancelOperation => self.cancel_operation(),
            Event::DeleteBranch => self.delete_branch(ctx, root),
            Event::SwitchAndRetry(n) => self.switch_and_retry(n, ctx, root),
            Event::ChooseMethod(method) => {
                if let Some(n) = self.number() {
                    self.confirm = None;
                    self.choices.entry(n).or_default().method = Some(method);
                }
            }
            Event::AutoDelete(delete) => {
                if let Some(n) = self.number() {
                    self.confirm = None;
                    self.choices.entry(n).or_default().delete = Some(delete);
                }
            }
            Event::ChangeStatus(action) => self.change_status(ctx, action),
            Event::Merge => self.merge(ctx, root),
            Event::SendLine
            | Event::SubmitReview
            | Event::EditPending(..)
            | Event::EditInline(..)
            | Event::DeletePending(_)
            | Event::DeleteInline(_)
            | Event::ToggleThread(_) => self.send_review(ctx, &event),
            Event::Summary(text) => {
                if let Some(details) = &mut self.details {
                    details.review.summary = text;
                    details.review.edited = true;
                    details.review.error = None;
                }
            }
            Event::SetVerdict(choice) => {
                if let Some(details) = &mut self.details {
                    details.review.verdict = choice;
                    details.review.edited = true;
                    details.review.error = None;
                }
            }
            Event::SetAttribution(include) => {
                if let Some(details) = &mut self.details {
                    details.review.attribution = Some(include);
                }
            }
            Event::AllowRepoImages
            | Event::OpenStackPull { .. }
            | Event::LeaveReview
            | Event::Connect
            | Event::Back
            | Event::Settings => {}
            Event::Edit(body) => self.draft = body,
            Event::Comment => self.send_comment(ctx),
            Event::Close => self.close_review(),
        }
    }

    fn start_approved_request(&mut self, ctx: &egui::Context) {
        if let Some(request) = self.request_awaiting_trust.take() {
            self.one_time_access = !self.current().is_some_and(|p| p.trusted);
            self.start(ctx, request);
        }
    }

    fn send_comment(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.current()
            && !self.draft.trim().is_empty()
        {
            self.start_write(
                ctx,
                reviews::Kind::Discussion,
                Request::Comment(
                    self.repo.clone(),
                    p.number,
                    p.head_oid.clone(),
                    self.draft.clone(),
                ),
            );
        }
    }

    fn close_review(&mut self) {
        self.source_index = source_index::PrSourceIndexState::default();
        self.save_draft();
        self.worker = None;
        self.park_commit();
        self.park_details();
        self.selected = None;
        self.tab = PrTab::Overview;
        self.anchor = None;
        self.reset_page();
        self.details = None;
        self.pictures.stop();
    }
}

#[cfg(any(test, feature = "storybook"))]
impl State {
    #[cfg(feature = "storybook")]
    pub(super) fn missing_access() -> Self {
        Self {
            error: Some(Failure::Access("acme/reviewable".into())),
            ..Self::default()
        }
    }

    #[cfg(feature = "storybook")]
    pub(super) fn needs_access(&self) -> bool {
        matches!(self.error, Some(Failure::Access(_)))
    }

    #[cfg(feature = "storybook")]
    pub(super) fn preview(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::AllowImages | Event::AllowRepoImages => self.images.preview_allowed(),
            Event::RetryReview | Event::Refresh | Event::TrustAuthor | Event::ReviewOnce => {
                *self = Self::sample();
            }
            Event::Open(i) | Event::OpenTab(i) | Event::OpenReview(i, _) => {
                self.selected = Some(i);
                self.reset_page();
                self.tab = if matches!(event, Event::OpenReview(..)) {
                    PrTab::Review
                } else {
                    PrTab::Overview
                };
            }
            Event::SelectPrTab(tab) => {
                self.reset_page();
                self.tab = tab;
                self.anchor = None;
            }
            Event::Commit(index, i, click) => {
                let Some(selection) = self.pick(index, i, click) else {
                    return;
                };
                self.reset_page();
                self.select_commit_row(index, i, &selection);
                if !selection.is_active() {
                    return;
                }
                let Some(details) = Self::sample().details else {
                    return;
                };
                self.commit = Some((
                    selection,
                    Arc::into_inner(details.changes).unwrap_or_default(),
                ));
                self.select_file(0);
            }
            Event::ChangeStatus(action) => self.preview_status(ctx, action),
            Event::DeleteBranch
            | Event::SwitchAndRetry(_)
            | Event::Merge
            | Event::Comment
            | Event::SendLine
            | Event::EditPending(..)
            | Event::EditInline(..)
            | Event::DeletePending(_)
            | Event::DeleteInline(_)
            | Event::ToggleThread(_)
            | Event::SubmitReview => {
                self.confirm = None;
                self.error = Some(Failure::Message(
                    "Preview only. No changes were sent to GitHub.".into(),
                ));
            }
            other => self.handle(other, ctx, Path::new(".")),
        }
    }

    #[cfg(feature = "storybook")]
    pub(super) fn sending_sample() -> Self {
        let mut state = Self::sample();
        state.select_file(0);
        state.viewer.get_mut().preview_send();
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn bypass_sample() -> Self {
        let mut state = Self::stack_sample();
        let d = state.details.as_mut().expect("fixture details");
        d.reviews.clear();
        d.merge_state = "BLOCKED".into();
        d.rules = github::RuleStatus {
            can_bypass: true,
            review_required: true,
        };
        state.preview(Event::Confirm, &egui::Context::default());
        state
    }

    pub(super) fn merged_stack_sample() -> Self {
        let mut state = Self::merged_sample();
        let mut plan = Self::stack_sample().details.expect("fixture details").plan;
        plan.record_merge(248, &[247]);
        state.details.as_mut().expect("fixture details").plan = plan;
        state
    }

    pub(super) fn partial_stack_sample() -> Self {
        let mut state = Self::stack_sample();
        if let github::MergePlan::Stack { base, pulls, .. } =
            &mut state.details.as_mut().expect("fixture details").plan
        {
            pulls[0].status = PullStatus::Merged;
            state.list[0].base_branch.clone_from(base);
        }
        state
    }

    pub(super) fn stack_sample() -> Self {
        let mut state = Self::sample();
        let member = |number, title: &str| github::StackPull {
            number,
            title: title.into(),
            head: format!("head{number}"),
            status: PullStatus::Open,
        };
        state.list[0].base_branch = "nav-core".into();
        state.details.as_mut().expect("fixture details").plan = github::MergePlan::Stack {
            id: "fixture".into(),
            base: "main".into(),
            pulls: vec![
                member(247, "Track the active hunk"),
                member(248, &state.list[0].title),
            ],
            remaining: vec![member(249, "Document the shortcuts")],
        };
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn long_stack_sample() -> Self {
        let mut state = Self::stack_sample();
        if let github::MergePlan::Stack {
            pulls, remaining, ..
        } = &mut state.details.as_mut().expect("fixture details").plan
        {
            pulls.insert(
                0,
                github::StackPull {
                    number: 246,
                    head: "head246".into(),
                    status: PullStatus::Open,
                    title: "Index changes across split and unified diffs".into(),
                },
            );
            remaining.push(github::StackPull {
                number: 250,
                head: "head250".into(),
                status: PullStatus::Draft,
                title: "Remember keyboard preferences across workspaces".into(),
            });
        }
        state
    }

    pub(super) fn merging_sample() -> Self {
        let mut state = Self::sample();
        state.mock_merge(248);
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn merge_list_sample() -> Self {
        let mut state = Self::list_sample();
        state.mock_merge(160);
        state
    }

    pub(super) fn cleanup_sample() -> Self {
        let mut state = Self::merged_sample();
        state.defaults.local = true;
        state
            .details
            .as_mut()
            .expect("merged fixture has details")
            .deletable = None;
        state.apply_cleanup(Some(github::CleanupReport::CheckedOut(
            "Remote branch removed. Local branch diff-shortcuts is checked out here.".into(),
        )));
        state
    }

    pub(super) fn stacked_list_sample() -> Self {
        let mut state = Self::list_sample();
        for (index, position) in [(0, 3), (1, 2), (3, 1)] {
            state.list[index].stack = Some(StackEntry {
                number: 12,
                position,
                size: 3,
            });
        }
        state.list[7].stack = Some(StackEntry {
            number: 8,
            position: 2,
            size: 2,
        });
        state.group_stacks();
        state
    }

    pub(super) fn list_sample() -> Self {
        let mut state = Self::sample();
        state.repo = "LaunchPlatform/reviewable".into();
        state.selected = Some(1);
        state.list = [
            (
                160,
                "Let reviewers move deleted lines vertically in unified diffs",
                4,
                0,
            ),
            (
                159,
                "Edit GitHub review comments and mark edited comments",
                2,
                3,
            ),
            (158, "Show clickable review comments on the minimap", 1, 0),
            (157, "Make the minimap viewport easier to see at rest", 3, 0),
            (156, "Show list progress in the Zen navigation HUD", 2, 1),
            (155, "Show Rust types on hover and jump to definition", 5, 0),
            (
                153,
                "Document where local Git diverges from GitHub comment routing",
                1,
                0,
            ),
            (
                152,
                "Warm PR diffs and syntax colors on sustained row hover",
                3,
                0,
            ),
        ]
        .into_iter()
        .map(|(number, title, commit_total, pending_count)| Pull {
            number,
            title: title.into(),
            author: "fangpenlin".into(),
            head_branch: format!("feature/pr-{number}"),
            base_branch: "main".into(),
            commit_total,
            pending_count,
            status: if number == 152 {
                PullStatus::Draft
            } else {
                PullStatus::Open
            },
            commits: (0..commit_total)
                .map(|i| {
                    (
                        format!("{number:04x}{i:03x}"),
                        if i == 0 {
                            title.to_owned()
                        } else {
                            format!("Update test case {i}")
                        },
                    )
                })
                .collect(),
            ..Pull::default()
        })
        .collect();
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn approval_sample() -> Self {
        let mut state = Self::sample();
        state.tab = PrTab::Review;
        if let Some(d) = &mut state.details {
            d.review.verdict = reviews::Verdict::Approve;
            d.review.summary = "Looks good. Thanks for covering Shift+Tab in the tests.".into();
        }
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn own_review_sample() -> Self {
        let mut state = Self::sample();
        state.tab = PrTab::Review;
        if let Some(d) = &mut state.details {
            d.review.own_pr = true;
            d.review.summary = "I added a test for Shift+Tab and updated the shortcut list.".into();
        }
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn review_status_sample(tab: PrTab, reviewers: &[(&str, &str)]) -> Self {
        let mut state = Self::own_review_sample();
        state.tab = tab;
        state.list[0].author = "maya".into();
        if let Some(d) = &mut state.details {
            d.review.summary.clear();
            d.reviews = reviewers
                .iter()
                .map(|&(login, status)| (login.into(), status.into()))
                .collect();
            if reviewers
                .iter()
                .any(|&(_, status)| status == "CHANGES_REQUESTED")
            {
                d.merge_state = "BLOCKED".into();
            }
        }
        state
    }

    pub(super) fn review_sample() -> Self {
        let mut state = Self::sample();
        state.tab = PrTab::Review;
        state.list[0].pending_count = 2;
        if let Some(d) = &mut state.details {
            d.review.pending_review_id = Some("pending".into());
            let mut inline = Vec::new();
            for (path, line, label, body) in [
                (
                    "src/nav.rs",
                    2,
                    "src/nav.rs · L2",
                    "Should this also handle Shift+Tab?",
                ),
                (
                    "src/diff.rs",
                    3,
                    "src/diff.rs · L3 · Reply · edited",
                    "The new test covers this case.",
                ),
            ] {
                d.review.pending_comments.push(reviews::PendingComment {
                    id: path.into(),
                    path: path.into(),
                    label: label.into(),
                    body: body.into(),
                    outdated: false,
                });
                inline.push(serde_json::json!({
                    "id":path,"path":path,"line":line,"diffSide":"RIGHT",
                    "comments":{"nodes":[{"id":path,"state":"PENDING","body":body}]}
                }));
            }
            d.review.sample_permissions();
            d.load_comments(
                &serde_json::json!({"reviewThreads":{"nodes":inline}}),
                "acme/reviewable",
                &std::sync::atomic::AtomicBool::default(),
                &mut crate::shell::markdown::DiagramBudget::default(),
            );
        }
        state.install_threads();
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn closed_sample() -> Self {
        let mut state = Self::sample();
        state.list[0].status = PullStatus::Closed;
        state
    }
    #[cfg(feature = "storybook")]
    pub(super) fn status_workspace() -> Self {
        let mut state = Self::draft_sample();
        state.list.extend(Self::list_sample().list);
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn draft_sample() -> Self {
        let mut state = Self::sample();
        state.list[0].status = PullStatus::Draft;
        state
    }

    pub(super) fn merged_sample() -> Self {
        let mut state = Self::sample();
        let p = &mut state.list[0];
        p.status = PullStatus::Merged;
        if let Some(d) = &mut state.details {
            d.deletable = Some(github::Branch {
                repository_id: "fixture".into(),
                default: "master".into(),
                name: p.head_branch.clone(),
                head: p.head_oid.clone(),
            });
        }
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn loading_sample() -> Self {
        let mut state = Self::sample();
        state.details = None;
        state.worker = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        state.started = std::time::Instant::now().checked_sub(super::app::PROGRESS_SHOW_DELAY);
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn checks_sample() -> Self {
        let mut state = Self::sample();
        if let Some(d) = &mut state.details {
            d.checks[1].status = "IN_PROGRESS".into();
            d.checks[3].name = "Integration tests (Windows, stable)".into();
            d.checks[3].status = "FAILURE".into();
            d.checks[3].url = "https://ci.example.com/build/42".parse().ok();
            d.check_state = "FAILURE".into();
        }
        state
    }

    pub(super) fn sample() -> Self {
        Self::sample_with_patch("@@ -1,2 +1,3 @@\n-old\n+new\n context\n+next")
    }

    pub(super) fn long_branch_sample() -> Self {
        let mut state = Self::sample();
        state.list[0].head_branch =
            "feature/keyboard-shortcuts-for-navigating-between-changed-files-and-diff-hunks".into();
        state
    }

    pub(super) fn sample_with_patch(patch: &str) -> Self {
        let count = |prefix: char| {
            u32::try_from(
                patch
                    .lines()
                    .filter(|line| line.starts_with(prefix))
                    .count(),
            )
            .unwrap_or(u32::MAX)
        };
        let mut changes = Changes::default();
        for path in ["src/nav.rs", "src/diff.rs"] {
            changes.files.push(ChangedFile {
                hunk_count: 0,
                path: path.into(),
                status: "M".into(),
                old_path: None,
                stat: crate::git::FileStat::Lines {
                    added: count('+'),
                    removed: count('-'),
                },
            });
            changes.add_patch(patch);
        }
        let mut state = Self {
            repo: "acme/reviewable".into(),
            list: vec![Pull {
                number: 248,
                title: "Add keyboard shortcuts for diff navigation".into(),
                author: "Maya Chen".into(),
                trusted: true,
                base_branch: "main".into(),
                head_branch: "diff-shortcuts".into(),
                commits: vec![
                    ("f0f0abc".into(), "Bind navigation keys".into()),
                    ("2a042aa".into(), "Continue across files".into()),
                    ("807a981".into(), "Highlight the active hunk".into()),
                ],
                ..Pull::default()
            }],
            selected: Some(0),
            details: Some(Box::new(Details {
                plan: github::MergePlan::Single,
                methods: vec![MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase],
                source: Some(github::Branch {
                    repository_id: "fixture".into(),
                    default: "master".into(),
                    name: "diff-shortcuts".into(),
                    head: "807a981".into(),
                }),
                body: Markdown::parse(
                    "## Summary\nMove between changes without leaving the keyboard. The new shortcuts follow the same file order as the changed files pane.\n\n### What changed\n- Use `J` and `K` to move between hunks.\n- Continue into the next file at the last hunk.\n- Keep the active hunk visible in the minimap.\n\n### Testing\n- [x] Unit tests pass locally\n- [x] Checked unified and split diffs",
                ),
                created: Some(crate::shell::ReviewTime {
                    created: jiff::Timestamp::now() - std::time::Duration::from_secs(7200),
                    url: "https://github.com/acme/reviewable/pull/248".into(),
                }),
                comment_index: reviews::CommentIndex {
                    counts: [("src/nav.rs".into(), 2)].into(),
                    ..Default::default()
                },
                labels: vec!["enhancement".into(), "navigation".into()],
                mergeable: true,
                merge_state: "CLEAN".into(),
                checks: ["Unit tests", "Formatting", "Clippy", "Documentation"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| github::Check {
                        name: name.into(),
                        status: "SUCCESS".into(),
                        url: (i != 2).then(|| {
                            format!("https://github.com/acme/reviewable/actions/runs/1/job/{i}")
                                .parse()
                                .expect("fixture job URL")
                        }),
                    })
                    .collect(),
                reviews: vec![("Leo Park".into(), "APPROVED".into())],
                comments: vec![(
                    "Leo Park".into(),
                    Some(crate::shell::ReviewTime {
                        created: jiff::Timestamp::now() - std::time::Duration::from_secs(3600),
                        url: "https://github.com/acme/reviewable/pull/248#issuecomment-1".into(),
                    }),
                    Markdown::parse(
                        "The new highlight makes it much easier to follow the jump. Tested both directions across files.",
                    ),
                )],
                changes: Arc::new(changes),
                ..Details::default()
            })),
            ..Self::default()
        };
        if let Some(d) = &mut state.details {
            use lifecycle::Action;
            d.actions = vec![Action::Draft, Action::Ready, Action::Close, Action::Reopen];
            d.review.pull_id = "PR_248".into();
        }
        state
    }

    fn sample_identity(&self) -> crate::settings::PrAuthor {
        crate::settings::PrAuthor {
            platform: "github.com".into(),
            repository: self.repo.clone(),
            repository_id: "R_1".into(),
            handle: "maya".into(),
            account_id: "U_1".into(),
        }
    }

    pub(super) fn markdown_sample() -> Self {
        let mut s = Self::sample();
        s.list[0].identity = Some(s.sample_identity());
        if let Some(details) = &mut s.details {
            details.body = Markdown::parse(
                "| Keys | Action |\n| --- | --- |\n| J / K | Next or previous change |\n\n```mermaid\nflowchart LR\nA[Select file] --> B{Cached?}\nB -->|Yes| C[Show diff]\nB -->|No| D[Read blobs] --> C\n```\n\n![Screenshot](https://example.org/demo.png)\n\n",
            );
        }
        s
    }

    pub(super) fn pr_access_sample() -> Self {
        let mut s = Self::sample();
        s.list[0].identity = Some(s.sample_identity());
        s.list[0].author = "maya".into();
        s.list[0].trusted = false;
        s.details = None;
        s.handle(Event::Open(0), &egui::Context::default(), Path::new("."));
        s
    }

    #[cfg(feature = "storybook")]
    pub(super) fn offline_sample() -> Self {
        Self {
            error: Some(Failure::Network),
            ..Self::default()
        }
    }

    #[cfg(feature = "storybook")]
    pub(super) fn offline_refresh_sample() -> Self {
        let mut state = Self::stacked_list_sample();
        state.refresh.error = Some(Failure::Network);
        state
    }

    #[cfg(feature = "storybook")]
    pub(super) fn retrying_access_sample() -> Self {
        let mut state = Self::offline_refresh_sample();
        state.refresh.checking_access =
            std::time::Instant::now().checked_sub(super::app::PROGRESS_SHOW_DELAY);
        state
    }

    pub(super) fn signed_out() -> Self {
        Self {
            error: Some(Failure::SignIn),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Event, NavKey, PrTab, State};
    use std::path::Path;

    fn preview_app(target: &str) -> crate::ui::ReviewApp {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pending_preview_target = Some(target.into());
        app
    }

    #[test]
    fn preview_waits_for_the_list_then_opens_the_matching_review_once() {
        use crate::shell::InternalPage;
        use crate::ui::Cmd;

        let ctx = egui::Context::default();
        let mut app = preview_app("152");
        app.poll_background(&ctx);
        assert_eq!(app.internal_page(), None);

        let sample = State::list_sample();
        app.pulls.apply_response(
            &ctx,
            &[],
            Ok(super::Response::List(sample.repo, sample.list)),
        );
        app.poll_background(&ctx);
        assert_eq!(app.internal_page(), Some(InternalPage::PullRequest(152)));
        assert!(
            app.pulls.request_awaiting_trust.is_some(),
            "preview must respect author trust"
        );
        app.apply(Cmd::PullRequest(Event::Open(0)));
        app.poll_background(&ctx);
        assert_eq!(app.internal_page(), Some(InternalPage::PullRequest(160)));
    }

    #[test]
    fn preview_miss_on_an_empty_list_does_not_open_a_later_match() {
        let ctx = egui::Context::default();
        let mut app = preview_app("refs/heads/feature/pr-158");
        let sample = State::list_sample();
        for list in [vec![], sample.list] {
            app.pulls.apply_response(
                &ctx,
                &[],
                Ok(super::Response::List(sample.repo.clone(), list)),
            );
            app.poll_background(&ctx);
            assert_eq!(app.internal_page(), None);
        }
    }

    #[test]
    fn preview_matches_only_a_unique_exact_head_in_reviewable() {
        let mut state = State::list_sample();
        let branch = "team/a-long-branch-name-that-the-badge-shortens";
        state.list[2].head_branch = branch.into();
        let target = format!("refs/heads/{branch}");
        assert_eq!(state.preview_open(&target), Some(Event::Open(2)));
        assert_eq!(state.preview_open("refs/heads/team/a-long"), None);
        assert_eq!(state.preview_open("refs/heads/main"), None);
        state.list[0].head_branch = branch.into();
        assert_eq!(state.preview_open(&target), None);
        state.list[0].cross_repository = true;
        assert_eq!(state.preview_open(&target), Some(Event::Open(2)));
        assert_eq!(state.preview_open("160"), Some(Event::Open(0)));
        state.repo = "someone/reviewable".into();
        assert_eq!(state.preview_open("160"), None);
        assert_eq!(state.preview_open(&target), None);
    }

    #[test]
    fn cached_reviewers_do_not_evict_other_pr_authors() {
        let ctx = egui::Context::default();
        let mut pictures = super::Pictures::default();
        let texture = ctx.load_texture(
            "cached",
            egui::ColorImage::filled([2, 2], egui::Color32::RED),
            egui::TextureOptions::LINEAR,
        );
        let mut urls = super::HashMap::new();
        for id in 0..130 {
            let url = format!("https://avatars.githubusercontent.com/u/{id}");
            urls.insert(format!("reviewer{id}"), url.clone());
            pictures.textures.insert(url, texture.clone());
        }
        pictures.textures.insert("other".into(), texture);
        pictures.start(&ctx, "reviewer0", &urls);
        assert!(pictures.textures.contains_key("other"));
        assert!(pictures.worker.is_none());
    }

    #[test]
    fn pr_ranges_keep_the_older_base_in_both_directions() {
        use super::{CommitClick, CommitSelection};
        let ctx = egui::Context::default();
        for (a, b) in [(0, 2), (2, 0)] {
            let mut s = State::sample();
            s.handle(
                Event::Commit(0, a, CommitClick::Single),
                &ctx,
                Path::new("."),
            );
            let expected = CommitSelection::Pair {
                anchor_oid: s.list[0].commits[a].0.clone(),
                base_oid: "f0f0abc".into(),
                head_oid: "807a981".into(),
            };
            assert_eq!(
                s.pick(0, b, CommitClick::RangeCompare),
                Some(expected.clone())
            );
            assert_eq!(
                s.pick(0, b, CommitClick::ToggleCompare),
                Some(expected.clone())
            );
            s.handle(
                Event::Commit(0, b, CommitClick::RangeCompare),
                &ctx,
                Path::new("."),
            );
            assert_eq!(s.commit.as_ref().map(|(pick, _)| pick), Some(&expected));
            assert_eq!(
                s.pick(0, 2, CommitClick::ToggleCompare),
                Some(CommitSelection::One {
                    oid: "f0f0abc".into()
                })
            );
        }
    }

    #[test]
    fn returning_to_commit_rows_preserves_the_range_endpoint() {
        use super::{CommitClick, CommitSelection};
        let mut s = State::sample();
        let ctx = egui::Context::default();
        let mut act = |event| s.handle(event, &ctx, Path::new("."));
        act(Event::Commit(0, 1, CommitClick::Single));
        act(Event::SelectPrTab(PrTab::Commits));
        act(Event::Commit(0, 2, CommitClick::RangeCompare));
        assert!(
            matches!(&s.commit, Some((CommitSelection::Pair {base_oid, ..}, _)) if base_oid == "2a042aa")
        );
        s.handle(
            Event::Commit(0, 2, CommitClick::ToggleCompare),
            &ctx,
            Path::new("."),
        );
        assert_eq!(s.cursor, 1);
    }

    fn wheel_app() -> crate::ui::ReviewApp {
        use crate::ui::{ReviewApp, SidebarTab, fixtures};
        let mut app = ReviewApp::new(None);
        app.sidebar_tab = SidebarTab::Pulls;
        app.pulls = State::sample();
        let _ = app.repaint_ctx.set(egui::Context::default());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.nav_mode = crate::ui::NavMode::Zen;
        app
    }

    #[test]
    fn zen_pull_draft_tab_animates_the_composer_instead_of_the_diff_layout() {
        use crate::ui::{
            Cmd,
            nav::{TransitionKind, ViewStep},
        };
        let mut app = wheel_app();
        app.pulls.select_file(0);
        app.pulls.viewer.get_mut().open_zen_draft_for_test();
        app.frame_time = 1.;
        app.apply(Cmd::NavKey(NavKey::Tab));
        let map = app.pulls.map(egui::Rect::ZERO, 1., 1.05).unwrap();
        assert_eq!(map.view_stack.unwrap().current, "Ask AI");
        assert_eq!(
            map.transition.unwrap().kind,
            TransitionKind::ViewSwitch(ViewStep::Next)
        );
    }

    #[test]
    fn zen_pull_back_switches_lists_at_the_same_level() {
        use crate::ui::{
            Cmd,
            nav::{TransitionKind, ViewStep},
        };
        let mut app = wheel_app();
        app.pulls.tab = PrTab::Commits;
        app.frame_time = 1.;
        app.apply(Cmd::NavKey(NavKey::H));
        let map = app.pulls.map(egui::Rect::ZERO, 1., 1.05).unwrap();
        assert_eq!(
            map.transition.unwrap().kind,
            TransitionKind::ViewSwitch(ViewStep::Prev)
        );
    }

    #[test]
    fn zen_pull_commit_animation_waits_for_the_first_hunk() {
        use crate::ui::{Cmd, nav::TransitionKind};
        let mut app = wheel_app();
        app.pulls.tab = PrTab::Commits;
        app.frame_time = 1.;
        app.apply(Cmd::NavKey(NavKey::L));
        assert!(app.pulls.file.is_none());
        let ctx = app.repaint_ctx.get().unwrap();
        ctx.run_ui(
            egui::RawInput {
                time: Some(2.),
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        let changes = std::sync::Arc::into_inner(State::sample().details.unwrap().changes).unwrap();
        app.pulls
            .apply_response(ctx, &[], Ok(super::Response::Commit(changes)));
        let map = app.pulls.map(egui::Rect::ZERO, 1., 2.05).unwrap();
        assert_eq!(map.view_stack.unwrap().behind.len(), 2);
        assert_eq!(map.transition.unwrap().kind, TransitionKind::LevelIn);
    }

    #[test]
    fn zen_pull_motion_tracks_tabs_depth_and_line_modes() {
        use crate::ui::{
            Cmd,
            nav::{TransitionKind, ViewStep},
        };
        let mut app = wheel_app();
        let mut now = 1.;
        let mut press = |key, kind| {
            now += 1.;
            app.frame_time = now;
            app.apply(Cmd::NavKey(key));
            let map = app.pulls.map(egui::Rect::ZERO, 1., now + 0.06).unwrap();
            assert_eq!(map.transition.map(|tr| tr.kind), Some(kind), "{key:?}");
            assert_eq!(map.key_flash.map(|flash| flash.key), Some(key));
            let settled = app.pulls.map(egui::Rect::ZERO, 1., now + 0.6).unwrap();
            assert!(settled.transition.is_none() && settled.key_flash.is_none());
            map.view_stack.unwrap().current
        };
        let next = TransitionKind::ViewSwitch(ViewStep::Next);
        let prev = TransitionKind::ViewSwitch(ViewStep::Prev);
        assert_eq!(press(NavKey::Tab, next), "Commits");
        assert_eq!(press(NavKey::ShiftTab, prev), "PRs");
        let layout = press(NavKey::L, TransitionKind::LevelIn);
        assert_ne!(press(NavKey::Tab, next), layout);
        assert_eq!(press(NavKey::ShiftTab, prev), layout);
        press(NavKey::J, TransitionKind::SiblingNext);
        press(NavKey::K, TransitionKind::SiblingPrev);
        let lines = press(NavKey::L, TransitionKind::LevelIn);
        assert_eq!(lines, "Lines");
        assert_eq!(press(NavKey::Tab, next), "Free-form");
        assert_eq!(press(NavKey::Tab, next), lines);
        press(NavKey::H, TransitionKind::LevelOut);
        assert_eq!(press(NavKey::H, TransitionKind::LevelOut), "PRs");
    }

    #[test]
    fn zen_pull_wheel_only_rolls_when_the_previous_pr_remains_visible() {
        use crate::ui::Cmd;
        for (filter, status, rolls) in [
            ("", super::PullStatus::Open, true),
            ("#158", super::PullStatus::Open, false),
            ("", super::PullStatus::Merged, false),
        ] {
            let mut app = wheel_app();
            app.pulls = State::list_sample();
            app.pulls.list[1].status = status;
            app.pulls.list[2].trusted = true;
            app.pulls.set_filter(filter.into());
            app.frame_time = 1.;
            app.apply(Cmd::NavKey(NavKey::J));
            let map = app.pulls.map(egui::Rect::ZERO, 1., 1.04).unwrap();
            assert!(map.current.title.starts_with("#158 "));
            assert_eq!(map.transition.is_some(), rolls, "filter {filter}");
            if rolls {
                assert!(
                    map.siblings_above
                        .last()
                        .unwrap()
                        .title
                        .starts_with("#159 ")
                );
            }
        }
    }

    #[test]
    fn zen_pull_wheel_rolls_on_taps_and_tracks_repeats() {
        use crate::ui::Cmd;
        let mut app = wheel_app();
        app.pulls.tab = PrTab::Commits;
        let mut press = |key, now| {
            app.frame_time = now;
            app.apply(Cmd::NavKey(key));
            app.pulls.map(egui::Rect::ZERO, 1., now + 0.04).unwrap()
        };
        let first = press(NavKey::J, 1.);
        assert!(first.current.title.contains("Continue across files"));
        let motion = first.transition.expect("a tap starts the wheel");
        assert!((0.13..0.15).contains(&motion.progress));
        let repeat = press(NavKey::J, 1.1);
        assert!(repeat.current.title.contains("Highlight the active hunk"));
        assert!(repeat.transition.is_none());
        let back = press(NavKey::K, 2.);
        assert!(back.current.title.contains("Continue across files"));
        assert_ne!(back.transition.unwrap().kind, motion.kind);
        assert!(
            app.pulls
                .map(egui::Rect::ZERO, 1., 2.3)
                .unwrap()
                .transition
                .is_none()
        );
    }

    #[test]
    fn zen_pull_wheel_moves_across_files_and_stops_at_the_edge() {
        use crate::ui::Cmd;
        let mut app = wheel_app();
        app.pulls.select_file(0);
        for (now, index) in [(1., 1), (2., 2), (3., 3)] {
            app.frame_time = now;
            app.apply(Cmd::NavKey(NavKey::J));
            assert_eq!(app.pulls.hunk, Some(index));
            assert!(
                app.pulls
                    .map(egui::Rect::ZERO, 1., now)
                    .unwrap()
                    .transition
                    .is_some()
            );
        }
        app.frame_time = 4.;
        app.apply(Cmd::NavKey(NavKey::J));
        assert_eq!(app.pulls.hunk, Some(3));
        assert!(
            app.pulls
                .map(egui::Rect::ZERO, 1., 4.)
                .unwrap()
                .transition
                .is_none()
        );
    }

    #[test]
    fn zen_map_counts_hunks_across_files_only_with_an_active_hunk() {
        let mut s = State::sample();
        s.select_file(1);
        let map = s.map(egui::Rect::ZERO, 1., 0.).unwrap();
        assert_eq!(map.list_progress, Some(3.0 / 4.0));

        // A file without a navigable hunk has no position in the PR's hunk list.
        s.hunk = None;
        let map = s.map(egui::Rect::ZERO, 1., 0.).unwrap();
        assert_eq!(map.list_progress, None);
    }

    #[test]
    fn zen_map_places_previous_commit_immediately_above_current() {
        let mut s = State::sample();
        s.tab = super::PrTab::Commits;
        s.cursor = 2;
        let map = s.map(egui::Rect::ZERO, 1., 0.).unwrap();
        assert_eq!(map.list_progress, Some(1.0));
        assert!(
            map.siblings_above
                .last()
                .unwrap()
                .title
                .contains("Continue across files")
        );
    }

    #[test]
    fn joining_a_stack_on_details_refresh_moves_the_selection_with_the_pr() {
        let mut state = State::stacked_list_sample();
        state.selected = Some(4);
        let mut changed = state.current().unwrap().clone();
        assert_eq!(changed.number, 156);
        changed.stack = Some(super::StackEntry {
            number: 12,
            position: 2,
            size: 4,
        });
        let member = |number| super::github::StackPull {
            number,
            title: String::new(),
            head: String::new(),
            status: super::PullStatus::Open,
        };
        let mut details = State::sample().details.unwrap();
        details.plan = super::github::MergePlan::Stack {
            id: "fixture".into(),
            base: "main".into(),
            pulls: vec![member(157), member(156)],
            remaining: vec![member(159), member(160)],
        };
        state.install_details(&egui::Context::default(), changed, details);
        assert_eq!(state.number(), Some(156));
        assert_eq!(state.selected, Some(1));
        let members = state
            .list
            .iter()
            .filter_map(|p| {
                let entry = p.stack.filter(|entry| entry.number == 12)?;
                Some((p.number, entry.position, entry.size))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            members,
            [(157, 1, 4), (156, 2, 4), (159, 3, 4), (160, 4, 4)]
        );
    }

    #[test]
    fn pr_refresh_replaces_stale_metadata_and_invalidates_old_hunks() {
        let ctx = egui::Context::default();
        let mut state = State::sample();
        state.select_file(1);
        state.remember(5);
        let mut new = State::sample();
        let mut changed = new.list.remove(0);
        changed.title = "New title".into();
        changed.head_oid = "new head".into();
        let mut details = new.details.unwrap();
        details.comments.clear();
        state.install_details(&ctx, changed, details);
        assert_eq!(state.current().unwrap().title, "New title");
        assert_eq!(state.details.unwrap().comments.len(), 0);
        assert_eq!(state.hunk, None);
        assert!(state.visit.changed);
    }

    #[test]
    fn pr_zen_uses_the_real_keyboard_route_and_commit_range() {
        use crate::ui::{Cmd, NavMode, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::sample();
        app.nav_mode = NavMode::Zen;
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::PullRequest(248),
            crate::ui::tabs::TabTarget::Current,
        ));
        let chord = |app: &mut ReviewApp, key, modifiers| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.paint_ui(ui))
                .drop_without_applying_deltas();
        };
        let press = |app: &mut ReviewApp, key| chord(app, key, egui::Modifiers::NONE);
        press(&mut app, egui::Key::L);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(0), Some(0)));
        chord(&mut app, egui::Key::F, egui::Modifiers::CTRL);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(1), Some(2)));
        assert!(!app.pulls.viewer.borrow().search.find.is_open());
        chord(&mut app, egui::Key::B, egui::Modifiers::CTRL);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(0), Some(0)));
        press(&mut app, egui::Key::J);
        assert_eq!(app.pulls.hunk, Some(1));
        press(&mut app, egui::Key::J);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(1), Some(2)));
        press(&mut app, egui::Key::K);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(0), Some(1)));
        press(&mut app, egui::Key::H);
        press(&mut app, egui::Key::Tab);
        assert_eq!(app.pulls.tab, PrTab::Commits);
        assert!(app.pulls.expanded.contains(&248));
        assert_eq!(
            app.pulls
                .map(egui::Rect::EVERYTHING, 1., 0.)
                .unwrap()
                .view_stack
                .unwrap()
                .current,
            "Commits"
        );
        press(&mut app, egui::Key::Tab);
        assert_eq!(app.pulls.tab, PrTab::Review);
        press(&mut app, egui::Key::Tab);
        assert_eq!(app.pulls.tab, PrTab::Overview);
        press(&mut app, egui::Key::Tab);
        press(&mut app, egui::Key::V);
        press(&mut app, egui::Key::J);
        press(&mut app, egui::Key::L);
        assert!(
            matches!(app.pulls.commit,Some((super::CommitSelection::Pair{ref base_oid,ref head_oid,..},_)) if base_oid=="f0f0abc" && head_oid=="2a042aa")
        );
    }
    #[test]
    fn pr_author_grant_requires_the_same_platform_repository_and_account() {
        let mut s = State::pr_access_sample();
        let key = s.author_awaiting_trust().unwrap().clone();
        for wrong in [
            crate::settings::PrAuthor {
                platform: "gitlab.com".into(),
                ..key.clone()
            },
            crate::settings::PrAuthor {
                repository_id: "R_other".into(),
                ..key.clone()
            },
            crate::settings::PrAuthor {
                account_id: "U_other".into(),
                ..key.clone()
            },
            crate::settings::PrAuthor {
                handle: "other".into(),
                ..key
            },
        ] {
            s.sync_trust(&[wrong]);
            assert!(!s.list[0].trusted);
        }
        let mut app = crate::ui::ReviewApp::new(None);
        app.pulls = s;
        app.apply(crate::ui::Cmd::PullRequest(Event::TrustAuthor));
        assert!(app.pulls.list[0].trusted);
        let ctx = egui::Context::default();
        app.pulls.handle(Event::TrustAuthor, &ctx, Path::new("."));
        app.pulls.draft = "unsent".into();
        app.apply(crate::ui::Cmd::Settings(
            crate::ui::settings::SettingsEvent::RevokeAuthor(0),
        ));
        assert!(!app.pulls.list[0].trusted);
        assert!(app.pulls.worker.is_none());
        app.pulls.handle(Event::Open(0), &ctx, Path::new("."));
        assert_eq!(app.pulls.draft, "unsent");
        assert!(app.pulls.request_awaiting_trust.is_some());
    }

    #[test]
    fn pr_author_prompt_gates_commits_and_restored_pages_before_download() {
        let ctx = egui::Context::default();
        let root = Path::new(".");
        let mut s = State::pr_access_sample();
        assert!(s.worker.is_none() && s.request_awaiting_trust.is_some());
        s.handle(Event::Commit(0, 1, super::CommitClick::Single), &ctx, root);
        assert!(s.worker.is_none() && s.changes().is_none());
        let visit = s.snapshot().unwrap();
        s.remember(2);
        s.handle(Event::ReviewOnce, &ctx, root);
        assert!(s.worker.is_some() && s.request_awaiting_trust.is_none());
        s.handle(Event::OpenTab(0), &ctx, root);
        assert!(s.worker.is_none() && s.request_awaiting_trust.is_some());
        s.handle(Event::Close, &ctx, root);
        s.restore(2, 248, &visit, &ctx, root);
        assert!(s.worker.is_none() && s.request_awaiting_trust.is_some());
        assert!(s.zen(NavKey::L).is_none());
        assert_eq!(s.zen(NavKey::Escape), Some(Event::Back));
    }

    #[test]
    fn pr_default_sidebar() {
        assert_eq!(
            crate::ui::ReviewApp::new(None).sidebar_tab,
            crate::ui::SidebarTab::Pulls
        );
    }

    #[test]
    fn pr_zen_tab_cycles_modes() {
        let state = State::sample();
        assert_eq!(
            state.zen(NavKey::Tab),
            Some(Event::SelectPrTab(PrTab::Commits))
        );
    }

    #[test]
    fn pr_reopen_keeps_cached_details_during_refresh() {
        let mut state = State::sample();
        let ctx = egui::Context::default();
        let root = Path::new(".");
        state.handle(Event::Close, &ctx, root);
        state.handle(Event::Open(0), &ctx, root);
        assert_eq!(state.details.as_ref().map(|d| d.comments.len()), Some(1));
        assert!(state.worker.is_some());
    }
    #[test]
    fn restored_file_keeps_its_address_during_one_time_approval() {
        let mut s = State::sample();
        s.select_file(1);
        let view = s.snapshot().unwrap();
        let ctx = egui::Context::default();
        let root = Path::new(".");
        let mut pending = State::pr_access_sample();
        pending.restore(8, 248, &view, &ctx, root);
        pending.handle(Event::ReviewOnce, &ctx, root);
        assert_eq!(pending.snapshot().unwrap().path, "src/diff.rs");
        pending.worker = None;
        pending.details = State::sample().details;
        pending.restore_file();
        assert_eq!(pending.snapshot().unwrap().address, view.address);
    }

    #[test]
    fn pr_file_visits_have_distinct_addresses_and_real_history() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::sample();
        app.pulls.generation = 1;
        app.apply(Cmd::PullRequest(Event::Open(0)));
        app.pulls.worker = None;
        app.apply(Cmd::PullRequest(Event::File(0)));
        let first = app.tabs.active().view.clone();
        // History inside a one-time review keeps the approval until we leave it.
        app.pulls.list[0].trusted = false;
        app.pulls.one_time_access = true;
        assert_eq!(first.path, "src/nav.rs");
        assert!(first.address.contains("/pull/248/files/src/nav.rs"));
        assert_eq!(crate::shell::tab_label(&first), "#248 · nav.rs diff");
        app.apply(Cmd::PullRequest(Event::File(1)));
        assert_ne!(app.tabs.active().view.address, first.address);
        for (cmd, file) in [
            (Cmd::Back, Some(0)),
            (Cmd::Back, None),
            (Cmd::Forward, Some(0)),
            (Cmd::Forward, Some(1)),
        ] {
            app.apply(cmd);
            app.poll_background(&ctx);
            app.pulls.worker = None;
            assert_eq!(app.pulls.file, file);
            assert!(app.pulls.request_awaiting_trust.is_none());
        }
    }

    #[test]
    fn empty_patch_keeps_both_tools_available() {
        use crate::ui::tool_dock::{DockTool, ToolDockState};
        let mut state = State::sample_with_patch("");
        state.file = Some(0);
        assert!(state.has_review_source());
        let ctx = egui::Context::default();
        let mut layout = ToolDockState {
            top: Some(DockTool::Ai),
            ..Default::default()
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            state.show_tool_dock(ui, &mut layout);
        });
        output.textures_delta.clear();
        for title in ["Inspection", "Chat 1"] {
            assert!(
                output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == title)
                }),
                "missing {title} on empty patch"
            );
        }
    }

    #[test]
    fn pr_file_shows_tool_dock_mode() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::sample();
        app.pulls.generation = 1;
        app.apply(Cmd::PullRequest(Event::File(1)));
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                ..Default::default()
            },
            |ui| app.paint_ui(ui),
        )
        .textures_delta
        .clear();
        assert!(app.dock_boundary_x.is_some());
    }

    #[test]
    fn two_tabs_for_one_pull_restore_independent_files_and_hunks() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(ctx.clone());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "local",
        ));
        app.pulls = State::sample();
        app.pulls.generation = 1;
        app.apply(Cmd::PullRequest(Event::File(1)));
        app.apply(Cmd::PullRequest(Event::Step(NavKey::J)));
        assert_eq!(app.pulls.hunk, Some(3));
        app.apply(Cmd::PullRequest(Event::OpenTab(0)));
        // Supply the same remote response without making a GitHub request.
        app.pulls.worker = None;
        app.pulls.details = State::sample().details;
        app.apply(Cmd::PullRequest(Event::File(0)));
        app.select_tab(0);
        app.poll_background(&ctx);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(1), Some(3)));
        // Restoring a cached tab starts a second refresh. The offline fixture
        // has no account, so discard its sign-out reply before the next poll.
        app.pulls.worker = None;
        app.select_tab(1);
        app.poll_background(&ctx);
        assert_eq!((app.pulls.file, app.pulls.hunk), (Some(0), Some(0)));
    }

    #[test]
    fn switching_pull_tabs_preserves_each_unsent_comment() {
        let mut state = State::sample();
        state.list.push(super::Pull {
            number: 249,
            trusted: true,
            ..super::Pull::default()
        });
        let ctx = egui::Context::default();
        let root = Path::new(".");
        state.handle(Event::Edit("First draft".into()), &ctx, root);
        state.handle(Event::OpenTab(1), &ctx, root);
        assert_eq!(state.draft, "");
        state.handle(Event::Edit("Second draft".into()), &ctx, root);
        state.restore(
            1,
            248,
            &crate::shell::InternalPage::PullRequest(248).snapshot(),
            &ctx,
            root,
        );
        assert_eq!(state.draft, "First draft");
        state.restore(
            2,
            249,
            &crate::shell::InternalPage::PullRequest(249).snapshot(),
            &ctx,
            root,
        );
        assert_eq!(state.draft, "Second draft");
    }

    #[test]
    fn steps_over_file_boundaries_and_stops_at_edges() {
        let mut state = State::sample();
        assert_eq!(state.zen(NavKey::L), Some(Event::Step(NavKey::J)));
        for expected in [0, 0, 1, 1, 1] {
            state.step(NavKey::J);
            assert_eq!(state.file, Some(expected));
        }
        for expected in [1, 0, 0, 0] {
            state.step(NavKey::K);
            assert_eq!(state.file, Some(expected));
        }
        assert_eq!(state.hunk, Some(0));
        assert_eq!(
            state.zen(NavKey::H),
            Some(Event::SelectPrTab(PrTab::Overview))
        );
    }

    #[test]
    fn completed_deletion_clears_retry_even_if_catalog_refresh_failed() {
        let mut state = State::merged_sample();
        state.defaults.local = true;
        state.details.as_mut().unwrap().deletable = None;
        state.apply_cleanup(Some(super::github::CleanupReport::Warning("locked".into())));
        assert!(state.local_retry().is_some());
        state.apply_cleanup(None);
        assert!(state.local_retry().is_none());
    }

    #[test]
    fn cancelling_merge_from_another_tab_preserves_its_file_destination() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let mut app = ReviewApp::new(None);
        let _ = app.repaint_ctx.set(egui::Context::default());
        app.session = Some(fixtures::file_session(
            ".".into(),
            crate::symbols::SymbolIndex::default(),
            "local.rs",
            "",
        ));
        let mut file = State::sample();
        file.select_file(1);
        app.tabs.active_mut().view = file.snapshot().unwrap();
        // Cancellation must leave the active tab’s file destination intact.
        app.pulls = State::merging_sample();
        app.apply(Cmd::PullRequest(Event::CancelOperation));
        assert!(app.pulls.current_operation().is_none());
        assert_eq!(app.tabs.active().view.path, "src/diff.rs");
    }

    #[test]
    fn opening_another_pull_during_merge_preserves_the_destination() {
        let mut state = State::merging_sample();
        state.list.push(super::Pull {
            number: 249,
            status: super::PullStatus::Open,
            ..Default::default()
        });
        state.handle(Event::Open(1), &egui::Context::default(), Path::new("."));
        assert_eq!(state.number(), Some(249));
        assert!(
            state.request_awaiting_trust.is_some(),
            "new author needs approval"
        );
    }

    #[test]
    fn cancel_before_submission_keeps_review_and_drops_worker() {
        let mut state = State::sample();
        let ctx = egui::Context::default();
        let root = Path::new(".");
        state.draft = "Keep this".into();
        state.handle(Event::Confirm, &ctx, root);
        state.handle(Event::Merge, &ctx, root);
        let gate = state.current_operation().unwrap().gate.clone();
        assert!(state.current_operation().unwrap().worker.is_some());
        state.handle(Event::CancelOperation, &ctx, root);
        assert!(!gate.claim(), "worker cannot submit after cancellation");
        assert!(!state.writing && state.confirm.is_none());
        assert!(state.worker.is_none() && state.current_operation().is_none());
        assert_eq!(state.draft, "Keep this");
        assert_eq!(state.number(), Some(248));
        assert_eq!(state.current().unwrap().status, super::PullStatus::Open);
        assert!(state.details.is_some());
    }

    #[test]
    fn successful_merge_preserves_review_and_blocks_unconfirmed_deletion() {
        let mut state = State::merging_sample();
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let (tx, rx) = std::sync::mpsc::channel();
        state.operations[0].worker = Some(crate::ui::worker::Worker::fixture(
            std::sync::Arc::default(),
            rx,
        ));
        assert!(state.current_operation().unwrap().gate.claim());
        state.handle(Event::CancelOperation, &ctx, root);
        assert!(
            state.current_operation().is_some(),
            "late cancellation must keep the result channel"
        );
        assert!(tx.send(Ok(super::Response::Merged(None))).is_ok());
        state.poll(&ctx, &[]);
        assert!(!state.writing && state.current_operation().is_none());
        assert_eq!(state.number(), Some(248));
        assert_eq!(state.current().unwrap().status, super::PullStatus::Merged);
        assert!(state.details.is_some());
        let mut merged = super::State::merged_sample();
        merged.handle(Event::DeleteBranch, &ctx, root);
        assert!(!merged.writing);
        merged.handle(Event::Confirm, &ctx, root);
        merged.handle(Event::Merge, &ctx, root);
        assert!(!merged.writing);
        merged.handle(Event::Confirm, &ctx, root);
        merged.handle(Event::DeleteBranch, &ctx, root);
        assert!(merged.writing);
    }

    #[test]
    fn expand_does_not_open_a_different_page_or_merge_without_confirmation() {
        let mut state = State::sample();
        let ctx = egui::Context::default();
        let root = Path::new(".");
        assert!(state.expanded.is_empty());
        state.handle(Event::Expand(248), &ctx, root);
        assert!(state.expanded.contains(&248));
        state.handle(Event::Merge, &ctx, root);
        assert!(state.current_operation().is_none());
        state.handle(Event::Confirm, &ctx, root);
        state.handle(Event::SelectPrTab(PrTab::Commits), &ctx, root);
        assert!(state.confirm.is_none());
        assert_eq!(state.selected, Some(0));
        assert_eq!(State::signed_out().zen(NavKey::Enter), Some(Event::Connect));
    }

    #[test]
    fn closing_drops_pending_result_and_cancels_worker() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        let mut state = State::sample();
        let flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        state.worker = Some(super::Worker::fixture(Arc::clone(&flag), rx));
        state.handle(Event::Close, &egui::Context::default(), Path::new("."));
        assert!(flag.load(Ordering::Relaxed));
        assert!(tx.send(Ok(super::Response::Merged(None))).is_err());
        assert!(!state.visible());
    }

    #[test]
    fn zen_search_follows_pr_numbers_and_converts_file_local_hunk_indices() {
        use crate::ui::command_panel::{ZenList, ZenTarget};
        let mut state = State::sample();
        assert_eq!(state.zen_list(), Some(ZenList::Pulls));
        state.tab = PrTab::Review;
        assert_eq!(state.zen_list(), Some(ZenList::Pulls));
        state.tab = PrTab::Overview;
        let ZenTarget::Pull(number) = state.zen_rows()[0].target else {
            panic!()
        };
        let mut other = state.list[0].clone();
        other.number = 321;
        state.list.insert(0, other);
        state.selected = Some(1);
        assert_eq!(state.zen_open(number), Some(Event::Open(1)));
        state.filter = "#321".into();
        assert_eq!(state.zen_open(number), None);
        state.select_file(1);
        let id = state.review_document().unwrap().id();
        assert_eq!(
            state.zen_hunk(id, 1),
            Some(Event::Hunk {
                from: Some(2),
                to: 3
            })
        );
        state.select_file(0);
        assert_eq!(state.zen_hunk(id, 1), None);
    }

    #[test]
    fn zen_hunk_actions_allow_j_then_c_while_the_previous_comment_is_sending() {
        use crate::shell::{ComposerMode, Delivery};
        use crate::ui::{Cmd, NavMode, tabs::TabTarget};
        let mut app = wheel_app();
        let ctx = app.repaint_ctx.get().unwrap().clone();
        crate::ui::kit::install_fonts(&ctx);
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::PullRequest(248),
            TabTarget::Current,
        ));
        app.pulls.set_zen(NavMode::Zen);
        app.apply(Cmd::NavKey(NavKey::L));
        let frame = |app: &mut crate::ui::ReviewApp| {
            ctx.run_ui(egui::RawInput::default(), |ui| app.paint_ui(ui))
                .drop_without_applying_deltas();
        };
        frame(&mut app);
        app.apply(Cmd::NavKey(NavKey::Comment));
        frame(&mut app);
        let viewer = app.pulls.viewer.get_mut();
        let first = viewer.draft_for_path("src/nav.rs").unwrap();
        assert_eq!(first.mode, ComposerMode::ReviewComment);
        assert_eq!(first.start_line, 1);
        let editor = first.editor;
        viewer.delivery(editor, Some(Delivery::Sending));
        app.apply(Cmd::NavKey(NavKey::J));
        assert_eq!(app.pulls.hunk, Some(1));
        app.apply(Cmd::NavKey(NavKey::Comment));
        frame(&mut app);
        let viewer = app.pulls.viewer.get_mut();
        viewer.delivery(editor, None);
        let second = viewer.draft_for_path("src/nav.rs").unwrap();
        assert_eq!((second.start_line, second.end_line), (3, 3));
        assert_ne!(second.editor, editor);
    }

    #[test]
    fn zen_after_comment_navigates_from_the_selection_head_while_sending() {
        check_sending_range(&[]);
    }

    #[test]
    fn zen_free_form_sending_keeps_the_column_and_allows_a_second_comment() {
        check_sending_range(&[NavKey::Tab]);
    }

    fn check_sending_range(switch: &[NavKey]) {
        use crate::ui::{Cmd, NavMode, tabs::TabTarget};
        let free = !switch.is_empty();
        let mut app = wheel_app();
        let ctx = app.repaint_ctx.get().unwrap().clone();
        crate::ui::kit::install_fonts(&ctx);
        app.apply(Cmd::OpenPage(
            crate::shell::InternalPage::PullRequest(248),
            TabTarget::Current,
        ));
        app.pulls.set_zen(NavMode::Zen);
        let frame = |app: &mut crate::ui::ReviewApp, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| app.paint_ui(ui),
            );
            out.textures_delta.clear();
            out.shapes.iter().filter(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == "Pending feedback")
            }).count()
        };
        app.apply(Cmd::NavKey(NavKey::L));
        frame(&mut app, vec![]);
        for key in [NavKey::L, NavKey::J]
            .into_iter()
            .chain(switch.iter().copied())
            .chain([NavKey::V, NavKey::K, NavKey::L, NavKey::Comment])
        {
            app.apply(Cmd::NavKey(key));
        }
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("Pending feedback".into())]);
        let viewer = app.pulls.viewer.get_mut();
        let draft = viewer.draft_for_path("src/nav.rs").unwrap();
        assert_eq!((draft.start_line, draft.end_line), (1, 2));
        let editor = draft.editor;
        if free {
            assert_eq!(draft.excerpt.unwrap().start, 1);
            assert_eq!(viewer.nav.cursor().unwrap().block("abc"), Some(1..2));
        }
        viewer.delivery(editor, Some(crate::shell::Delivery::Sending));
        assert_eq!(viewer.nav.line_cursor(), 1);
        assert_eq!(frame(&mut app, vec![]), 1, "sending");
        app.apply(Cmd::NavKey(NavKey::J));
        let viewer = app.pulls.viewer.get_mut();
        assert_eq!(viewer.nav.line_cursor(), 2);
        assert_eq!(viewer.nav.level(), crate::ui::nav::NavLevel::Line);
        assert_eq!(viewer.nav.visual_line_range(), None);
        assert_eq!(viewer.nav.free_form(), free);
        assert_eq!(frame(&mut app, vec![]), 1, "after moving");
        app.apply(Cmd::NavKey(NavKey::Comment));
        assert_eq!(frame(&mut app, vec![]), 1, "while composing again");
        let viewer = app.pulls.viewer.get_mut();
        viewer.delivery(editor, None);
        let next = viewer.draft_for_path("src/nav.rs").unwrap();
        assert_ne!(next.editor, editor);
        assert_eq!((next.start_line, next.end_line), (2, 2));
        assert_eq!(frame(&mut app, vec![]), 0, "after confirmation");
    }

    #[test]
    fn zen_after_idle_does_not_show_hunks_at_line_level() {
        let mut state = State::sample();
        state.select_file(0);
        state.zen_at(Some(NavKey::L), 1.);
        let map = state.map(egui::Rect::ZERO, 1., 30.).unwrap();
        assert!(map.current.title.ends_with(":1"), "{}", map.current.title);
    }

    #[test]
    fn zen_line_actions_keep_the_selected_pull_range() {
        let mut state = State::sample();
        state.select_file(0);
        for key in [NavKey::L, NavKey::V, NavKey::J, NavKey::L, NavKey::Ask] {
            state.zen(key);
        }
        let viewer = state.viewer.borrow();
        assert_eq!(viewer.nav.visual_line_range(), Some((1, 2)));
        assert_eq!(
            viewer.compose_selection.map(|(mode, _)| mode),
            Some(crate::shell::ComposerMode::AskAi)
        );
    }

    #[test]
    fn zen_hunk_actions_compose_on_the_selected_pull_hunk() {
        let mut state = State::sample();
        state.select_file(0);
        state.hunk = Some(1);
        state.zen(NavKey::Ask);
        let viewer = state.viewer.borrow();
        assert_eq!(viewer.nav.visual_line_range(), Some((3, 3)));
        assert_eq!(
            viewer.compose_selection.map(|(mode, _)| mode),
            Some(crate::shell::ComposerMode::AskAi)
        );
    }

    #[test]
    fn free_form_pr_motion_skips_missing_lines_in_both_directions() {
        let mut state = State::sample();
        let changes = std::sync::Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
        changes.patches[0] = crate::ui::SourceDocument::diff(
            "src/nav.rs".into(),
            crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+first\n@@ -35 +35 @@\n-last\n+next"),
            crate::ui::DiffOrigin::GitHub,
        );
        state.select_file(0);
        for key in [NavKey::L, NavKey::Tab, NavKey::L, NavKey::J] {
            state.zen(key);
        }
        assert_eq!(state.viewer.borrow().nav.line_cursor(), 35);
        state.zen(NavKey::K);
        state.zen(NavKey::Ask);
        let viewer = state.viewer.borrow();
        assert_eq!(viewer.nav.line_cursor(), 1);
        assert_eq!(
            viewer.compose_selection.unwrap().1,
            Some(crate::shell::Excerpt { start: 1, end: 2 })
        );
    }

    #[test]
    fn zen_diff_pages_and_drills_into_lines_on_a_pull() {
        use crate::ui::nav::NavLevel;
        let mut state = State::sample();
        state.select_file(0);
        assert_eq!(
            state.zen(NavKey::PageDown),
            Some(Event::Hunk {
                from: Some(0),
                to: 1
            })
        );
        state.zen(NavKey::L);
        assert_eq!(state.diff_controls().unwrap().level, NavLevel::Line);
        state.zen(NavKey::V);
        state.zen(NavKey::J);
        assert_eq!(state.viewer.borrow().nav.visual_line_range(), Some((1, 2)));
        state.zen(NavKey::H);
        assert_eq!(state.diff_controls().unwrap().level, NavLevel::Hunk);
        assert_eq!(state.zen(NavKey::PrevFile), None);
        assert_eq!(state.zen(NavKey::NextFile), Some(Event::File(1)));
        state.select_file(1);
        assert_eq!(state.zen(NavKey::NextFile), None);
    }
}
