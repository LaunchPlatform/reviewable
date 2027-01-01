//! Three-pane review shell: changes, diff, and a local explanation.
//!
//! Drawing lives in the submodules. Shared state stays here.

mod about;
mod ai;
mod app;
mod appearance;
mod branch_mark;
mod branch_picker;
mod call_path;
mod inspection;
mod tool_dock;
pub use ai::{ChatAndNoteStore, shutdown_cli_providers};
mod cli_install;
mod command_panel;
mod commit_graph;
mod commits;
mod copy_menu;
mod drop_overlay;
mod file_icons;
pub mod find;
#[cfg(any(test, feature = "storybook"))]
mod fixtures;
mod folder_picker;
mod github;
mod hover_toolbar;
mod inline_annotations;
pub mod kit;
mod mermaid;
mod minimap;
mod nav;
mod page_icon;
mod progress;
mod project_menu;
mod project_search;
mod pulls;
mod references;
mod settings;
mod shortcut;
mod sidebar;
mod sticky_scope;
#[cfg(feature = "storybook")]
pub mod stories;
mod tab_bar;
mod tabs;
mod text_view;
mod trust;
mod type_hover;
mod viewer;
mod worker;

use crate::diff::ParsedDiff;
use crate::git::ChangedFile;
use crate::highlight::Highlighted;
use crate::symbols::NameRole;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;
use crate::worktree::TreeNode;
use sidebar::SidebarTab;
use std::path::PathBuf;
use std::sync::mpsc;

/// Ease a definition into view. egui's scroll animation uses this fixed duration.
const JUMP_SECS: f32 = 0.25;

/// Top-level desktop review application implementing [`eframe::App`].
pub struct ReviewApp {
    preview: Option<String>,
    path_input: String,
    session: Option<RepositorySession>,
    error: Option<String>,
    pulls: pulls::State,
    sidebar_tab: SidebarTab,
    diff_mode: DiffMode,
    tool_dock: tool_dock::ToolDockState,
    jump: Option<JumpMotion>,
    picker: Option<PickerState>,
    picker_wait: Option<PickerWait>,
    picker_generation: u64,
    about: AboutState,
    github: app::github::Connection,
    cli: CliState,
    cli_wait: Option<CliWait>,
    cli_generation: u64,
    git_wait: Option<GitWait>,
    git_generation: u64,
    /// Last fetch or pull sentence, shown in the status bar.
    git_status: Option<String>,
    cli_added_path_dir: Option<PathBuf>,
    hover: Option<Hover>,
    code: CodeState,
    index_wait: Option<IndexWait>,
    highlight_wait: Option<HighlightWait>,
    scope_wait: Option<ScopeWait>,
    index_generation: u64,
    analysis_generation: u64,
    highlight_generation: u64,
    scope_generation: u64,
    /// Column palette for this frame. Dark until the first paint, so a minimap
    /// built from a test stays on the dark colors.
    column_shade: appearance::Shade,
    preferences: app::Preferences,
    #[cfg(test)]
    zen_map_frames: u32,
    pending_edit: Option<(project_menu::Edit, project_menu::Editor)>,
    sidebar_hidden: bool,
    console_open: bool,
    sidebar_width: f32,
    sidebar_upper_height_share: f32,
    tool_dock_width: f32,
    before_pane_width_share: f32,
    /// Instant scroll kept until the painted rows match `diff_mode`.
    deferred_layout_scroll: Option<ScrollRequest>,
    split_path: String,

    left_handle_x: f32,
    dock_boundary_x: Option<f32>,
    /// Character columns of a call expression the next jump should select.
    jump_span: Option<(usize, usize)>,
    /// Edge cycle for the current-commit graph.
    edge_cursor: Option<EdgeCursor>,
    /// Edge cycle for the graph from before the commit.
    before_edge: Option<EdgeCursor>,
    tabs: crate::shell::TabStrip,
    tab_sync: Option<TabSyncCache>,
    #[cfg(test)]
    tab_sync_recomputes: u64,
    /// Selection for each tab, in the same order as `tabs`.
    selections: Vec<Option<CodeSelection>>,
    restoring: bool,
    hunk_at: u32,
    hunk_index: Option<usize>,
    local_inline_drafts: app::LocalInlineDrafts,
    #[cfg(test)]
    comments: Vec<crate::shell::ReviewComment>,
    draft: Option<crate::shell::InlineDraft>,
    inline_draft_flags: InlineDraftFlags,
    gutter: Option<GutterDrag>,
    /// Unified gutter mark whose floating frame is open. One at a time.
    open_deletion: Option<usize>,
    /// Screen rect of that frame after the last paint, so a click outside can close it.
    deletion_popup: Option<egui::Rect>,
    /// Name of a graph block hovered on the previous frame.
    occurrence: Option<String>,
    inline_editor_id: Option<egui::Id>,
    search: app::find_bar::DocumentFind,
    command_panel: command_panel::CommandPanelState,
    ranking: app::command_panel::Ranking,
    project_search: ProjectSearchState,
    analysis_wait: Option<AnalysisWait>,
    analysis_note: String,
    /// Symbols kept marked after the pointer leaves. Cleared when another repository opens.
    pins: Vec<SymbolPin>,
    /// Cached classification for OS-dragged items currently hovering over the window.
    hover_drop: Option<HoverDropCache>,
    hover_probe: Option<HoverProbeWait>,
    hover_probe_generation: u64,
    open_wait: Option<OpenWait>,
    open_generation: u64,
    view_wait: Option<ViewWait>,
    view_generation: u64,
    /// This field holds a start time and a branch, commit, or file.
    /// A second `J` or `K` sets the start time to 120 ms after that key.
    /// When that time comes, the program loads the branch, commit, or file.
    /// The first press loads it immediately and does not write this field.
    deferred_nav: Option<(std::time::Instant, app::DeferredNavLoad)>,
    pending_tabs_rollback: Option<TabsRollback>,
    trust_worker: Option<TrustPersistWorker>,
    trust_generation: u64,
    trust_pending: Option<u64>,
    /// A background open can read an old grant while a revocation is still
    /// queued or after persistence failed. Only cache restrictions here.
    trust_restrictions: std::collections::HashMap<PathBuf, crate::analysis::TrustChoice>,
    #[cfg(test)]
    trust_dir_override: Option<PathBuf>,
    progress_show_delay: std::time::Duration,
    branch_stats_wait: Option<BranchStatsWait>,
    branch_stats_generation: u64,
    repaint_ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    nav_mode: NavMode,
    pan_keys: text_view::PanKeys,
    fullscreen: Fullscreen,
    /// Soft wrap for source lines wider than the code pane.
    line_wrap: text_view::LineWrap,
    os_fullscreen: OsFullscreenSync,
    nav: nav::NavState,
    /// Brief local notice shown on the floating navigation map (e.g., stubbed LLM skills).
    nav_notice: Option<(String, f64)>,
    /// Brief highlight-and-fade pulse on a line after switching views or revealing a scope.
    nav_line_pulse: Option<NavLinePulse>,
    /// Arrival flash for the current-line border. It eases to a quieter outline.
    line_border_fade: Option<LineBorderFade>,
    /// egui frame timestamp captured at the start of `ui()`.
    frame_time: f64,
}

struct PickerState {
    input: folder_picker::Input,
    browse: Option<app::FolderBrowse>,
    pending_label: String,
}

enum PickerUpdate {
    Progress(String),
    Done(app::FolderBrowse),
    Cancelled,
}

struct PickerWait {
    started_at: std::time::Instant,
    generation: u64,
    title: &'static str,
    detail: String,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<PickerUpdate>,
}

struct TrustPersistRequest {
    generation: u64,
    dir: Option<PathBuf>,
    root: PathBuf,
    choice: crate::analysis::TrustChoice,
    notify: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
}

struct TrustPersistDone {
    generation: u64,
    result: Result<(), String>,
}

struct TrustPersistWorker {
    tx: mpsc::Sender<TrustPersistRequest>,
    rx: mpsc::Receiver<TrustPersistDone>,
}

struct HoverDropCache {
    raw_paths: Vec<Option<PathBuf>>,
    preview: drop_overlay::DropPreview,
}

struct HoverProbeWait {
    generation: u64,
    path: PathBuf,
    rx: mpsc::Receiver<bool>,
}

struct BranchStatsWait {
    generation: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<(String, crate::git::FileStat)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenKind {
    Reconcile,
    AnyPath,
    DroppedFolder,
}

struct PreparedRepo {
    catalog: std::sync::Arc<[String]>,
    repo: crate::git::Repo,
    changes: std::sync::Arc<[ChangedFile]>,
    three_dot: bool,
    compare_note: String,
    compare_error: Option<String>,
    history: CommitHistory,
    head_oid: String,
    base_oid: String,
    branch_head_oid: Option<String>,
    branch_merge_base_oid: Option<String>,
    trust: crate::analysis::TrustChoice,
    swift_package: trust::SwiftPackage,
    swift_build_description: trust::SwiftBuildDescription,
    initial_diff: Option<Result<SourceDocument, String>>,
}

enum OpenUpdate {
    Progress { stage: &'static str, fraction: f32 },
    Done(Result<Box<PreparedRepo>, String>),
    Cancelled,
}

struct OpenWait {
    reconciling: bool,
    generation: u64,
    started_at: std::time::Instant,
    title: String,
    stage: &'static str,
    fraction: Option<f32>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<OpenUpdate>,
}

impl OpenWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

struct TabsRollback {
    tabs: crate::shell::TabStrip,
    selections: Vec<Option<CodeSelection>>,
}

struct LoadedDiffView {
    center: SourceDocument,
    scroll_to: Option<u32>,
    highlight_only: Option<u32>,
    name: String,
    jump_span: Option<(usize, usize)>,
}

struct LoadedFileView {
    center: SourceDocument,
    scroll_to: Option<u32>,
    highlight_only: Option<u32>,
    name: String,
    jump_span: Option<(usize, usize)>,
}

enum CompareCenterResult {
    Keep,
    ClearIfDiff,
    Diff(Result<LoadedDiffView, String>),
}

struct PreparedCompareData {
    requested_base: String,
    requested_head: String,
    compare_kind: crate::git::CompareKind,
    review_branch: String,
    base_branch: String,
    selection: commits::CommitSelection,
    changes: std::sync::Arc<[ChangedFile]>,
    three_dot: bool,
    compare_note: String,
    head_oid: String,
    base_oid: String,
    branch_endpoints: Option<(Option<String>, Option<String>)>,
    commit_stream: Option<Result<crate::git::CommitStream, String>>,
    swift_package: trust::SwiftPackage,
    swift_build_description: trust::SwiftBuildDescription,
}

struct PreparedCompare {
    root: PathBuf,
    compare: PreparedCompareData,
    center: CompareCenterResult,
}

struct RestoreLayout {
    reference: Option<crate::shell::ReferenceTarget>,
    diff_mode: DiffMode,
    line: u32,
    highlight_side: Option<u8>,
    before_pane_width_share: f32,
    split_path: String,
    hunk_at: u32,
    hunk_index: Option<usize>,
    selection: Option<CodeSelection>,
}

#[derive(Clone, Copy)]
struct PendingFileLanding {
    landing: nav::FileLanding,
    kept_side: Option<u8>,
}

enum RestoredDocument {
    None,
    Diff(LoadedDiffView),
    File(LoadedFileView),
}

struct PreparedRestore {
    root: PathBuf,
    compare: Option<PreparedCompareData>,
    center: RestoredDocument,
    layout: RestoreLayout,
}

enum PreparedView {
    Compare(PreparedCompare),
    #[cfg(test)]
    Diff {
        root: PathBuf,
        diff: LoadedDiffView,
    },
    File {
        root: PathBuf,
        file: LoadedFileView,
    },
    Restore(PreparedRestore),
}

enum ViewUpdate {
    Progress { stage: &'static str, fraction: f32 },
    Done(Result<Box<PreparedView>, String>),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewCancelUi {
    /// Heavier branch/commit comparisons expose an inline Cancel button after the grace period.
    ShowCancel,
    /// Fast file/diff/tab loads auto-supersede on the next key/click and omit a Cancel button.
    AutoSuperseded,
}

struct ViewWait {
    generation: u64,
    started_at: std::time::Instant,
    title: String,
    stage: &'static str,
    fraction: Option<f32>,
    cancel_ui: ViewCancelUi,
    pending_selection: Option<commits::CommitSelection>,
    pending_file_landing: Option<PendingFileLanding>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<ViewUpdate>,
}

impl ViewWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveSearchHit {
    path: String,
    line: u32,
    start: usize,
}

#[derive(Default)]
struct ProjectSearchState {
    scope: Option<(Option<u64>, String, bool)>,
    debounce: Option<std::time::Instant>,
    wait: Option<SearchWait>,
    generation: u64,
    query: String,
    case: crate::search::MatchCase,
    word: crate::search::MatchWord,
    filters: project_search::FilterVisibility,
    include: String,
    exclude: String,
    results: crate::search::ProjectSearchResults,
    searched_query: String,
    collapsed: std::collections::HashSet<String>,
    active_hit: Option<ActiveSearchHit>,
    focus: project_search::FocusRequest,
    input_focused: bool,
}

impl ProjectSearchState {
    fn search_query(&self) -> crate::search::SearchQuery {
        crate::search::SearchQuery {
            text: self.query.clone(),
            case: self.case,
            word: self.word,
            include: self.include.clone(),
            exclude: self.exclude.clone(),
        }
    }

    fn clear_results(&mut self) {
        self.results = crate::search::ProjectSearchResults::default();
        self.searched_query.clear();
        self.collapsed.clear();
        self.active_hit = None;
    }
}

enum SearchUpdate {
    Progress(crate::search::SearchProgress),
    Done {
        query: String,
        results: crate::search::ProjectSearchResults,
    },
    Cancelled,
}

struct SearchWait {
    generation: u64,
    started_at: std::time::Instant,
    detail: String,
    fraction: Option<f32>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<SearchUpdate>,
}

impl SearchWait {
    fn progress_visible(&self) -> bool {
        self.started_at.elapsed() >= app::SEARCH_PROGRESS_DELAY
    }
}

impl std::fmt::Debug for ReviewApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReviewApp")
            .field("path_input", &self.path_input)
            .field("has_session", &self.session.is_some())
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct InlineDraftFlags {
    /// Scroll the open draft into view once, on the frame it is created.
    draft_scroll: bool,
    /// Focus the draft editor once it has been painted.
    draft_focus: bool,
}

#[derive(Default)]
struct CliState {
    status: Option<Result<crate::cli::CliStatus, String>>,
    feedback: Option<cli_install::CliFeedback>,
}

struct CliJobDone {
    status: Result<crate::cli::CliStatus, String>,
    feedback: Option<cli_install::CliFeedback>,
    path_dir_update: CliPathDirUpdate,
}

enum CliPathDirUpdate {
    Keep,
    Added(PathBuf),
    Cleared,
}

enum CliUpdate {
    Progress {
        detail: &'static str,
        fraction: Option<f32>,
    },
    Done(CliJobDone),
    Cancelled,
}

struct CliWait {
    generation: u64,
    started_at: std::time::Instant,
    title: &'static str,
    detail: &'static str,
    fraction: Option<f32>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<CliUpdate>,
}

/// A git panel action. Fetch updates remote-tracking refs. Pull fast-forwards the checked-out branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum GitReadKind {
    Fetch,
    Pull,
}

impl GitReadKind {
    fn title(self) -> &'static str {
        match self {
            Self::Fetch => "Fetching",
            Self::Pull => "Pulling",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Fetch => "Downloading remote branch tips…",
            Self::Pull => "Updating the checked-out branch…",
        }
    }
}

enum GitUpdate {
    Progress { detail: String },
    Finished(GitFinish),
}

enum GitFinish {
    Cancelled,
    Failed {
        message: String,
    },
    Ready {
        root: PathBuf,
        message: String,
        reload: bool,
    },
}

struct GitWait {
    update_claimed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    generation: u64,
    started_at: std::time::Instant,
    title: &'static str,
    detail: String,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<GitUpdate>,
}

impl GitWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

impl CliWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AboutState {
    Closed,
    Open,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PickerAction {
    Up,
    Enter(PathBuf),
    Choose,
    Cancel,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CliAction {
    Install,
    Uninstall,
    Refresh,
    Cancel,
}

enum IndexUpdate {
    Progress(crate::symbols::IndexProgress),
    Done(Box<SymbolIndex>),
    Current(Box<SymbolIndex>),
    Before(Box<SymbolIndex>),
    Failed(String),
    Cancelled,
}

struct IndexWait {
    generation: u64,
    started_at: std::time::Instant,
    detail: String,
    fraction: Option<f32>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<IndexUpdate>,
}

impl IndexWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

enum AnalysisUpdate {
    Progress(crate::analysis::AnalysisProgress),
    Provider {
        root: std::path::PathBuf,
        oid: Option<String>,
        index: std::sync::Arc<crate::symbols::SymbolIndex>,
    },
    Done(String),
}

struct AnalysisWait {
    analyzer: crate::analysis::AnalyzerKind,
    generation: u64,
    started_at: std::time::Instant,
    detail: String,
    fraction: Option<f32>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<AnalysisUpdate>,
}

impl AnalysisWait {
    fn progress_visible(&self, delay: std::time::Duration) -> bool {
        self.started_at.elapsed() >= delay
    }
}

type HighlightWait = worker::Worker<Option<HighlightDone>>;

struct HighlightDone {
    generation: u64,
    path: String,
    before_oid: String,
    after_oid: String,
    file_lines: Option<std::sync::Arc<[String]>>,
    after_highlights: Option<std::sync::Arc<Highlighted>>,
    before_highlights: Option<std::sync::Arc<Highlighted>>,
}

struct FileHighlights {
    path: String,
    after_highlights: Option<std::sync::Arc<Highlighted>>,
    before_highlights: Option<std::sync::Arc<Highlighted>>,
}

type ScopeWait = worker::Worker<Option<ScopeDone>>;

struct ScopeDone {
    generation: u64,
    path: String,
    before_oid: String,
    after_oid: String,
    file_lines: Option<std::sync::Arc<[String]>>,
    scopes: crate::scope_headers::SideScopes,
}

struct ScopeCache {
    path: String,
    scopes: crate::scope_headers::SideScopes,
}

enum MinimapUpdate {
    Slow,
    Done(minimap::MinimapData, Option<minimap::MinimapData>),
    Cancelled,
}

#[derive(Default)]
struct DocumentMinimap {
    wait: Option<MinimapWait>,
    generation: u64,
    source: Option<MinimapSourceKey>,
    cancelled_doc: Option<MinimapSourceKey>,
    hunk_flash: Option<MinimapHunkFlash>,
    data: Option<minimap::MinimapData>,
    alternate: Option<minimap::MinimapData>,
}

struct MinimapWait {
    generation: u64,
    progress_visible: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<MinimapUpdate>,
}

impl MinimapWait {
    fn progress_visible(&self) -> bool {
        self.progress_visible
    }
}

#[derive(Clone)]
enum MinimapSourceKey {
    Diff {
        parsed: std::sync::Arc<ParsedDiff>,
        layout: crate::diff::DiffLayout,
        after_highlights: Option<std::sync::Arc<Highlighted>>,
        before_highlights: Option<std::sync::Arc<Highlighted>>,
        shade: appearance::Shade,
    },
    File {
        lines: std::sync::Arc<[String]>,
        colored: Option<std::sync::Arc<Highlighted>>,
        shade: appearance::Shade,
    },
}

impl MinimapSourceKey {
    fn opt_ptr_eq<T>(a: Option<&std::sync::Arc<T>>, b: Option<&std::sync::Arc<T>>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(left), Some(right)) => std::sync::Arc::ptr_eq(left, right),
            _ => false,
        }
    }

    fn shade(&self) -> appearance::Shade {
        match self {
            Self::Diff { shade, .. } | Self::File { shade, .. } => *shade,
        }
    }

    fn same_raster_inputs(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Diff {
                    parsed: p1,
                    layout: _,
                    after_highlights: n1,
                    before_highlights: o1,
                    shade: s1,
                },
                Self::Diff {
                    parsed: p2,
                    layout: _,
                    after_highlights: n2,
                    before_highlights: o2,
                    shade: s2,
                },
            ) => {
                std::sync::Arc::ptr_eq(p1, p2)
                    && Self::opt_ptr_eq(n1.as_ref(), n2.as_ref())
                    && Self::opt_ptr_eq(o1.as_ref(), o2.as_ref())
                    && s1 == s2
            }
            (
                Self::File {
                    lines: l1,
                    colored: c1,
                    shade: s1,
                },
                Self::File {
                    lines: l2,
                    colored: c2,
                    shade: s2,
                },
            ) => {
                std::sync::Arc::ptr_eq(l1, l2)
                    && Self::opt_ptr_eq(c1.as_ref(), c2.as_ref())
                    && s1 == s2
            }
            _ => false,
        }
    }

    /// Same parsed diff or same file, ignoring layout and highlights.
    ///
    /// A layout change is a different document for a user cancel. The bitmap
    /// already on screen still belongs to this body, so the rail can keep
    /// painting it while the other layout is built.
    fn same_body(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Diff {
                    parsed: left,
                    shade: left_shade,
                    ..
                },
                Self::Diff {
                    parsed: right,
                    shade: right_shade,
                    ..
                },
            ) => std::sync::Arc::ptr_eq(left, right) && left_shade == right_shade,
            (
                Self::File {
                    lines: left,
                    shade: left_shade,
                    ..
                },
                Self::File {
                    lines: right,
                    shade: right_shade,
                    ..
                },
            ) => std::sync::Arc::ptr_eq(left, right) && left_shade == right_shade,
            _ => false,
        }
    }

    fn same_document(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Diff {
                    parsed: p1,
                    layout: l1,
                    shade: s1,
                    ..
                },
                Self::Diff {
                    parsed: p2,
                    layout: l2,
                    shade: s2,
                    ..
                },
            ) => std::sync::Arc::ptr_eq(p1, p2) && l1 == l2 && s1 == s2,
            (
                Self::File {
                    lines: l1,
                    shade: s1,
                    ..
                },
                Self::File {
                    lines: l2,
                    shade: s2,
                    ..
                },
            ) => std::sync::Arc::ptr_eq(l1, l2) && s1 == s2,
            _ => false,
        }
    }
}

#[derive(Default)]
struct CommitHistory {
    commits: Vec<crate::git::CommitSummary>,
    index_by_oid: std::collections::HashMap<String, usize>,
    tail: commits::HistoryTail,
    selection: commits::CommitSelection,
    stream: Option<crate::git::CommitStream>,
}

impl CommitHistory {
    fn loading(stream: crate::git::CommitStream, selection: commits::CommitSelection) -> Self {
        Self {
            commits: Vec::new(),
            index_by_oid: std::collections::HashMap::new(),
            tail: commits::HistoryTail::Loading,
            selection,
            stream: Some(stream),
        }
    }

    fn from_page(page: crate::git::CommitPage, stream: Option<crate::git::CommitStream>) -> Self {
        let mut index_by_oid = std::collections::HashMap::with_capacity(page.commits.len());
        for (idx, commit) in page.commits.iter().enumerate() {
            index_by_oid.insert(commit.oid.clone(), idx);
        }
        let tail = if page.has_more && stream.is_some() {
            commits::HistoryTail::HasMore
        } else {
            commits::HistoryTail::Complete
        };
        Self {
            commits: page.commits,
            index_by_oid,
            tail,
            selection: commits::CommitSelection::None,
            stream,
        }
    }

    fn append_page(&mut self, page: crate::git::CommitPage) {
        let start = self.commits.len();
        self.commits.extend(page.commits);
        for (offset, commit) in self.commits[start..].iter().enumerate() {
            self.index_by_oid.insert(commit.oid.clone(), start + offset);
        }
        if page.has_more && self.stream.is_some() {
            self.tail = commits::HistoryTail::HasMore;
        } else {
            self.tail = commits::HistoryTail::Complete;
            self.stream = None;
        }
    }
}

struct RepositorySession {
    catalog: std::sync::Arc<[String]>,
    root: PathBuf,
    branches: Vec<String>,
    remote_tips: Vec<crate::git::RemoteTip>,
    /// Total `+added −removed` diff stats per branch against `base_branch`.
    branch_stats: std::collections::HashMap<String, crate::git::FileStat>,
    checked_out_branch: Option<String>,
    default_branch: String,
    review_branch: String,
    base_branch: String,
    requested_head: String,
    requested_base: String,
    head_oid: String,
    base_oid: String,
    branch_head_oid: Option<String>,
    branch_merge_base_oid: Option<String>,
    three_dot: bool,
    compare_note: String,
    changes: std::sync::Arc<[ChangedFile]>,
    history: CommitHistory,
    tree: TreeNode,
    tree_truncated: bool,
    index: std::sync::Arc<SymbolIndex>,
    syntax_index: Option<std::sync::Arc<SymbolIndex>>,
    before_index: Option<Box<SymbolIndex>>,
    index_ready: bool,
    // A dependency page hides the diff without switching its index to the worktree.
    suspended_revision: Option<String>,
    trust: crate::analysis::TrustChoice,
    swift_package: trust::SwiftPackage,
    swift_build_description: trust::SwiftBuildDescription,
    center: SourceDocument,
    inspections: inspection::InspectionPanes,
    highlights: Option<FileHighlights>,
    scope_cache: Option<ScopeCache>,
    highlight_line: Option<u32>,
    /// Active split-diff pane (`Some(0)` left/Before, `Some(1)` right/After) for `highlight_line`.
    /// `None` defaults to the After pane in split mode and the single pane in unified/file view.
    highlight_side: Option<u8>,
    scroll_line: Option<u32>,
    /// 1-based inclusive viewport row span `(start, end)`. Set by hunk navigation so a
    /// source line is not scrolled as a row and the full hunk can be centered.
    /// Jumps leave this empty and use `scroll_line`.
    scroll_row: Option<(u32, u32)>,
    /// Whether the next programmatic scroll skips rows already on screen or centers them.
    scroll_policy: ScrollPolicy,
    /// `Ease` for jumps and hunk steps. A view switch sets `Land` so the next
    /// frame opens on the same screen row.
    scroll_motion: ScrollMotion,
    scroll_name: String,
    /// Name to land on after a jump. `scroll_name` is taken when the motion starts.
    land_name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::ui) enum ScrollPolicy {
    #[default]
    IfOffscreen,
    /// Always animate the target row or hunk span to vertical center, even when already visible.
    Center,
    /// Animate to vertical center when outside the viewport or covered by the bottom HUD.
    AvoidBottom(f32),
}

/// How the next programmatic scroll moves.
///
/// Jumps and hunk steps ease. A Unified / Split switch lands on the same
/// screen row in the new layout, with no follow-up scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::ui) enum ScrollMotion {
    /// Ease the target into view over `JUMP_SECS`.
    #[default]
    Ease,
    /// Show the target on this frame. `from_top` is the distance from the
    /// viewport top to that row in the view being left. `None` uses `policy`
    /// for placement, still without easing.
    Land { from_top: Option<f32> },
    /// Drop an in-progress ease and keep the offset already on screen.
    Hold,
}

impl ScrollMotion {
    /// True when this frame must open at an offset instead of easing.
    pub(in crate::ui) const fn instant(self) -> bool {
        matches!(self, Self::Land { .. } | Self::Hold)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct ScrollRequest {
    pub(in crate::ui) line: u32,
    /// Inclusive 1-based end viewport row when centering a multi-row span (such as a hunk).
    pub(in crate::ui) end_line: u32,
    pub(in crate::ui) policy: ScrollPolicy,
    pub(in crate::ui) motion: ScrollMotion,
    /// Points below the top of `line` when the target sits inside a wrapped row.
    pub(in crate::ui) inner: f32,
}

impl ScrollRequest {
    pub(in crate::ui) const fn row(line: u32, policy: ScrollPolicy) -> Self {
        Self {
            line,
            end_line: line,
            policy,
            motion: ScrollMotion::Ease,
            inner: 0.0,
        }
    }

    pub(in crate::ui) fn range(line: u32, end_line: u32, policy: ScrollPolicy) -> Self {
        Self {
            line,
            end_line: end_line.max(line),
            policy,
            motion: ScrollMotion::Ease,
            inner: 0.0,
        }
    }

    pub(in crate::ui) fn with_motion(mut self, motion: ScrollMotion) -> Self {
        self.motion = motion;
        self
    }
}

struct DiffCache {
    wrap_unified: text_view::WrapIndex,
    wrap_split: text_view::WrapIndex,
    hunk_marks: Vec<crate::diff::HunkMark>,
    unified: crate::diff::UnifiedModel,
    mapped_unified: viewer::MappedRows,
    mapped_split: viewer::MappedRows,
    /// Ordered split indices of rows retained by the unified After side.
    unified_to_split: Vec<usize>,
}

impl DiffCache {
    fn active_hunk_index(&self, index: Option<usize>, line: u32) -> Option<usize> {
        let marks = &self.hunk_marks;
        index
            .filter(|idx| *idx < marks.len())
            .or_else(|| marks.iter().position(|mark| mark.anchor_line == line))
            .or_else(|| (!marks.is_empty()).then_some(0))
    }

    fn new(
        parsed: &ParsedDiff,
        cancel: &std::sync::atomic::AtomicBool,
        mut tick: impl FnMut(),
    ) -> Option<Self> {
        let active = || (!cancel.load(std::sync::atomic::Ordering::Relaxed)).then_some(());
        active()?;
        let hunk_marks = crate::diff::hunk_regions_cancellable(&parsed.lines, cancel, &mut tick)?
            .into_iter()
            .map(|region| region.mark)
            .collect();
        let unified = crate::diff::unified_model_cancellable(&parsed.lines, cancel, &mut tick)?;
        active()?;
        let mapped_unified = viewer::map_unified_model(&unified);
        active()?;
        let mapped_split = viewer::map_split(&parsed.rows);
        active()?;
        let mut unified_to_split: Vec<_> = parsed
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.right_kind.map(|_| i))
            .collect();
        if unified.source_rows().len() < unified.rows.len()
            && let Some(mark) = unified.marks.last()
        {
            // Earlier replacements may also have unpaired split rows. Only
            // the final removal run belongs to the unnumbered gutter row.
            unified_to_split.push(parsed.rows.len().saturating_sub(mark.lines.len()));
        }
        active()?;
        let wrap_unified = text_view::WrapLines::Unified(&unified.rows).prepare(cancel);
        active()?;
        let wrap_split = text_view::WrapLines::Split(&parsed.rows).prepare(cancel);
        active()?;
        Some(Self {
            wrap_unified,
            wrap_split,
            hunk_marks,
            unified,
            mapped_unified,
            mapped_split,
            unified_to_split,
        })
    }
}

struct FileCache {
    wrap: text_view::WrapIndex,
    mapped: viewer::MappedRows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffOrigin {
    GitHub,
    Gitoxide,
    GitBinary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileExtent {
    Full,
    Truncated,
}
#[derive(Clone)]
enum SourceDocument {
    None,
    Diff {
        id: u64,
        path: String,
        parsed: std::sync::Arc<ParsedDiff>,
        /// The system git binary produced this diff after gitoxide failed.
        fallback: bool,
        cache: std::sync::Arc<DiffCache>,
    },
    File {
        id: u64,
        path: String,
        lines: std::sync::Arc<[String]>,
        markdown: Option<std::sync::Arc<str>>,
        blob: Option<crate::worktree::LoadedBlob>,
        truncated: bool,
        cache: std::sync::Arc<FileCache>,
    },
}

impl SourceDocument {
    fn next_id() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(any(test, feature = "storybook"))]
    fn diff(path: String, parsed: ParsedDiff, origin: DiffOrigin) -> Self {
        Self::prepare_diff(
            path,
            parsed,
            origin,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    fn prepare_diff(
        path: String,
        parsed: ParsedDiff,
        origin: DiffOrigin,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Self {
        let parsed = std::sync::Arc::new(parsed);
        let Some(cache) = DiffCache::new(&parsed, cancel, || {}) else {
            return Self::None;
        };
        let cache = std::sync::Arc::new(cache);
        Self::Diff {
            id: Self::next_id(),
            path,
            parsed,
            fallback: origin == DiffOrigin::GitBinary,
            cache,
        }
    }

    #[cfg(test)]
    fn file(path: String, lines: impl Into<std::sync::Arc<[String]>>, extent: FileExtent) -> Self {
        Self::prepare_file(
            path,
            lines.into(),
            extent,
            &std::sync::atomic::AtomicBool::new(false),
        )
    }

    fn prepare_file(
        path: String,
        lines: std::sync::Arc<[String]>,
        extent: FileExtent,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Self {
        let wrap = text_view::WrapLines::File(&lines).prepare(cancel);
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Self::None;
        }
        let cache = std::sync::Arc::new(FileCache {
            mapped: viewer::map_file(lines.len()),
            wrap,
        });
        Self::File {
            id: Self::next_id(),
            path,
            lines,
            blob: None,
            markdown: None,
            truncated: extent == FileExtent::Truncated,
            cache,
        }
    }

    fn id(&self) -> u64 {
        match self {
            Self::None => 0,
            Self::Diff { id, .. } | Self::File { id, .. } => *id,
        }
    }
}

struct CursorInfo {
    query: String,
    best: Option<Symbol>,
    alternatives: Vec<Symbol>,
    enclosing: Option<Symbol>,
    from_file: String,
    pending_index: bool,
}

#[derive(Clone)]
struct Hover {
    can_show_type: bool,
    /// Start of continuous hover on this occurrence, in egui time.
    since: Option<f64>,
    name: String,
    file: String,
    line: Option<u32>,
    /// Char range of the name on that line. A scroll rebuilds `token` from it.
    start: usize,
    end: usize,
    side: u8,
    token: egui::Rect,
    /// Toolbar rect from the previous frame. A press inside it is a button click.
    bar: Option<egui::Rect>,
    offer: hover_toolbar::ToolbarOffer,
    /// Name byte on `line`. References resolves this occurrence.
    column: Option<u32>,
    role: NameRole,
    /// Diff side this toolbar belongs to. Absent on a plain file.
    inspection_source: Option<inspection::InspectionSource>,
}

struct IdentHit {
    can_show_type: bool,
    explain: Option<hover_toolbar::ExplainTarget>,
    name: String,
    file: String,
    line: Option<u32>,
    /// Name byte on `line`. Hover resolves this occurrence, not the line's end.
    column: Option<u32>,
    /// Char range of the name on that line. A scroll rebuilds the token from it.
    start: usize,
    end: usize,
    side: u8,
    token: egui::Rect,
    definition: crate::shell::LocalDefinition,
    jump: bool,
    new_tab: bool,
    role: NameRole,
    /// Diff side this pointer belongs to. Absent on a plain file.
    inspection_source: Option<inspection::InspectionSource>,
    /// Text of a removed diff line. The review index does not contain this revision.
    removed_line: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextLoc {
    row: usize,
    col: usize,
}

/// Physical placement in the painted layout. Single can show After in
/// Unified, a standalone file or Before in a deleted-lines popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodePane {
    Single,
    Left,
    Right,
}

impl CodePane {
    const fn split(index: u8) -> Self {
        if index == 0 { Self::Left } else { Self::Right }
    }

    const fn is_split(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The navigation cursor encodes split focus, even while changing layout.
    const fn split_source(index: u8) -> crate::diff::SourceSide {
        if index == 0 {
            crate::diff::SourceSide::Before
        } else {
            crate::diff::SourceSide::After
        }
    }

    fn split_index(side: crate::diff::SourceSide) -> u8 {
        Self::for_source(DiffMode::Split, side).index()
    }

    fn for_source(mode: DiffMode, side: crate::diff::SourceSide) -> Self {
        match (mode, side) {
            (DiffMode::Unified, _) => Self::Single,
            (DiffMode::Split, crate::diff::SourceSide::Before) => Self::Left,
            (DiffMode::Split, crate::diff::SourceSide::After) => Self::Right,
        }
    }

    /// Index into the row's spans or the find bar's per-pane state.
    const fn index(self) -> u8 {
        match self {
            Self::Single | Self::Left => 0,
            Self::Right => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CodeSelection {
    anchor: TextLoc,
    head: TextLoc,
    display_pane: CodePane,
    dragging: bool,
}

#[derive(Clone, Copy)]
struct LocHit {
    loc: TextLoc,
    display_pane: CodePane,
}

struct RowGeom {
    text_left: f32,
    id: egui::Id,
    row: usize,
    display_pane: CodePane,
    origin: egui::Pos2,
    rect: egui::Rect,
    galley: std::sync::Arc<egui::Galley>,
    line_no: Option<u32>,
}

#[derive(Clone, Copy)]
struct DeletionGeom {
    gutter_left: f32,
    id: egui::Id,
    index: usize,
    rect: egui::Rect,
}

struct GutterDrag {
    anchor: u32,
    head: u32,
    side: u8,
}

#[derive(Clone)]
struct MenuIdent {
    view_key: String,
    name: String,
    file: String,
    line: Option<u32>,
    column: Option<u32>,
    role: NameRole,
    inspection_source: Option<inspection::InspectionSource>,
    /// The removed diff line, when the name sits on one.
    removed_line: Option<String>,
}

enum MenuPick {
    CallPath {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        inspection_source: Option<inspection::InspectionSource>,
    },
    References {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        inspection_source: Option<inspection::InspectionSource>,
    },
    Open {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        new_tab: bool,
        role: NameRole,
        inspection_source: Option<inspection::InspectionSource>,
    },
    /// Keep every use of this symbol marked after the pointer leaves.
    Pin {
        file: String,
        address: String,
        color: PinColor,
    },
    /// Drop the kept mark for one symbol.
    ClearPin { file: String, address: String },
    /// Drop every kept mark.
    ClearPins,
}

/// A symbol the reviewer asked to keep marked. The address distinguishes it from another binding with the same spelling.
#[derive(Clone)]
struct SymbolPin {
    file: String,
    address: String,
    color: PinColor,
}

/// Uses of one pinned symbol in the file that is open.
struct PinWash {
    pane: inspection::InspectionSource,
    color: PinColor,
    marks: Vec<crate::symbols::SymbolMark>,
}

/// Colors for a kept mark. They stay off the blue used while the pointer is on a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinColor {
    Red,
    Orange,
    Amber,
    Lime,
    Green,
    Teal,
    Violet,
    Magenta,
    Rose,
}

impl PinColor {
    const ALL: [Self; 9] = [
        Self::Red,
        Self::Orange,
        Self::Amber,
        Self::Lime,
        Self::Green,
        Self::Teal,
        Self::Violet,
        Self::Magenta,
        Self::Rose,
    ];

    fn rgb(self) -> [u8; 3] {
        match self {
            Self::Red => [214, 72, 72],
            Self::Orange => [232, 120, 48],
            Self::Amber => [214, 154, 42],
            Self::Lime => [150, 186, 56],
            Self::Green => [56, 168, 104],
            Self::Teal => [40, 170, 164],
            Self::Violet => [156, 112, 214],
            Self::Magenta => [196, 80, 176],
            Self::Rose => [214, 96, 128],
        }
    }

    fn solid(self) -> egui::Color32 {
        let [r, g, b] = self.rgb();
        egui::Color32::from_rgb(r, g, b)
    }

    fn fill(self) -> egui::Color32 {
        let [r, g, b] = self.rgb();
        egui::Color32::from_rgba_unmultiplied(r, g, b, 120)
    }

    fn frame(self) -> egui::Stroke {
        egui::Stroke::new(1.25, self.solid())
    }
}

#[derive(Default)]
struct CodeFrameFlags {
    pressed_inside: bool,
    /// The code pane moved since the previous frame.
    scrolled: bool,
    /// Pointer is over the hover toolbar, so this press must not start a selection.
    suppress_press: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutKind {
    Unified,
    Split,
    File,
}

#[derive(Debug, PartialEq, Eq)]
struct ViewerLayoutKey {
    center_id: u64,
    kind: LayoutKind,
    row_height_bits: u32,
    wrap_mode: u8,
    wrap_pitch_bits: u32,
    wrap_full: u32,
    wrap_left: u32,
    wrap_right: u32,
    attachments: Vec<viewer::LineAttachment>,
}

struct CachedViewerLayout {
    key: ViewerLayoutKey,
    layout: std::sync::Arc<viewer::ViewerLayout>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PendingMinimapScroll {
    Comment(u64),
    /// Clicked outside a hunk: center this 1-based code row without altering selection or focus.
    Row(u32),
    /// Dragged on the mini-map: scrub immediately to this code-row fraction (`0.0..=1.0`).
    Fraction(f32),
}

#[derive(Default)]
struct CodeState {
    pan: text_view::HorizontalPan,
    hunk_preview: Option<text_view::hunk::Preview>,
    hunk_action: Option<(GutterDrag, crate::shell::ComposerMode)>,
    preview: pulls::file_preview::Preview,
    ai_annotations: Vec<viewer::LineAttachment>,
    source_flash: Option<ai::SourceFlash>,
    annotation_motion: std::collections::HashMap<u64, ai::motion::Motion>,
    asked_deleted: Option<(u32, u32)>,
    type_hover: Option<type_hover::Pending>,
    split_dividers: Vec<egui::Rect>,
    split_track: Option<egui::Rect>,
    divider_drag: bool,
    deletion_selection: Option<CodeSelection>,
    deletion_position: text_view::DeletionPosition,
    selection: Option<CodeSelection>,
    focused: bool,
    geoms: Vec<RowGeom>,
    visible_tokens: usize,
    deletion_marks: Vec<DeletionGeom>,
    /// Code pane this frame. Nav and context sit outside it. A floating
    /// scrollbar is inside it but claims the pointer itself. Hover hides when
    /// its line leaves this rect.
    viewport: Option<egui::Rect>,
    view_key: String,
    /// Previous code scroll offset, so a wheel or scrollbar move is visible.
    scroll_offset: Option<egui::Vec2>,
    frame: CodeFrameFlags,
    /// Set by the right-click Copy item. Handled after the menu closes.
    copy_menu: bool,
    quote_menu: Option<(CodeSelection, ai::quotes::Action)>,
    menu_ident: Option<MenuIdent>,
    menu_pick: Option<MenuPick>,
    annotation_heights: std::collections::HashMap<u64, f32>,
    /// A minimap jump can start before the destination has been measured.
    measuring_jump: Option<u64>,
    viewer_layout: Option<CachedViewerLayout>,
    alternate_layout: Option<CachedViewerLayout>,
    minimap: DocumentMinimap,
    minimap_textures: minimap::MinimapTextureCache,
    pending_minimap_scroll: Option<PendingMinimapScroll>,
    split_reveal: text_view::SplitReveal,
    /// Pinned scope stacks from the last frame. A wheel over either still scrolls the code.
    /// Index 0 is the only stack, or the left split pane. Index 1 is the right pane.
    sticky_rects: [Option<egui::Rect>; 2],
}

struct JumpMotion {
    side: Option<u8>,
    view_key: String,
    line: u32,
    name: String,
    started: f64,
    duration: f32,
    place_caret: bool,
    /// Call-expression columns. Absent for a definition jump, which selects the name.
    span: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EdgeCursor {
    from: String,
    to: String,
    next: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct TabSyncKey {
    tab_id: u64,
    center_id: u64,
    line: u32,
    compare: crate::git::CompareKind,
    mode: DiffMode,
    before_pane_width_share_bits: u32,
    hunk_at: u32,
    index_generation: u64,
    index_ready: bool,
    index_symbols_len: usize,
    index_revision: u64,
}

struct TabSyncCache {
    key: TabSyncKey,
    head_oid: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FindCacheKey {
    center_id: u64,
    mode: DiffMode,
    place: find::FindPlace,
    query: String,
    case: find::CaseMatching,
}

struct FindCache {
    key: FindCacheKey,
    matches: find::SearchMatches,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffMode {
    Unified,
    Split,
}

enum ProjectSearchCmd {
    QueryChanged(String),
    ToggleCase,
    ToggleWord,
    ToggleFilters,
    IncludeChanged(String),
    ExcludeChanged(String),
    Submit,
    Clear,
    Cancel,
    ToggleFileCollapsed(String),
    CollapseAll,
    ExpandAll,
    OpenHit {
        path: String,
        line: u32,
        start: usize,
        end: usize,
        new_tab: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum NavMode {
    #[default]
    Off,
    Zen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fullscreen {
    #[default]
    Off,
    Active,
}

/// Synchronizes Fullscreen with native OS monitor fullscreen via [`egui::ViewportCommand::Fullscreen`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum OsFullscreenSync {
    #[default]
    Idle,
    Entering,
    Entered,
    PreExisting,
    Exiting,
}

/// Clock for the current-line border. A new line, side, jump, or view switch restarts it.
#[derive(Clone, Copy, Debug)]
struct LineBorderFade {
    line: u32,
    side: Option<u8>,
    started: f64,
}

#[derive(Clone, Copy, Debug)]
enum LinePulsePhase {
    Immediate,
    Scrolling,
    Landed,
}

#[derive(Clone, Copy, Debug)]
struct NavLinePulse {
    /// `None` highlights the full unified row; `Some(0)` left split pane; `Some(1)` right split pane.
    side: Option<u8>,
    line: u32,
    started: f64,
    phase: LinePulsePhase,
}

/// Brief highlight on the mini-map hunk just navigated to. It holds, then fades out.
#[derive(Clone, Copy, Debug)]
struct MinimapHunkFlash {
    line: u32,
    started: f64,
    duration: f64,
}

enum Cmd {
    TypeDefinition(crate::analysis::hover::Target),
    OpenPath(PathBuf),
    Drop(drop_overlay::DropOutcome),
    CancelOpen,
    CancelAnalysis,
    CancelReviewAnalysis,
    CancelViewLoad,
    Browse,
    Refresh,
    /// Fetch remote-tracking refs, or read the checked-out branch against its upstream.
    GitRead(GitReadKind),
    /// Abort an in-flight fetch or upstream read and keep the previous reading.
    CancelGitRead,
    SelectBranch(String),
    Focus {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        /// Diff side. Absent on a plain file, which updates the current pane.
        inspection_source: Option<inspection::InspectionSource>,
    },
    Goto {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        from_diff: bool,
        new_tab: bool,
        role: NameRole,
        inspection_source: Option<inspection::InspectionSource>,
    },
    CallPath {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        /// Diff side. Absent on a plain file, which fills the current pane.
        inspection_source: Option<inspection::InspectionSource>,
    },
    /// List uses of this name. Does not move the editor.
    References {
        name: String,
        file: String,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
        inspection_source: Option<inspection::InspectionSource>,
    },
    /// Jump to one use and select the name. `start` and `end` are char columns.
    OpenReference {
        pane: inspection::InspectionSource,
        path: String,
        line: u32,
        name: String,
        start: usize,
        end: usize,
    },
    OpenSymbol {
        path: String,
        line: u32,
        name: String,
        address: String,
        /// Pane the link was drawn in. Expanded mode closes and this pane
        /// receives the target.
        pane: inspection::InspectionSource,
    },
    Picker(PickerAction),
    ToggleAbout,
    OpenPage(crate::shell::InternalPage, tabs::TabTarget),
    Github(github::Event),
    CloseAbout,
    Cli(CliAction),
    RefreshCallPath,
    RetargetCallPath {
        address: String,
        pane: inspection::InspectionSource,
    },
    CycleEdge {
        from: String,
        to: String,
        pane: inspection::InspectionSource,
    },
    Change {
        path: String,
        new_tab: bool,
    },
    File {
        path: String,
        new_tab: bool,
    },
    Back,
    Forward,
    SelectEarlier(usize),
    SelectLater(usize),
    MoveTab(u64, u64),
    SelectTab(usize),
    TabMenu(u64, tab_bar::TabAction),
    CloseTab(usize),
    PullRequest(pulls::Event),
    StepHunk(nav::NavKey),
    SidebarTab(SidebarTab),
    ClickCommit {
        oid: String,
        click: commits::CommitClick,
    },
    SwapCommitSelection,
    ClearCommitSelection,
    LoadMoreCommits,
    SidebarUpperHeightShare(f32),
    SetBeforePaneWidthShare(f32),
    /// Scroll to a hunk's viewport row span. `line` selects the hunk button.
    /// `row..=end_row` is the 1-based row span in the open diff view.
    /// `nav` highlights that row on `side`.
    RevealHunk {
        line: u32,
        row: u32,
        end_row: u32,
        nav: Option<u32>,
        side: Option<u8>,
        index: Option<usize>,
    },
    /// Scroll smoothly to a 1-based viewport row (e.g. clicking the mini-map track).
    ScrollToRow(u32),
    ScrollToAnnotation {
        row: u32,
        key: u64,
    },
    /// Scroll to a 1-based viewport row and flash `line` until the highlight fades.
    ///
    /// `side` is `Some(0)` for the left split pane, `Some(1)` for the right, and
    /// `None` for a file or a unified row.
    RevealScope {
        row: u32,
        line: u32,
        side: Option<u8>,
    },
    /// Scrub directly to a normalized vertical position (`0.0..=1.0`) while dragging the mini-map.
    ScrubMinimap(f32),
    /// Cancel in-flight asynchronous mini-map generation.
    CancelMinimap,

    TrustProject,
    SyntaxOnly,
    ProjectSearch(ProjectSearchCmd),
    ToggleZen,
    ToggleFullscreen,
    ChooseZen(command_panel::ZenTarget),
    NavKey(nav::NavKey),
    NavG,
    /// A row chosen in the command panel.
    Palette(command_panel::CommandId),
    OpenSettings,
    Settings(settings::SettingsEvent),
}

enum JumpLoad {
    Diff {
        path: String,
        line: u32,
        name: String,
        context: u32,
    },
    File {
        path: String,
        line: u32,
        name: String,
    },
}
