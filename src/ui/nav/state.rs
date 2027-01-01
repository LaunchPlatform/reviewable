//! Pure navigation state machine: levels, views, visual selection, animations, and auto-hide.

use super::{Cursor, LineMode};
use crate::git::FileStat;
use crate::ui::kit::AnnotationKind;
use crate::ui::kit::narrow_f32;

/// How long the floating map stays at full opacity after the last navigation key.
const AUTO_HIDE_HOLD_SECS: f64 = 2.0;
/// How long the fade-out animation lasts once the hold window elapses.
const AUTO_HIDE_FADE_OUT_SECS: f64 = 0.65;
/// How long the fade-in animation lasts when the map wakes from hidden.
const AUTO_HIDE_FADE_IN_SECS: f64 = 0.14;
/// How long a keystroke stays highlighted before fading back to rest.
const KEY_FLASH_SECS: f64 = 0.45;
/// Duration of a rolling-wheel sibling transition.
const MOVE_TRANSITION_SECS: f64 = 0.28;
/// Duration of a horizontal H/L level-morph transition between center and left/right pills.
const LEVEL_TRANSITION_SECS: f64 = 0.32;
/// Duration of a Tab view-switch Z-stack transition.
const VIEW_TRANSITION_SECS: f64 = 0.36;
/// Maximum delay between two `g` presses to trigger `gg` (jump to top).
const GG_CHORD_SECS: f64 = 0.55;
/// Fallback visible line count when the code viewport has not been measured yet.
pub(in crate::ui) const DEFAULT_PAGE_LINES: u32 = 40;
/// Lines of overlap preserved on full-page (`Ctrl+F` / `Ctrl+B`) jumps, matching Vim.
const FULL_PAGE_OVERLAP_LINES: u32 = 2;
/// Half-page step size for `Ctrl+D` / `Ctrl+U` on non-line item lists
/// (branches, commits, files, hunks, and selection actions).
const HALF_PAGE_ITEMS: usize = 5;
/// Full-page step size for `Ctrl+F` / `Ctrl+B` / `PageDown` / `PageUp` on non-line item lists.
const FULL_PAGE_ITEMS: usize = 10;
/// Maximum ancestors shown to the left of the current column.
const MAX_LEFT_ANCESTORS: usize = 2;
/// Maximum sibling rows retained above and below the current node (2 visible at rest,
/// 3rd rolls smoothly in/out along the curved edge during wheel transitions).
const MAX_SIBLINGS_EACH_SIDE: usize = 3;

/// Hierarchical depth along the horizontal (`H` / `L`) axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum NavLevel {
    /// Current repository root.
    Project,
    /// PR(s)/Branches or Commits (switched with `Tab`; `V` selects a commit range in Commits).
    Target,
    /// File browsing outside a hunk review.
    #[default]
    File,
    /// Change hunks inside the selected file (`J`/`K` step hunks across files).
    Hunk,
    /// Individual lines inside the active file layout (`J`/`K` step lines, `V` selects a range).
    Line,
    /// Selection action node entered from Line level (`V` -> `J`/`K` -> `L`).
    Selection,
}

/// Views available at [`NavLevel::Target`], switched with `Tab`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum TargetView {
    #[default]
    Branches,
    Commits,
}

impl TargetView {
    pub(in crate::ui) const fn label(self) -> &'static str {
        match self {
            Self::Branches => "Branches",
            Self::Commits => "Commits",
        }
    }

    pub(in crate::ui) const fn toggle(self) -> Self {
        match self {
            Self::Branches => Self::Commits,
            Self::Commits => Self::Branches,
        }
    }
}

/// Diff layouts cycled with Tab and Shift+Tab at the hunk level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum ZenDiffView {
    #[default]
    Unified,
    /// Split diff targeting the right pane (After).
    SplitAfter,
    /// Split diff targeting the left pane (Before).
    SplitBefore,
}

impl ZenDiffView {
    const ALL: [Self; 3] = [Self::Unified, Self::SplitAfter, Self::SplitBefore];

    pub(in crate::ui) const fn label(self) -> &'static str {
        match self {
            Self::Unified => "Unified",
            Self::SplitAfter => "Split right",
            Self::SplitBefore => "Split left",
        }
    }

    /// Zen map name for this layout. Split panes name the commit whose tree they show.
    pub(in crate::ui) fn nav_label(self, left_oid: &str, right_oid: &str) -> String {
        match self {
            Self::Unified => self.label().to_owned(),
            Self::SplitBefore => split_pane_nav_label(self.label(), "Before", left_oid),
            Self::SplitAfter => split_pane_nav_label(self.label(), "After", right_oid),
        }
    }

    pub(in crate::ui) const fn is_split(self) -> bool {
        matches!(self, Self::SplitAfter | Self::SplitBefore)
    }

    /// Pane side index (`0` = unified or left/Before split pane, `1` = right/After split pane).
    pub(in crate::ui) const fn active_side(self) -> u8 {
        match self {
            Self::SplitAfter => 1,
            Self::Unified | Self::SplitBefore => 0,
        }
    }

    /// Pane filter for arrival highlight pulses (`None` = unified row, `Some(0|1)` = one split pane).
    pub(in crate::ui) const fn pulse_side(self) -> Option<u8> {
        match self {
            Self::Unified => None,
            Self::SplitAfter => Some(1),
            Self::SplitBefore => Some(0),
        }
    }

    pub(in crate::ui) fn step(self, dir: ViewStep) -> Self {
        let idx = Self::ALL.iter().position(|item| *item == self).unwrap_or(0);
        let len = Self::ALL.len();
        let next = match dir {
            ViewStep::Next => (idx + 1) % len,
            ViewStep::Prev => (idx + len - 1) % len,
        };
        Self::ALL[next]
    }
}

fn split_pane_nav_label(name: &str, role: &str, oid: &str) -> String {
    let short = crate::git::short_oid(oid);
    if short.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {role} {short}")
    }
}

pub(in crate::ui) use crate::shell::ComposerMode as SelectionAction;

impl SelectionAction {
    const fn annotation(self) -> Option<AnnotationKind> {
        match self {
            Self::Idle => None,
            Self::Ask => Some(AnnotationKind::Ai),
            Self::Review => Some(AnnotationKind::Review),
        }
    }

    const ALL: [Self; 3] = [Self::Idle, Self::Ask, Self::Review];
    pub(in crate::ui) const fn subtitle(self) -> &'static str {
        match self {
            Self::Idle => "Tab to annotate",
            Self::Ask => "A to ask",
            Self::Review => "C to comment",
        }
    }

    pub(in crate::ui) const fn step(self, dir: ViewStep) -> Self {
        match (self, dir) {
            (Self::Idle, ViewStep::Next) | (Self::Review, ViewStep::Prev) => Self::Ask,
            (Self::Ask, ViewStep::Next) | (Self::Idle, ViewStep::Prev) => Self::Review,
            _ => Self::Idle,
        }
    }
}

/// Direction of a `Tab` / `Shift+Tab` view cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ViewStep {
    Next,
    Prev,
}

/// Navigation key inputs handled by [`NavState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NavKey {
    Word,
    BackWord,
    LineStart,
    LineEnd,
    H,
    J,
    K,
    L,
    Tab,
    ShiftTab,
    V,
    Comment,
    Ask,
    Enter,
    Escape,
    NextFile,
    PrevFile,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Top,
    Bottom,
}

impl NavKey {
    /// Short keycap text shown on the HUD and live keystroke flash.
    pub(in crate::ui) const fn badge(self) -> &'static str {
        match self {
            Self::Word => "W",
            Self::BackWord => "B",
            Self::LineStart => "0",
            Self::LineEnd => "$",
            Self::H => "H",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::Tab => "TAB",
            Self::ShiftTab => "S-TAB",
            Self::V => "V",
            Self::Comment => "C",
            Self::Ask => "A",
            Self::Enter => "ENTER",
            Self::Escape => "ESC",
            Self::NextFile => "C-F",
            Self::PrevFile => "C-B",
            Self::HalfPageDown => "C-D",
            Self::HalfPageUp => "C-U",
            Self::PageDown => "PgDn",
            Self::PageUp => "PgUp",
            Self::Top => "gg",
            Self::Bottom => "G",
        }
    }
}

/// Whether the pointer is currently hovering the floating map (pauses auto-hide).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NavHover {
    Hovered,
    Away,
}

/// Where to land after opening a changed file via keyboard navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum FileLanding {
    Keep,
    FirstHunk,
    LastHunk,
}

/// Side effect the host (`ReviewApp` or a story) should apply after a navigation step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NavEffect {
    SelectBranch(String),
    SelectCommit(String),
    SelectCommitRange {
        anchor_oid: String,
        target_oid: String,
    },
    RestoreBranchCompare,
    OpenFile {
        path: String,
        landing: FileLanding,
    },
    SetZenDiffView {
        view: ZenDiffView,
        from_view: ZenDiffView,
        /// Source line carried across the layout switch so the viewport stays anchored.
        anchor_line: u32,
        focus_hunk: Option<usize>,
    },
    RevealHunk(usize),
    FocusLine(u32),
    /// Move the caret into the composer already shown for the visual line range.
    FocusComposer,
}

/// Borrowed branch entry passed to [`NavContext`] so the floating map shows
/// branch names alongside their total `+added −removed` diff counts against the base branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct BranchItem<'a> {
    pub(in crate::ui) name: &'a str,
    pub(in crate::ui) stat: FileStat,
}

/// Borrowed commit entry passed to [`NavContext`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct CommitItem<'a> {
    pub(in crate::ui) oid: &'a str,
    pub(in crate::ui) short_oid: &'a str,
    pub(in crate::ui) subject: &'a str,
}

/// Borrowed changed-file entry passed to [`NavContext`] so the floating map shows
/// file names alongside their `+added −removed` diff counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct FileItem<'a> {
    pub(in crate::ui) path: &'a str,
    pub(in crate::ui) stat: FileStat,
}

/// Borrowed change-region entry passed to [`NavContext`] so the floating map shows real
/// `file:line` labels instead of opaque indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct HunkItem<'a> {
    pub(in crate::ui) line: u32,
    pub(in crate::ui) summary: &'a str,
}

/// Borrowed snapshot of the open repository for one navigation step or paint.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct NavContext<'a> {
    pub(in crate::ui) project_name: &'a str,
    pub(in crate::ui) branches: &'a [BranchItem<'a>],
    pub(in crate::ui) active_branch: &'a str,
    pub(in crate::ui) commits: &'a [CommitItem<'a>],
    pub(in crate::ui) active_commit_oid: Option<&'a str>,
    pub(in crate::ui) files: &'a [FileItem<'a>],
    pub(in crate::ui) active_file: Option<&'a str>,
    pub(in crate::ui) hunks: &'a [HunkItem<'a>],
    pub(in crate::ui) active_hunk: Option<usize>,
    pub(in crate::ui) composer_target: Option<(ZenDiffView, u32, u32)>,
    pub(in crate::ui) line_text: &'a str,
    pub(in crate::ui) line_count: u32,
    pub(in crate::ui) active_line: u32,
    /// Visible line count of the active code viewport (used to size page and half-page jumps).
    pub(in crate::ui) page_lines: u32,
    /// Optional present-line neighbor window for partial/gapped diffs. `None` treats `1..=line_count`
    /// as contiguous (plain files and unit-test fixtures).
    pub(in crate::ui) line_window: Option<crate::diff::DiffLineWindow>,
    /// Commit shown in the split-left pane. Empty when that pane has no commit.
    pub(in crate::ui) split_left_oid: &'a str,
    /// Commit shown in the split-right pane. Empty when that pane has no commit.
    pub(in crate::ui) split_right_oid: &'a str,
}

impl NavContext<'_> {
    pub(in crate::ui) fn min_line(&self) -> u32 {
        self.line_window
            .map_or(1, |window| window.min_line)
            .clamp(1, self.line_count.max(1))
    }
}

/// Kind of animated spatial transition currently playing on the floating map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TransitionKind {
    LevelIn,
    LevelOut,
    SiblingNext,
    SiblingPrev,
    ViewSwitch(ViewStep),
}

/// Active transition progress passed to the floating map painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct TransitionView {
    pub(in crate::ui) kind: TransitionKind,
    /// Linear progress in `0.0..=1.0` (`0.0` at start, `1.0` settled).
    pub(in crate::ui) progress: f32,
    /// Eased progress in `0.0..=1.0` (`0.0` at start, `1.0` settled).
    pub(in crate::ui) eased: f32,
}

/// Active keystroke highlight state passed to the floating map painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct KeyFlashView {
    pub(in crate::ui) key: NavKey,
    /// Glow strength in `0.0..=1.0` (`1.0` at press, fading smoothly to `0.0`).
    pub(in crate::ui) intensity: f32,
}

/// One labeled node pill in the floating navigation map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct NavNodeLabel {
    pub(in crate::ui) title: String,
    pub(in crate::ui) detail: Option<String>,
    pub(in crate::ui) stat: Option<FileStat>,
    pub(in crate::ui) key_hint: Option<NavKey>,
}

/// One recessed view card peeking behind the active center card in vertical Z-space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct StackedViewTab {
    pub(in crate::ui) annotation: Option<AnnotationKind>,
    pub(in crate::ui) label: String,
    pub(in crate::ui) key: NavKey,
}

/// Vertical Z-space stack of views available at the current level.
///
/// `behind` is ordered front-to-back: `behind[0]` sits immediately behind the active card
/// (reached with `Tab`), and `behind[1]` peeks behind that (wrapping with `Shift+Tab`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ViewStack {
    pub(in crate::ui) annotation: Option<AnnotationKind>,
    pub(in crate::ui) current: String,
    /// Contextual metadata shown beside the active view title (such as active file and branch).
    pub(in crate::ui) context: Option<String>,
    pub(in crate::ui) behind: Vec<StackedViewTab>,
}

/// Whether one side of the floating map has additional items beyond the visible window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum EdgeOverflow {
    #[default]
    Exact,
    Clipped,
}

/// Edge-overflow markers used to draw edge fade masks on the four sides of the map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct MapOverflow {
    pub(in crate::ui) left: EdgeOverflow,
    pub(in crate::ui) right: EdgeOverflow,
    pub(in crate::ui) top: EdgeOverflow,
    pub(in crate::ui) bottom: EdgeOverflow,
}

/// Cross-file boundary marker that rolls smoothly along the 3D wheel drum between hunks
/// of the current file and an adjacent changed file.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct WheelBoundary {
    /// Fractional slot offset on the wheel (for example `+0.5` directly below the current item,
    /// `-0.5` directly above it).
    pub(in crate::ui) slot: f32,
    /// Compact path label drawn on the left side of the boundary rule (for example `…/next.rs`).
    pub(in crate::ui) path_label: String,
}

/// Position in the full navigable list, independent of the clipped wheel rows.
pub(in crate::ui) fn list_progress<T: TryInto<u32>>(index: T, count: T) -> Option<f32> {
    let index = index.try_into().ok()?;
    let count = count.try_into().ok()?;
    if count < 2 || index >= count {
        return None;
    }
    Some(narrow_f32(f64::from(index + 1) / f64::from(count)))
}

struct CenterColumn {
    above: Vec<NavNodeLabel>,
    more_above: bool,
    current: NavNodeLabel,
    below: Vec<NavNodeLabel>,
    more_below: bool,
    boundaries: Vec<WheelBoundary>,
    progress: Option<f32>,
}

impl CenterColumn {
    fn single(current: NavNodeLabel) -> Self {
        Self {
            above: Vec::new(),
            more_above: false,
            current,
            below: Vec::new(),
            more_below: false,
            boundaries: Vec::new(),
            progress: None,
        }
    }
}

/// Complete view model painted by [`super::show`].
#[derive(Clone, Debug)]
pub(in crate::ui) struct NavMapModel<'a> {
    pub(in crate::ui) anchor: egui::Rect,
    pub(in crate::ui) opacity: f32,
    pub(in crate::ui) ancestors: Vec<NavNodeLabel>,
    pub(in crate::ui) list_progress: Option<f32>,
    pub(in crate::ui) siblings_above: Vec<NavNodeLabel>,
    pub(in crate::ui) current: NavNodeLabel,
    pub(in crate::ui) siblings_below: Vec<NavNodeLabel>,
    pub(in crate::ui) wheel_boundaries: Vec<WheelBoundary>,
    pub(in crate::ui) view_stack: Option<ViewStack>,
    pub(in crate::ui) child: Option<NavNodeLabel>,
    pub(in crate::ui) overflow: MapOverflow,
    pub(in crate::ui) show_composer_hints: bool,
    pub(in crate::ui) extra_hint: Option<(NavKey, String)>,
    pub(in crate::ui) visual_banner: Option<String>,
    pub(in crate::ui) notice: Option<&'a str>,
    pub(in crate::ui) transition: Option<TransitionView>,
    pub(in crate::ui) key_flash: Option<KeyFlashView>,
}

#[derive(Clone, Copy, Debug)]
struct NavTransition {
    kind: TransitionKind,
    started_at: f64,
    duration: f64,
}

#[derive(Clone, Copy, Debug)]
struct KeyFlash {
    key: NavKey,
    started_at: f64,
}

/// Timing shared by the local and pull request wheels. Each wheel owns its current move.
#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct NavMotion {
    transition: Option<NavTransition>,
    key_flash: Option<KeyFlash>,
    /// Time of the last `J` or `K` during a wheel move.
    /// A new `J` or `K` in this time stops the move. The new row stays in the center.
    rapid_sibling_at: Option<f64>,
}

/// Persistent keyboard navigation state owned by the review window (or a story).
#[derive(Clone, Debug, Default)]
pub(in crate::ui) struct NavState {
    level: NavLevel,
    target_view: TargetView,
    file_view: ZenDiffView,
    selection_action: SelectionAction,
    line_cursor: u32,
    line_mode: LineMode,
    visual_anchor: Option<u32>,
    visual_commit_anchor: Option<String>,
    pending_g_at: Option<f64>,
    shown_at: Option<f64>,
    last_input_at: Option<f64>,
    motion: NavMotion,
    /// Keep the map visible while the user hovers over it.
    hovered_at: Option<f64>,
    /// Row from the last `J` or `K`.
    /// The wheel and the next key use this row until the session shows the same row.
    pending_branch: Option<String>,
    pending_commit: Option<String>,
    pending_file: Option<String>,
}

impl NavState {
    /// Creates fresh navigation state starting at the File level in Unified layout.
    pub(in crate::ui) fn new() -> Self {
        Self::default()
    }

    pub(in crate::ui) const fn level(&self) -> NavLevel {
        self.level
    }

    pub(in crate::ui) const fn target_view(&self) -> TargetView {
        self.target_view
    }

    pub(in crate::ui) const fn file_view(&self) -> ZenDiffView {
        self.file_view
    }

    /// Anchor commit OID while `V` visual commit-range mode is active at [`NavLevel::Target`].
    pub(in crate::ui) fn visual_commit_anchor(&self) -> Option<&str> {
        self.visual_commit_anchor.as_deref()
    }

    pub(in crate::ui) const fn selection_action(&self) -> SelectionAction {
        self.selection_action
    }

    /// Focused editors consume Tab themselves. Only replay a change the HUD hasn't seen.
    pub(in crate::ui) fn set_composer_mode(
        &mut self,
        mode: SelectionAction,
        key: Option<NavKey>,
        now: f64,
    ) {
        if self.selection_action == mode {
            return;
        }
        if self.visual_anchor.is_some() || self.level == NavLevel::Selection {
            let step = if let Some(key) = key {
                self.motion.flash(key, now);
                if key == NavKey::Tab {
                    ViewStep::Next
                } else {
                    ViewStep::Prev
                }
            } else if self.selection_action.step(ViewStep::Next) == mode {
                ViewStep::Next
            } else {
                ViewStep::Prev
            };
            self.reveal_at(now);
            self.motion
                .start_transition(TransitionKind::ViewSwitch(step), now);
        }
        self.selection_action = mode;
    }

    /// Points the visual line range at a mouse selection in the initial selection mode.
    pub(in crate::ui) fn adopt_line_selection(&mut self, start: u32, end: u32) {
        self.line_mode = LineMode::Lines;
        self.selection_action = SelectionAction::Idle;
        let start = start.max(1);
        let end = end.max(1);
        self.visual_anchor = Some(start.min(end));
        self.line_cursor = start.max(end);
        if !matches!(self.level, NavLevel::Line | NavLevel::Selection) {
            self.level = NavLevel::Line;
        }
    }

    /// Leave visual mode at the moving end of the range, even for backwards selections.
    pub(in crate::ui) fn finish_composing(&mut self) {
        self.selection_action = SelectionAction::Idle;
        if self.level == NavLevel::Hunk {
            self.line_cursor = 0;
        }
        self.visual_anchor = None;
        if self.level == NavLevel::Selection {
            self.level = NavLevel::Line;
        }
    }

    pub(in crate::ui) fn last_key_at(&self) -> Option<f64> {
        self.motion.key_flash.map(|flash| flash.started_at)
    }

    pub(in crate::ui) const fn line_cursor(&self) -> u32 {
        self.line_cursor
    }

    pub(in crate::ui) fn cursor(&self) -> Option<Cursor> {
        self.line_target()?;
        Some(Cursor {
            line: self.line_cursor,
            mode: self.line_mode,
            anchor: self.visual_anchor,
        })
    }

    pub(in crate::ui) fn free_form(&self) -> bool {
        self.level == NavLevel::Line && matches!(self.line_mode, LineMode::Free { .. })
    }

    fn switch_line_mode(&mut self, now: f64) {
        self.line_mode = if self.free_form() {
            LineMode::Lines
        } else {
            // Preserve the entire line selection, including a backwards moving end.
            let (anchor, preferred) = match self.visual_anchor {
                Some(n) if n > self.line_cursor => (usize::MAX, 0),
                Some(_) => (0, usize::MAX),
                None => (0, 0),
            };
            LineMode::Free { preferred, anchor }
        };
        self.selection_action = SelectionAction::Idle;
        self.motion
            .start_transition(TransitionKind::ViewSwitch(ViewStep::Next), now);
    }

    pub(in crate::ui) fn excerpt(
        &self,
        center: &crate::ui::Center,
    ) -> Option<crate::shell::Excerpt> {
        self.cursor()?.excerpt(center, self.file_view)
    }

    /// Inclusive ordered 1-based line range when visual line selection (`V`) or
    /// the Selection node is active.
    pub(in crate::ui) fn visual_line_range(&self) -> Option<(u32, u32)> {
        let anchor = self.visual_anchor?;
        let head = self.line_cursor.max(1);
        Some((anchor.min(head), anchor.max(head)))
    }

    /// A line shortcut uses the visual range or just the current cursor.
    pub(in crate::ui) fn line_target(&self) -> Option<(ZenDiffView, u32, u32)> {
        if !matches!(self.level, NavLevel::Line | NavLevel::Selection) || self.line_cursor == 0 {
            return None;
        }
        let (start, end) = self
            .visual_line_range()
            .unwrap_or((self.line_cursor, self.line_cursor));
        Some((self.file_view, start, end))
    }

    /// Resets transient selection and chord state when switching repositories or files.
    pub(in crate::ui) fn reset_file_cursor(&mut self, line: u32) {
        self.line_mode = LineMode::Lines;
        self.line_cursor = line.max(1);
        self.visual_anchor = None;
        self.pending_g_at = None;
        if self.level == NavLevel::Selection {
            self.level = NavLevel::Line;
        }
    }

    /// Clears the line cursor when switching to an empty diff side or freshly opened file.
    pub(in crate::ui) fn clear_file_cursor(&mut self) {
        self.line_mode = LineMode::Lines;
        self.line_cursor = 0;
        self.visual_anchor = None;
        self.pending_g_at = None;
        if self.level == NavLevel::Selection {
            self.level = NavLevel::Line;
        }
    }

    /// Updates the current line cursor without dropping an active visual selection.
    pub(in crate::ui) fn set_line_cursor(&mut self, line: u32) {
        self.line_cursor = line.max(1);
    }

    /// Records whether the pointer is over the floating map so auto-hide pauses on hover.
    pub(in crate::ui) fn set_hover(&mut self, hover: NavHover, now: f64) {
        match hover {
            NavHover::Hovered => {
                self.hovered_at = Some(now);
                if self.last_input_at.is_some() {
                    self.last_input_at = Some(now);
                }
            }
            NavHover::Away => {
                self.hovered_at = None;
            }
        }
    }

    /// Forces the HUD visible at `now` (used on Zen entry, mouse sync, and storybook fixtures).
    pub(in crate::ui) fn reveal_at(&mut self, now: f64) {
        self.shown_at = Some(now - AUTO_HIDE_FADE_IN_SECS);
        self.last_input_at = Some(now);
    }

    /// Sets the level/views directly for storybook snapshots and tests.
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn configure_for_story(
        &mut self,
        level: NavLevel,
        target_view: TargetView,
        file_view: ZenDiffView,
        selection_action: SelectionAction,
    ) {
        self.level = level;
        self.target_view = target_view;
        self.file_view = file_view;
        self.selection_action = selection_action;
    }

    /// Keeps the layout view aligned when the user clicks the Split/Unified button.
    pub(in crate::ui) const fn sync_diff_layout(&mut self, mode: crate::ui::DiffMode) {
        self.file_view = match (mode, self.file_view) {
            (crate::ui::DiffMode::Unified, _) => ZenDiffView::Unified,
            (crate::ui::DiffMode::Split, ZenDiffView::SplitBefore) => ZenDiffView::SplitBefore,
            (crate::ui::DiffMode::Split, _) => ZenDiffView::SplitAfter,
        };
    }

    /// Aligns the layout view with both `mode` and the active highlight `side` (`Some(0)` left,
    /// `Some(1)` or `None` right) so non-Zen jumps and restores never desync the Zen focus pane.
    pub(in crate::ui) const fn sync_diff_layout_for_side(
        &mut self,
        mode: crate::ui::DiffMode,
        side: Option<u8>,
    ) {
        self.file_view = match (mode, side) {
            (crate::ui::DiffMode::Unified, _) => ZenDiffView::Unified,
            (crate::ui::DiffMode::Split, Some(0)) => ZenDiffView::SplitBefore,
            (crate::ui::DiffMode::Split, _) => ZenDiffView::SplitAfter,
        };
    }

    /// Shows `branch` on the wheel until the session's review branch catches up.
    pub(in crate::ui) fn preview_branch(&mut self, branch: &str) {
        self.pending_branch = Some(branch.to_owned());
    }

    /// Shows `oid` on the commit wheel until that commit is the loaded selection.
    fn preview_commit(&mut self, oid: &str) {
        self.pending_commit = Some(oid.to_owned());
    }

    /// Shows `path` on the file wheel until that file is the one on screen.
    fn preview_file(&mut self, path: &str) {
        self.pending_file = Some(path.to_owned());
    }

    /// Drops a branch preview after the compare is cancelled or fails.
    pub(in crate::ui) fn clear_branch_preview(&mut self) {
        self.pending_branch = None;
    }

    /// Clears these rows when the load fails, when you cancel, or when a restore does not open the row.
    pub(in crate::ui) fn clear_list_cursors(&mut self) {
        self.pending_branch = None;
        self.pending_commit = None;
        self.pending_file = None;
    }

    /// Drops the preview once `active_branch` is the branch the wheel is already showing.
    pub(in crate::ui) fn settle_branch_preview(&mut self, active_branch: &str) {
        if self.pending_branch.as_deref() == Some(active_branch) {
            self.pending_branch = None;
        }
    }

    /// Clears the commit row when the session selects that commit.
    /// No commit clears the row only when no commit is selected.
    pub(in crate::ui) fn settle_commit_preview(&mut self, loaded_oid: Option<&str>) {
        if self.pending_commit.as_deref() == loaded_oid {
            self.pending_commit = None;
        }
    }

    /// Drops the file cursor once `path` is the file on screen.
    pub(in crate::ui) fn settle_file_preview(&mut self, path: &str) {
        if self.pending_file.as_deref() == Some(path) {
            self.pending_file = None;
        }
    }

    /// Syncs navigation state after a mouse-driven branch selection.
    pub(in crate::ui) fn sync_to_branch(&mut self) {
        self.line_mode = LineMode::Lines;
        self.level = NavLevel::Target;
        self.target_view = TargetView::Branches;
        self.visual_anchor = None;
        self.visual_commit_anchor = None;
        self.pending_g_at = None;
    }

    /// Syncs navigation state after a mouse-driven commit selection.
    pub(in crate::ui) fn sync_to_commit(&mut self) {
        self.line_mode = LineMode::Lines;
        self.level = NavLevel::Target;
        self.target_view = TargetView::Commits;
        self.visual_anchor = None;
        self.visual_commit_anchor = None;
        self.pending_g_at = None;
    }

    /// Syncs navigation state after a mouse-driven file or tab selection.
    pub(in crate::ui) fn sync_to_file(&mut self, line: Option<u32>) {
        self.line_mode = LineMode::Lines;
        self.level = NavLevel::File;
        self.visual_anchor = None;
        self.visual_commit_anchor = None;
        self.pending_g_at = None;
        self.line_cursor = line.map_or(0, |target_line| target_line.max(1));
    }

    /// A scope header targets a specific line, even when reached from a hunk.
    pub(in crate::ui) fn sync_to_scope_line(&mut self, line: u32) {
        self.level = NavLevel::Line;
        self.reset_file_cursor(line);
    }

    /// Syncs navigation state for hunk navigation.
    pub(in crate::ui) fn sync_to_hunk(&mut self, mode: crate::ui::DiffMode, side: Option<u8>) {
        self.line_mode = LineMode::Lines;
        self.level = NavLevel::Hunk;
        self.sync_diff_layout_for_side(mode, side);
        self.visual_anchor = None;
        self.visual_commit_anchor = None;
        self.pending_g_at = None;
        self.line_cursor = 0;
    }

    /// Clears transient visual selection and hides the floating HUD when leaving Zen mode.
    pub(in crate::ui) fn exit_zen(&mut self) {
        self.line_mode = LineMode::Lines;
        self.visual_anchor = None;
        self.visual_commit_anchor = None;
        self.pending_g_at = None;
        self.shown_at = None;
        self.last_input_at = None;
        self.hovered_at = None;
        self.motion = NavMotion::default();
        if self.level == NavLevel::Selection {
            self.level = NavLevel::Line;
        }
    }

    /// Sets a visual line range directly for storybook snapshots and tests.
    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn set_visual_range_for_story(&mut self, anchor: u32, head: u32) {
        self.visual_anchor = Some(anchor.max(1));
        self.line_cursor = head.max(1);
    }

    /// Handles a standalone `g` key on any list level: first press arms the chord,
    /// second triggers `Top` (`gg`).
    pub(in crate::ui) fn on_g_press(
        &mut self,
        ctx: &NavContext<'_>,
        now: f64,
    ) -> Option<NavEffect> {
        if self.level == NavLevel::Project {
            self.pending_g_at = None;
            return None;
        }
        if let Some(prev) = self.pending_g_at
            && now - prev <= GG_CHORD_SECS
        {
            self.pending_g_at = None;
            return self.on_key(NavKey::Top, ctx, now);
        }
        self.pending_g_at = Some(now);
        self.touch_hud(now);
        self.motion.flash(NavKey::Top, now);
        None
    }

    // A motion outside the editor starts from the head of the draft.
    fn release_editor_range(&mut self, key: NavKey) {
        if (self.level == NavLevel::Hunk && self.visual_anchor.is_some())
            || (self.free_form()
                && self.selection_action != SelectionAction::Idle
                && !matches!(
                    key,
                    NavKey::Comment
                        | NavKey::Ask
                        | NavKey::Enter
                        | NavKey::Escape
                        | NavKey::Tab
                        | NavKey::ShiftTab
                ))
        {
            self.finish_composing();
        }
    }

    /// Applies one navigation keystroke, updates animations and keystroke flash, and returns
    /// any host side effect to execute.
    pub(in crate::ui) fn on_key(
        &mut self,
        key: NavKey,
        ctx: &NavContext<'_>,
        now: f64,
    ) -> Option<NavEffect> {
        self.pending_g_at = None;
        self.touch_hud(now);
        self.motion.flash(key, now);
        self.release_editor_range(key);
        match key {
            NavKey::H
            | NavKey::L
            | NavKey::Word
            | NavKey::BackWord
            | NavKey::LineStart
            | NavKey::LineEnd
                if self.free_form() =>
            {
                if let LineMode::Free { preferred, .. } = &mut self.line_mode {
                    *preferred = super::free::horizontal(ctx.line_text, *preferred, key);
                }
                None
            }
            NavKey::Tab | NavKey::ShiftTab if self.level == NavLevel::Line => {
                if ctx.line_count > 0 {
                    self.sync_line_cursor(ctx);
                    self.switch_line_mode(now);
                }
                None
            }
            NavKey::Escape if self.free_form() && self.visual_anchor.is_none() => {
                self.switch_line_mode(now);
                None
            }
            NavKey::Enter if self.free_form() => None,
            NavKey::Word | NavKey::BackWord | NavKey::LineStart | NavKey::LineEnd => None,
            NavKey::H => self.step_left(ctx, now),
            NavKey::L => self.step_right(ctx, now),
            NavKey::J => self.step_sibling(SiblingDir::Next, ctx, now),
            NavKey::K => self.step_sibling(SiblingDir::Prev, ctx, now),
            NavKey::Tab => self.cycle_view(ViewStep::Next, ctx, now),
            NavKey::ShiftTab => self.cycle_view(ViewStep::Prev, ctx, now),
            NavKey::V => self.toggle_visual(ctx),
            NavKey::Comment | NavKey::Ask => {
                let (view, start, end) = self.composer_target(ctx)?;
                // Keep the anchor and head of a backwards selection intact.
                if self.visual_anchor.is_none() {
                    self.file_view = view;
                    self.freeze_column();
                    self.visual_anchor = Some(start);
                    self.line_cursor = end;
                }
                self.selection_action = if key == NavKey::Comment {
                    SelectionAction::Review
                } else {
                    SelectionAction::Ask
                };
                Some(NavEffect::FocusComposer)
            }
            NavKey::Enter => self.confirm(ctx, now),
            NavKey::Escape => self.cancel(ctx, now),
            NavKey::NextFile => {
                self.change_file(SiblingDir::Next, ctx, now, FileLanding::FirstHunk)
            }
            NavKey::PrevFile => {
                self.change_file(SiblingDir::Prev, ctx, now, FileLanding::FirstHunk)
            }
            NavKey::HalfPageDown => self.jump_list(ListJump::HalfPageDown, ctx, now),
            NavKey::HalfPageUp => self.jump_list(ListJump::HalfPageUp, ctx, now),
            NavKey::PageDown => self.jump_list(ListJump::PageDown, ctx, now),
            NavKey::PageUp => self.jump_list(ListJump::PageUp, ctx, now),
            NavKey::Top => self.jump_list(ListJump::Top, ctx, now),
            NavKey::Bottom => self.jump_list(ListJump::Bottom, ctx, now),
        }
    }

    /// Current HUD opacity in `0.0..=1.0`. `0.0` means completely hidden.
    pub(in crate::ui) fn opacity(&self, now: f64) -> f32 {
        let Some(last) = self.last_input_at else {
            return 0.0;
        };
        let fade_in = self.shown_at.map_or(1.0, |shown| {
            let elapsed = (now - shown).max(0.0);
            if AUTO_HIDE_FADE_IN_SECS <= 0.0 {
                1.0
            } else {
                ease_out_cubic(narrow_f32(
                    (elapsed / AUTO_HIDE_FADE_IN_SECS).clamp(0.0, 1.0),
                ))
            }
        });
        if self.hovered_at.is_some() {
            return fade_in;
        }
        let idle = (now - last).max(0.0);
        if idle <= AUTO_HIDE_HOLD_SECS {
            return fade_in;
        }
        let fade_elapsed = idle - AUTO_HIDE_HOLD_SECS;
        if fade_elapsed >= AUTO_HIDE_FADE_OUT_SECS {
            return 0.0;
        }
        let remain = 1.0 - narrow_f32((fade_elapsed / AUTO_HIDE_FADE_OUT_SECS).clamp(0.0, 1.0));
        (fade_in * ease_out_cubic(remain)).clamp(0.0, 1.0)
    }

    /// Whether the HUD is currently animating or waiting to auto-hide, so the host
    /// should keep repainting.
    pub(in crate::ui) fn needs_repaint(&self, now: f64) -> bool {
        if self.motion.transition_view(now).is_some() || self.motion.key_flash_view(now).is_some() {
            return true;
        }
        let opacity = self.opacity(now);
        opacity > 0.001
    }

    /// Builds the borrowed HUD view model for `now`, or `None` when completely faded out.
    pub(in crate::ui) fn model<'a>(
        &self,
        ctx: &NavContext<'_>,
        now: f64,
        anchor: egui::Rect,
        notice: Option<&'a str>,
    ) -> Option<NavMapModel<'a>> {
        self.model_with_opacity(ctx, now, anchor, notice, self.opacity(now))
    }

    /// PR lines share the outer navigation map's visibility, including while typing.
    pub(in crate::ui) fn model_with_opacity<'a>(
        &self,
        ctx: &NavContext<'_>,
        now: f64,
        anchor: egui::Rect,
        notice: Option<&'a str>,
        opacity: f32,
    ) -> Option<NavMapModel<'a>> {
        if opacity <= 0.001 {
            return None;
        }
        let all_ancestors = if self.free_form() {
            Vec::new()
        } else {
            self.ancestors_for(ctx)
        };
        let has_more_left = all_ancestors.len() > MAX_LEFT_ANCESTORS;
        let ancestors = if has_more_left {
            all_ancestors[all_ancestors.len() - MAX_LEFT_ANCESTORS..].to_vec()
        } else {
            all_ancestors
        };
        let column = self.center_column(ctx);
        let view_stack = self.view_stack(ctx);
        let (child, has_more_right) = self.child_preview(ctx);
        let extra_hint = self.extra_hint(ctx);
        let visual_banner = self.visual_banner();
        Some(NavMapModel {
            anchor,
            opacity,
            ancestors,
            list_progress: column.progress,
            siblings_above: column.above,
            current: column.current,
            siblings_below: column.below,
            wheel_boundaries: column.boundaries,
            view_stack,
            child,
            overflow: MapOverflow {
                left: if has_more_left {
                    EdgeOverflow::Clipped
                } else {
                    EdgeOverflow::Exact
                },
                right: if has_more_right {
                    EdgeOverflow::Clipped
                } else {
                    EdgeOverflow::Exact
                },
                top: if column.more_above {
                    EdgeOverflow::Clipped
                } else {
                    EdgeOverflow::Exact
                },
                bottom: if column.more_below {
                    EdgeOverflow::Clipped
                } else {
                    EdgeOverflow::Exact
                },
            },
            show_composer_hints: self.composer_target(ctx).is_some(),
            extra_hint,
            visual_banner,
            notice,
            transition: self.motion.transition_view(now),
            key_flash: self.motion.key_flash_view(now),
        })
    }

    fn touch_hud(&mut self, now: f64) {
        if self.opacity(now) <= 0.01 {
            self.shown_at = Some(now);
        }
        self.last_input_at = Some(now);
    }
}

impl NavMotion {
    pub(in crate::ui) fn flash(&mut self, key: NavKey, now: f64) {
        self.key_flash = Some(KeyFlash {
            key,
            started_at: now,
        });
    }

    pub(in crate::ui) fn start_transition(&mut self, kind: TransitionKind, now: f64) {
        let duration = match kind {
            TransitionKind::ViewSwitch(_) => VIEW_TRANSITION_SECS,
            TransitionKind::LevelIn | TransitionKind::LevelOut => LEVEL_TRANSITION_SECS,
            TransitionKind::SiblingNext | TransitionKind::SiblingPrev => MOVE_TRANSITION_SECS,
        };
        self.transition = Some(NavTransition {
            kind,
            started_at: now,
            duration,
        });
    }

    /// Moves the wheel for one `J` or `K`.
    /// If the next `J` or `K` occurs before the move ends, the move stops. The new row stays in the center.
    pub(in crate::ui) fn begin_sibling_motion(&mut self, kind: TransitionKind, now: f64) {
        let spring_still_running = self.transition.as_ref().is_some_and(|tr| {
            matches!(
                tr.kind,
                TransitionKind::SiblingNext | TransitionKind::SiblingPrev
            ) && now - tr.started_at < tr.duration
        });
        let inside_repeat = self
            .rapid_sibling_at
            .is_some_and(|at| now - at < MOVE_TRANSITION_SECS);
        if spring_still_running || inside_repeat {
            self.transition = None;
            self.rapid_sibling_at = Some(now);
            return;
        }
        self.rapid_sibling_at = None;
        self.start_transition(kind, now);
    }

    pub(in crate::ui) fn transition_view(&self, now: f64) -> Option<TransitionView> {
        let tr = self.transition?;
        let elapsed = (now - tr.started_at).max(0.0);
        if elapsed >= tr.duration {
            return None;
        }
        let raw = narrow_f32((elapsed / tr.duration).clamp(0.0, 1.0));
        Some(TransitionView {
            kind: tr.kind,
            progress: raw,
            eased: ease_out_cubic(raw),
        })
    }

    pub(in crate::ui) fn key_flash_view(&self, now: f64) -> Option<KeyFlashView> {
        let flash = self.key_flash?;
        let elapsed = (now - flash.started_at).max(0.0);
        if elapsed >= KEY_FLASH_SECS {
            return None;
        }
        let remain = 1.0 - narrow_f32((elapsed / KEY_FLASH_SECS).clamp(0.0, 1.0));
        Some(KeyFlashView {
            key: flash.key,
            intensity: remain * remain,
        })
    }
}

impl NavState {
    fn step_left(&mut self, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        let next = match self.level {
            NavLevel::Project => return None,
            NavLevel::Target => {
                self.visual_commit_anchor = None;
                NavLevel::Project
            }
            NavLevel::File | NavLevel::Hunk => NavLevel::Target,
            NavLevel::Line => {
                self.visual_anchor = None;
                if ctx.hunks.is_empty() {
                    NavLevel::File
                } else {
                    NavLevel::Hunk
                }
            }
            NavLevel::Selection => NavLevel::Line,
        };
        self.level = next;
        self.motion.start_transition(TransitionKind::LevelOut, now);
        None
    }

    fn step_right(&mut self, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        match self.level {
            NavLevel::Project => {
                self.level = NavLevel::Target;
                self.motion.start_transition(TransitionKind::LevelIn, now);
                None
            }
            NavLevel::Target => {
                if ctx.files.is_empty() {
                    return None;
                }
                self.visual_commit_anchor = None;
                self.level = NavLevel::Hunk;
                self.motion.start_transition(TransitionKind::LevelIn, now);
                let first = ctx.files.first()?;
                if self.shown_file(ctx) != Some(first.path) {
                    self.preview_file(first.path);
                    return Some(NavEffect::OpenFile {
                        path: first.path.to_owned(),
                        landing: FileLanding::FirstHunk,
                    });
                }
                (!ctx.hunks.is_empty()).then_some(NavEffect::RevealHunk(0))
            }
            NavLevel::File => {
                if self.shown_file(ctx).is_none() && ctx.files.is_empty() {
                    return None;
                }
                if ctx.hunks.is_empty() {
                    if ctx.line_count == 0 {
                        return None;
                    }
                    self.motion.start_transition(TransitionKind::LevelIn, now);
                    self.level = NavLevel::Line;
                    let line = self.sync_line_cursor(ctx);
                    Some(NavEffect::FocusLine(line))
                } else {
                    self.motion.start_transition(TransitionKind::LevelIn, now);
                    self.level = NavLevel::Hunk;
                    Some(NavEffect::RevealHunk(ctx.active_hunk.unwrap_or(0)))
                }
            }
            NavLevel::Hunk => {
                if ctx.line_count == 0 {
                    return None;
                }
                self.level = NavLevel::Line;
                self.motion.start_transition(TransitionKind::LevelIn, now);
                let line = Self::active_hunk_anchor_line(ctx);
                self.line_cursor = line;
                Some(NavEffect::FocusLine(line))
            }
            NavLevel::Line => {
                if self.visual_anchor.is_some() {
                    self.level = NavLevel::Selection;
                    self.motion.start_transition(TransitionKind::LevelIn, now);
                }
                None
            }
            NavLevel::Selection => Some(NavEffect::FocusComposer),
        }
    }

    fn step_sibling(
        &mut self,
        dir: SiblingDir,
        ctx: &NavContext<'_>,
        now: f64,
    ) -> Option<NavEffect> {
        let tr = match dir {
            SiblingDir::Next => TransitionKind::SiblingNext,
            SiblingDir::Prev => TransitionKind::SiblingPrev,
        };
        match self.level {
            NavLevel::Project => None,
            NavLevel::Target => match self.target_view {
                TargetView::Branches => {
                    let focus = self.shown_branch(ctx);
                    let next = step_slice(ctx.branches, |b| b.name == focus, dir)?;
                    self.preview_branch(next.name);
                    self.motion.begin_sibling_motion(tr, now);
                    Some(NavEffect::SelectBranch(next.name.to_owned()))
                }
                TargetView::Commits => {
                    let current_oid = self.shown_commit(ctx).unwrap_or("");
                    let next = step_slice(ctx.commits, |c| c.oid == current_oid, dir)?;
                    self.preview_commit(next.oid);
                    self.motion.begin_sibling_motion(tr, now);
                    if let Some(anchor_oid) = self.visual_commit_anchor.clone() {
                        Some(NavEffect::SelectCommitRange {
                            anchor_oid,
                            target_oid: next.oid.to_owned(),
                        })
                    } else {
                        Some(NavEffect::SelectCommit(next.oid.to_owned()))
                    }
                }
            },
            NavLevel::File => {
                let current = self.shown_file(ctx).unwrap_or("");
                let next = step_slice(ctx.files, |f| f.path == current, dir)?;
                self.preview_file(next.path);
                self.motion.begin_sibling_motion(tr, now);
                Some(NavEffect::OpenFile {
                    path: next.path.to_owned(),
                    landing: FileLanding::Keep,
                })
            }
            NavLevel::Hunk => self.step_hunk(dir, ctx, now, tr),
            NavLevel::Line => {
                let delta = match dir {
                    SiblingDir::Next => 1,
                    SiblingDir::Prev => -1,
                };
                self.move_lines_by(delta, ctx, now)
            }
            NavLevel::Selection => {
                let step = match dir {
                    SiblingDir::Next => ViewStep::Next,
                    SiblingDir::Prev => ViewStep::Prev,
                };
                self.selection_action = self.selection_action.step(step);
                self.motion.begin_sibling_motion(tr, now);
                None
            }
        }
    }

    fn step_hunk(
        &mut self,
        dir: SiblingDir,
        ctx: &NavContext<'_>,
        now: f64,
        tr: TransitionKind,
    ) -> Option<NavEffect> {
        // The session shows the previous file. `J` and `K` select a file.
        // They do not use the hunks of the open file.
        if !self.crossed_to_pending_file(ctx) {
            match dir {
                SiblingDir::Next => {
                    if !ctx.hunks.is_empty() {
                        let next_idx = ctx.active_hunk.map_or(0, |idx| idx + 1);
                        if next_idx < ctx.hunks.len() {
                            self.motion.begin_sibling_motion(tr, now);
                            return Some(NavEffect::RevealHunk(next_idx));
                        }
                    }
                }
                SiblingDir::Prev => {
                    if !ctx.hunks.is_empty()
                        && let Some(idx) = ctx.active_hunk
                        && idx > 0
                    {
                        self.motion.begin_sibling_motion(tr, now);
                        return Some(NavEffect::RevealHunk(idx - 1));
                    }
                }
            }
        }
        let landing = match dir {
            SiblingDir::Next => FileLanding::FirstHunk,
            SiblingDir::Prev => FileLanding::LastHunk,
        };
        self.change_file(dir, ctx, now, landing)
    }

    fn change_file(
        &mut self,
        dir: SiblingDir,
        ctx: &NavContext<'_>,
        now: f64,
        landing: FileLanding,
    ) -> Option<NavEffect> {
        let current = self.shown_file(ctx).unwrap_or("");
        let tr = match dir {
            SiblingDir::Next => TransitionKind::SiblingNext,
            SiblingDir::Prev => TransitionKind::SiblingPrev,
        };
        let next_file = step_slice(ctx.files, |f| f.path == current, dir)?;
        self.preview_file(next_file.path);
        self.motion.begin_sibling_motion(tr, now);
        Some(NavEffect::OpenFile {
            path: next_file.path.to_owned(),
            landing,
        })
    }

    fn active_hunk_anchor_line(ctx: &NavContext<'_>) -> u32 {
        let active_hunk = ctx.hunks.get(ctx.active_hunk.unwrap_or(0));
        let active_inside_hunk = active_hunk.is_some_and(|hunk| {
            if hunk.line == 0 || ctx.active_line < hunk.line {
                return false;
            }
            let dist = hunk.line.abs_diff(ctx.active_line);
            ctx.hunks
                .iter()
                .filter(|candidate| candidate.line > 0)
                .map(|candidate| candidate.line.abs_diff(ctx.active_line))
                .min()
                == Some(dist)
        });
        let raw = if active_inside_hunk {
            ctx.active_line
        } else {
            active_hunk
                .map(|hunk| hunk.line)
                .filter(|line| *line > 0)
                .unwrap_or_else(|| ctx.active_line.max(ctx.min_line()))
        };
        if ctx.line_count > 0 {
            raw.clamp(ctx.min_line(), ctx.line_count)
        } else {
            raw
        }
    }

    fn cycle_view(&mut self, step: ViewStep, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        if self.level == NavLevel::File {
            return None;
        }
        self.motion
            .start_transition(TransitionKind::ViewSwitch(step), now);
        match self.level {
            NavLevel::Project | NavLevel::File | NavLevel::Line => None,
            NavLevel::Target => {
                self.visual_commit_anchor = None;
                self.target_view = self.target_view.toggle();
                match self.target_view {
                    TargetView::Branches => {
                        self.pending_commit = None;
                        Some(NavEffect::RestoreBranchCompare)
                    }
                    TargetView::Commits => ctx.commits.first().map(|c| {
                        self.preview_commit(c.oid);
                        NavEffect::SelectCommit(c.oid.to_owned())
                    }),
                }
            }
            NavLevel::Hunk => {
                let from_view = self.file_view;
                let anchor_line = if ctx.line_count == 0 {
                    0
                } else {
                    Self::active_hunk_anchor_line(ctx)
                };
                self.file_view = self.file_view.step(step);
                self.visual_anchor = None;
                self.line_cursor = anchor_line;
                let focus_hunk = ctx
                    .active_hunk
                    .or_else(|| (!ctx.hunks.is_empty()).then_some(0));
                Some(NavEffect::SetZenDiffView {
                    view: self.file_view,
                    from_view,
                    anchor_line,
                    focus_hunk,
                })
            }
            NavLevel::Selection => {
                self.selection_action = self.selection_action.step(step);
                None
            }
        }
    }

    fn freeze_column(&mut self) {
        if let LineMode::Free { preferred, anchor } = &mut self.line_mode {
            *anchor = *preferred;
        }
    }

    fn toggle_visual(&mut self, ctx: &NavContext<'_>) -> Option<NavEffect> {
        match self.level {
            NavLevel::Target if self.target_view == TargetView::Commits => {
                let current_oid = self
                    .shown_commit(ctx)
                    .or_else(|| ctx.commits.first().map(|c| c.oid))?
                    .to_owned();
                if self.visual_commit_anchor.is_some() {
                    self.visual_commit_anchor = None;
                    Some(NavEffect::SelectCommit(current_oid))
                } else {
                    self.visual_commit_anchor = Some(current_oid.clone());
                    Some(NavEffect::SelectCommit(current_oid))
                }
            }
            NavLevel::Line => {
                if self.visual_anchor.is_some() {
                    self.visual_anchor = None;
                    None
                } else if ctx.line_count == 0 {
                    None
                } else {
                    let line = self.sync_line_cursor(ctx);
                    self.freeze_column();
                    self.visual_anchor = Some(line);
                    self.selection_action = SelectionAction::Idle;
                    Some(NavEffect::FocusLine(line))
                }
            }
            _ => None,
        }
    }

    fn confirm(&mut self, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        match self.level {
            NavLevel::Line
                if self.visual_anchor.is_some()
                    && self.selection_action != SelectionAction::Idle =>
            {
                Some(NavEffect::FocusComposer)
            }
            NavLevel::Selection => Some(NavEffect::FocusComposer),
            _ => self.step_right(ctx, now),
        }
    }

    fn cancel(&mut self, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        match self.level {
            NavLevel::Selection => {
                self.level = NavLevel::Line;
                self.motion.start_transition(TransitionKind::LevelOut, now);
                None
            }
            NavLevel::Line if self.visual_anchor.is_some() => {
                self.visual_anchor = None;
                None
            }
            NavLevel::Target if self.visual_commit_anchor.is_some() => {
                self.visual_commit_anchor = None;
                let oid = self
                    .shown_commit(ctx)
                    .or_else(|| ctx.commits.first().map(|c| c.oid))
                    .map(str::to_owned)?;
                self.preview_commit(&oid);
                Some(NavEffect::SelectCommit(oid))
            }
            _ => {
                // Dismiss HUD quickly on Escape when nothing modal is active.
                self.last_input_at = Some(now - AUTO_HIDE_HOLD_SECS - AUTO_HIDE_FADE_OUT_SECS);
                None
            }
        }
    }

    fn jump_list(&mut self, jump: ListJump, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        match self.level {
            NavLevel::Project => None,
            NavLevel::Target => match self.target_view {
                TargetView::Branches => {
                    let focus = self.shown_branch(ctx);
                    let current = ctx.branches.iter().position(|b| b.name == focus);
                    let target = jump_index(ctx.branches.len(), current, jump)?;
                    let tr = target.transition?;
                    let name = ctx.branches[target.index].name;
                    self.preview_branch(name);
                    self.motion.begin_sibling_motion(tr, now);
                    Some(NavEffect::SelectBranch(name.to_owned()))
                }
                TargetView::Commits => {
                    let current = self
                        .shown_commit(ctx)
                        .and_then(|oid| ctx.commits.iter().position(|c| c.oid == oid));
                    let target = jump_index(ctx.commits.len(), current, jump)?;
                    let tr = target.transition?;
                    let oid = ctx.commits[target.index].oid;
                    self.preview_commit(oid);
                    self.motion.begin_sibling_motion(tr, now);
                    let oid = oid.to_owned();
                    if let Some(anchor_oid) = self.visual_commit_anchor.clone() {
                        Some(NavEffect::SelectCommitRange {
                            anchor_oid,
                            target_oid: oid,
                        })
                    } else {
                        Some(NavEffect::SelectCommit(oid))
                    }
                }
            },
            NavLevel::File => {
                let current = self
                    .shown_file(ctx)
                    .and_then(|path| ctx.files.iter().position(|f| f.path == path));
                let target = jump_index(ctx.files.len(), current, jump)?;
                let tr = target.transition?;
                let path = ctx.files[target.index].path;
                self.preview_file(path);
                self.motion.begin_sibling_motion(tr, now);
                Some(NavEffect::OpenFile {
                    path: path.to_owned(),
                    landing: FileLanding::Keep,
                })
            }
            NavLevel::Hunk if self.crossed_to_pending_file(ctx) => {
                self.jump_pending_file(jump, ctx, now)
            }
            NavLevel::Hunk => {
                let target = jump_index(ctx.hunks.len(), ctx.active_hunk, jump)?;
                if let Some(tr) = target.transition {
                    self.motion.begin_sibling_motion(tr, now);
                }
                Some(NavEffect::RevealHunk(target.index))
            }
            NavLevel::Line => match jump {
                ListJump::Top => self.move_to_line(ctx.min_line(), ctx, now),
                ListJump::Bottom => self.move_to_line(ctx.line_count.max(1), ctx, now),
                ListJump::HalfPageDown => {
                    self.move_lines_by(line_half_page_step(ctx.page_lines), ctx, now)
                }
                ListJump::HalfPageUp => {
                    self.move_lines_by(-line_half_page_step(ctx.page_lines), ctx, now)
                }
                ListJump::PageDown => {
                    self.move_lines_by(line_full_page_step(ctx.page_lines), ctx, now)
                }
                ListJump::PageUp => {
                    self.move_lines_by(-line_full_page_step(ctx.page_lines), ctx, now)
                }
            },
            NavLevel::Selection => {
                let current = SelectionAction::ALL
                    .iter()
                    .position(|a| *a == self.selection_action);
                let target = jump_index(SelectionAction::ALL.len(), current, jump)?;
                if let Some(tr) = target.transition {
                    self.motion.begin_sibling_motion(tr, now);
                }
                self.selection_action = SelectionAction::ALL[target.index];
                None
            }
        }
    }

    /// Jumps between files. The open file is the previous file. Its hunks are not the target.
    fn jump_pending_file(
        &mut self,
        jump: ListJump,
        ctx: &NavContext<'_>,
        now: f64,
    ) -> Option<NavEffect> {
        let current = self
            .shown_file(ctx)
            .and_then(|path| ctx.files.iter().position(|f| f.path == path));
        let target = jump_index(ctx.files.len(), current, jump)?;
        let tr = target.transition?;
        let path = ctx.files[target.index].path;
        let landing = match jump {
            ListJump::Top | ListJump::HalfPageUp | ListJump::PageUp => FileLanding::LastHunk,
            ListJump::Bottom | ListJump::HalfPageDown | ListJump::PageDown => {
                FileLanding::FirstHunk
            }
        };
        self.preview_file(path);
        self.motion.begin_sibling_motion(tr, now);
        Some(NavEffect::OpenFile {
            path: path.to_owned(),
            landing,
        })
    }

    fn move_lines_by(&mut self, delta: i64, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        if self.level != NavLevel::Line || ctx.line_count == 0 {
            return None;
        }
        let min_line = ctx.min_line();
        let max_line = ctx.line_count;
        let current = i64::from(self.sync_line_cursor(ctx));
        let clamped = (current + delta).clamp(i64::from(min_line), i64::from(max_line));
        let target = u32::try_from(clamped).unwrap_or(max_line);
        self.move_to_line(target, ctx, now)
    }

    fn move_to_line(&mut self, target: u32, ctx: &NavContext<'_>, now: f64) -> Option<NavEffect> {
        if self.level != NavLevel::Line || ctx.line_count == 0 {
            return None;
        }
        let min_line = ctx.min_line();
        let max_line = ctx.line_count;
        let clamped = target.clamp(min_line, max_line);
        let prev = self.sync_line_cursor(ctx);
        if clamped != prev {
            let tr = if clamped > prev {
                TransitionKind::SiblingNext
            } else {
                TransitionKind::SiblingPrev
            };
            self.motion.begin_sibling_motion(tr, now);
        }
        self.line_cursor = clamped;
        Some(NavEffect::FocusLine(clamped))
    }

    fn sync_line_cursor(&mut self, ctx: &NavContext<'_>) -> u32 {
        let min_line = ctx.min_line();
        let max_line = ctx.line_count.max(min_line);
        let base = if self.line_cursor == 0 {
            ctx.active_line.max(min_line)
        } else {
            self.line_cursor
        };
        let clamped = base.clamp(min_line, max_line);
        self.line_cursor = clamped;
        clamped
    }

    fn target_label(&self, ctx: &NavContext<'_>) -> String {
        match self.target_view {
            TargetView::Branches => {
                let branch = self.shown_branch(ctx);
                if branch.is_empty() {
                    "Branches".to_owned()
                } else {
                    format!("PR {branch}")
                }
            }
            TargetView::Commits => {
                if let Some(oid) = self.shown_commit(ctx)
                    && let Some(commit) = ctx.commits.iter().find(|c| c.oid == oid)
                {
                    format!("{} {}", commit.short_oid, short_text(commit.subject, 22))
                } else if let Some(first) = ctx.commits.first() {
                    format!("{} {}", first.short_oid, short_text(first.subject, 22))
                } else {
                    "Commits".to_owned()
                }
            }
        }
    }

    fn ancestors_for(&self, ctx: &NavContext<'_>) -> Vec<NavNodeLabel> {
        let project = NavNodeLabel {
            title: short_text(ctx.project_name, 22),
            detail: Some("Project".to_owned()),
            stat: None,
            key_hint: None,
        };
        let target = NavNodeLabel {
            title: short_text(&self.target_label(ctx), 26),
            detail: Some(self.target_view.label().to_owned()),
            stat: None,
            key_hint: None,
        };
        let file_name = self.shown_file(ctx).map_or("No file", short_file_name);
        let mut chain = Vec::new();
        match self.level {
            NavLevel::Project => {}
            NavLevel::Target => {
                chain.push(project);
            }
            NavLevel::File | NavLevel::Hunk => {
                chain.push(project);
                chain.push(target);
            }
            NavLevel::Line => {
                chain.push(project);
                chain.push(target);

                let active_idx = ctx.active_hunk.unwrap_or(0);
                if let Some(hunk) = ctx.hunks.get(active_idx) {
                    chain.push(NavNodeLabel {
                        title: format_hunk_title(Some(file_name), hunk.line, active_idx),
                        detail: Some("hunk".to_owned()),
                        stat: None,
                        key_hint: None,
                    });
                }
            }
            NavLevel::Selection => {
                chain.push(project);
                chain.push(target);

                let range_text = self.visual_line_range().map_or_else(
                    || format!("L{}", self.line_cursor.max(1)),
                    |(s, e)| {
                        if s == e {
                            format!("L{s}")
                        } else {
                            format!("L{s}-L{e}")
                        }
                    },
                );
                chain.push(NavNodeLabel {
                    title: range_text,
                    detail: Some("selection".to_owned()),
                    stat: None,
                    key_hint: None,
                });
            }
        }
        if let Some(parent) = chain.last_mut() {
            parent.key_hint = Some(NavKey::H);
        }
        chain
    }

    fn center_column(&self, ctx: &NavContext<'_>) -> CenterColumn {
        match self.level {
            NavLevel::Project => CenterColumn::single(NavNodeLabel {
                title: short_text(ctx.project_name, 26),
                detail: Some("root".to_owned()),
                stat: None,
                key_hint: None,
            }),
            NavLevel::Target => match self.target_view {
                TargetView::Branches => {
                    let items: Vec<WindowItem> = ctx
                        .branches
                        .iter()
                        .map(|b| WindowItem::with_stat(format!("PR {}", b.name), None, b.stat))
                        .collect();
                    let focus = self.shown_branch(ctx);
                    let active = ctx
                        .branches
                        .iter()
                        .position(|b| b.name == focus)
                        .unwrap_or(0);
                    slice_window(&items, active, "No branches")
                }
                TargetView::Commits => {
                    let items: Vec<WindowItem> = ctx
                        .commits
                        .iter()
                        .map(|c| {
                            WindowItem::plain(
                                c.short_oid.to_owned(),
                                Some(short_text(c.subject, 24)),
                            )
                        })
                        .collect();
                    let active = self
                        .shown_commit(ctx)
                        .and_then(|oid| ctx.commits.iter().position(|c| c.oid == oid))
                        .unwrap_or(0);
                    slice_window(&items, active, "No commits")
                }
            },
            NavLevel::File => self.file_column(ctx),
            NavLevel::Hunk if self.crossed_to_pending_file(ctx) => self.file_column(ctx),
            NavLevel::Hunk => Self::center_hunks(ctx, self.shown_file(ctx)),
            NavLevel::Line => self.center_lines(ctx),
            NavLevel::Selection => {
                let items: Vec<WindowItem> = SelectionAction::ALL
                    .iter()
                    .map(|action| {
                        WindowItem::plain(
                            action.label().to_owned(),
                            Some(action.subtitle().to_owned()),
                        )
                    })
                    .collect();
                let active = SelectionAction::ALL
                    .iter()
                    .position(|a| *a == self.selection_action)
                    .unwrap_or(0);
                slice_window(&items, active, "No actions")
            }
        }
    }

    fn file_column(&self, ctx: &NavContext<'_>) -> CenterColumn {
        let items: Vec<WindowItem> = ctx
            .files
            .iter()
            .map(|file| {
                WindowItem::with_stat(
                    short_file_name(file.path).to_owned(),
                    parent_dir_hint(file.path),
                    file.stat,
                )
            })
            .collect();
        let active = self
            .shown_file(ctx)
            .and_then(|cur| ctx.files.iter().position(|f| f.path == cur))
            .unwrap_or(0);
        slice_window(&items, active, "No changed files")
    }

    fn center_hunks(ctx: &NavContext<'_>, file: Option<&str>) -> CenterColumn {
        let file_prefix = file.map(short_file_name);
        let items: Vec<WindowItem> = ctx
            .hunks
            .iter()
            .enumerate()
            .map(|(index, hunk)| {
                let title = format_hunk_title(file_prefix, hunk.line, index);
                let detail = (!hunk.summary.is_empty()).then(|| short_text(hunk.summary, 28));
                WindowItem::plain(title, detail)
            })
            .collect();
        let active = ctx.active_hunk.unwrap_or(0);
        let mut column = slice_window(&items, active, "No changes");
        if !column.more_above
            && column.above.len() < MAX_SIBLINGS_EACH_SIDE
            && let Some(prev) = step_slice(ctx.files, |f| Some(f.path) == file, SiblingDir::Prev)
        {
            let prev_slot =
                -narrow_f32(f64::from(u32::try_from(column.above.len()).unwrap_or(3))) - 0.5;
            column.boundaries.push(WheelBoundary {
                slot: prev_slot,
                path_label: compact_boundary_path(prev.path),
            });
            column.above.insert(
                0,
                NavNodeLabel {
                    title: short_file_name(prev.path).to_owned(),
                    detail: None,
                    stat: Some(prev.stat),
                    key_hint: column.above.is_empty().then_some(NavKey::K),
                },
            );
        }
        if !column.more_below
            && column.below.len() < MAX_SIBLINGS_EACH_SIDE
            && let Some(next) = step_slice(ctx.files, |f| Some(f.path) == file, SiblingDir::Next)
        {
            let next_slot =
                narrow_f32(f64::from(u32::try_from(column.below.len()).unwrap_or(3))) + 0.5;
            column.boundaries.push(WheelBoundary {
                slot: next_slot,
                path_label: compact_boundary_path(next.path),
            });
            column.below.push(NavNodeLabel {
                title: short_file_name(next.path).to_owned(),
                detail: None,
                stat: Some(next.stat),
                key_hint: column.below.is_empty().then_some(NavKey::J),
            });
        }
        column
    }

    fn center_lines(&self, ctx: &NavContext<'_>) -> CenterColumn {
        if ctx.line_count == 0 {
            let cur = NavNodeLabel {
                title: "No lines".to_owned(),
                detail: Some("empty side".to_owned()),
                stat: None,
                key_hint: None,
            };
            return CenterColumn::single(cur);
        }
        let file_prefix = ctx.active_file.map(short_file_name);
        let min_line = ctx.min_line();
        let max_line = ctx.line_count;
        let cur_line = if self.line_cursor == 0 {
            ctx.active_line.clamp(min_line, max_line)
        } else {
            self.line_cursor.clamp(min_line, max_line)
        };
        let line_label = |line: u32| {
            file_prefix.map_or_else(|| format!("line {line}"), |name| format!("{name}:{line}"))
        };
        let (above, more_above, below, more_below) = if let Some(window) = ctx.line_window {
            let above_slice = &window.above[..window.above_len];
            let above = above_slice
                .iter()
                .enumerate()
                .map(|(idx, &line)| NavNodeLabel {
                    title: line_label(line),
                    detail: None,
                    stat: None,
                    key_hint: (idx + 1 == above_slice.len()).then_some(NavKey::K),
                })
                .collect();
            let below_slice = &window.below[..window.below_len];
            let below = below_slice
                .iter()
                .enumerate()
                .map(|(idx, &line)| NavNodeLabel {
                    title: line_label(line),
                    detail: None,
                    stat: None,
                    key_hint: (idx == 0).then_some(NavKey::J),
                })
                .collect();
            (above, window.more_above, below, window.more_below)
        } else {
            let mut above = Vec::new();
            let start_above = cur_line.saturating_sub(3).max(min_line);
            for line in start_above..cur_line {
                above.push(NavNodeLabel {
                    title: line_label(line),
                    detail: None,
                    stat: None,
                    key_hint: (line + 1 == cur_line).then_some(NavKey::K),
                });
            }
            let mut below = Vec::new();
            let end_below = cur_line.saturating_add(3).min(max_line);
            for line in (cur_line + 1)..=end_below {
                below.push(NavNodeLabel {
                    title: line_label(line),
                    detail: None,
                    stat: None,
                    key_hint: (line == cur_line + 1).then_some(NavKey::J),
                });
            }
            (above, start_above > min_line, below, end_below < max_line)
        };
        let detail = self.visual_line_range().map_or_else(
            || format!("of {max_line} lines"),
            |(s, e)| format!("selected L{s}–L{e}"),
        );
        let cur = NavNodeLabel {
            title: line_label(cur_line),
            detail: Some(detail),
            stat: None,
            key_hint: None,
        };
        let progress = if let Some(window) = ctx.line_window {
            window
                .index
                .and_then(|index| list_progress(index, window.count))
        } else {
            list_progress(cur_line - 1, max_line)
        };
        CenterColumn {
            above,
            more_above,
            current: cur,
            below,
            more_below,
            boundaries: Vec::new(),
            progress,
        }
    }

    pub(in crate::ui) fn layout_stack(
        &self,
        context: Option<String>,
        left: &str,
        right: &str,
    ) -> ViewStack {
        let label = |view: ZenDiffView| view.nav_label(left, right);
        ViewStack {
            annotation: None,
            current: label(self.file_view),
            context,
            behind: vec![
                StackedViewTab {
                    annotation: None,
                    label: label(self.file_view.step(ViewStep::Next)),
                    key: NavKey::Tab,
                },
                StackedViewTab {
                    annotation: None,
                    label: label(self.file_view.step(ViewStep::Prev)),
                    key: NavKey::ShiftTab,
                },
            ],
        }
    }

    fn view_stack(&self, ctx: &NavContext<'_>) -> Option<ViewStack> {
        let context = self.view_stack_context(ctx);
        match self.level {
            NavLevel::Project => None,
            NavLevel::Target => Some(ViewStack {
                annotation: None,
                current: self.target_view.label().to_owned(),
                context,
                behind: vec![StackedViewTab {
                    annotation: None,
                    label: self.target_view.toggle().label().to_owned(),
                    key: NavKey::Tab,
                }],
            }),
            NavLevel::File => Some(ViewStack {
                annotation: None,
                current: "Files".into(),
                context,
                behind: vec![],
            }),
            NavLevel::Hunk | NavLevel::Line
                if self.visual_anchor.is_some()
                    && self.selection_action != SelectionAction::Idle =>
            {
                Some(Self::mode_stack(self.selection_action, context))
            }
            NavLevel::Line => {
                let (mode, next) = if self.free_form() {
                    ("Free-form", "Lines")
                } else {
                    ("Lines", "Free-form")
                };
                Some(ViewStack {
                    annotation: None,
                    current: mode.into(),
                    context,
                    behind: vec![StackedViewTab {
                        annotation: None,
                        label: next.into(),
                        key: NavKey::Tab,
                    }],
                })
            }
            NavLevel::Hunk => {
                Some(self.layout_stack(context, ctx.split_left_oid, ctx.split_right_oid))
            }
            NavLevel::Selection => Some(Self::mode_stack(self.selection_action, context)),
        }
    }

    pub(in crate::ui) fn mode_stack(mode: SelectionAction, context: Option<String>) -> ViewStack {
        let tab = |step, key| {
            let next = mode.step(step);
            StackedViewTab {
                annotation: next.annotation(),
                label: next.label().to_owned(),
                key,
            }
        };
        ViewStack {
            annotation: mode.annotation(),
            current: mode.label().to_owned(),
            context,
            behind: vec![
                tab(ViewStep::Next, NavKey::Tab),
                tab(ViewStep::Prev, NavKey::ShiftTab),
            ],
        }
    }

    fn view_stack_context(&self, ctx: &NavContext<'_>) -> Option<String> {
        match self.level {
            NavLevel::Project => None,
            NavLevel::Target => match self.target_view {
                TargetView::Branches => {
                    (!ctx.project_name.is_empty()).then(|| ctx.project_name.to_owned())
                }
                TargetView::Commits => {
                    if !ctx.active_branch.is_empty() {
                        Some(ctx.active_branch.to_owned())
                    } else if !ctx.project_name.is_empty() {
                        Some(ctx.project_name.to_owned())
                    } else {
                        None
                    }
                }
            },
            NavLevel::File | NavLevel::Hunk | NavLevel::Line | NavLevel::Selection => {
                let file_part = self
                    .shown_file(ctx)
                    .filter(|path| !path.is_empty())
                    .map(compact_context_path);
                let target_part = self.short_target_context(ctx);
                match (file_part, target_part) {
                    (Some(file), Some(target)) => Some(format!("{file} · {target}")),
                    (Some(file), None) => Some(file),
                    (None, Some(target)) => Some(target),
                    (None, None) => None,
                }
            }
        }
    }

    /// Use the key's branch when that branch is in the list. If not, use the session branch.
    fn shown_branch<'a>(&'a self, ctx: &'a NavContext<'_>) -> &'a str {
        self.pending_branch
            .as_deref()
            .filter(|name| ctx.branches.iter().any(|branch| branch.name == *name))
            .unwrap_or(ctx.active_branch)
    }

    /// Use the key's commit when that commit is in the list. If not, use the session commit.
    fn shown_commit<'a>(&'a self, ctx: &'a NavContext<'_>) -> Option<&'a str> {
        self.pending_commit
            .as_deref()
            .filter(|oid| ctx.commits.iter().any(|commit| commit.oid == *oid))
            .or(ctx.active_commit_oid)
    }

    /// Use the key's file when that file is in the list. If not, use the open file.
    fn shown_file<'a>(&'a self, ctx: &'a NavContext<'_>) -> Option<&'a str> {
        self.pending_file
            .as_deref()
            .filter(|path| ctx.files.iter().any(|file| file.path == *path))
            .or(ctx.active_file)
    }

    /// The key selected a file. The session has not opened that file.
    fn crossed_to_pending_file(&self, ctx: &NavContext<'_>) -> bool {
        self.pending_file.as_deref().is_some_and(|path| {
            ctx.active_file != Some(path) && ctx.files.iter().any(|file| file.path == path)
        })
    }

    fn short_target_context(&self, ctx: &NavContext<'_>) -> Option<String> {
        if self.target_view == TargetView::Commits
            && let Some(oid) = self.shown_commit(ctx)
            && let Some(commit) = ctx.commits.iter().find(|c| c.oid == oid)
            && !commit.short_oid.is_empty()
        {
            return Some(commit.short_oid.to_owned());
        }
        (!ctx.active_branch.is_empty()).then(|| ctx.active_branch.to_owned())
    }

    fn child_preview(&self, ctx: &NavContext<'_>) -> (Option<NavNodeLabel>, bool) {
        match self.level {
            NavLevel::Project => (
                Some(NavNodeLabel {
                    title: short_text(&self.target_label(ctx), 22),
                    detail: Some(self.target_view.label().to_owned()),
                    stat: None,
                    key_hint: Some(NavKey::L),
                }),
                !ctx.files.is_empty(),
            ),
            NavLevel::Target => {
                let shown = self.shown_file(ctx);
                let active_item = shown
                    .and_then(|cur| ctx.files.iter().find(|f| f.path == cur))
                    .or_else(|| ctx.files.first());
                let Some(file_path) = shown.or_else(|| active_item.map(|f| f.path)) else {
                    return (None, false);
                };
                (
                    Some(NavNodeLabel {
                        title: short_file_name(file_path).to_owned(),
                        detail: Some(format!("{} files", ctx.files.len())),
                        stat: active_item.map(|f| f.stat),
                        key_hint: Some(NavKey::L),
                    }),
                    true,
                )
            }
            NavLevel::File => self.file_child_preview(ctx),
            NavLevel::Hunk => {
                if ctx.line_count == 0 {
                    return (None, false);
                }
                let file_name = self.shown_file(ctx).map(short_file_name);
                let line = Self::active_hunk_anchor_line(ctx);
                let title = file_name
                    .map_or_else(|| format!("line {line}"), |name| format!("{name}:{line}"));
                (
                    Some(NavNodeLabel {
                        title,
                        detail: Some("lines".to_owned()),
                        stat: None,
                        key_hint: Some(NavKey::L),
                    }),
                    false,
                )
            }
            NavLevel::Line if self.free_form() => (None, false),
            NavLevel::Line
                if self.visual_anchor.is_some()
                    && self.selection_action == SelectionAction::Idle =>
            {
                (
                    Some(NavNodeLabel {
                        title: "Actions".into(),
                        detail: None,
                        stat: None,
                        key_hint: Some(NavKey::L),
                    }),
                    false,
                )
            }
            NavLevel::Line => {
                if self.visual_anchor.is_some() {
                    (
                        Some(NavNodeLabel {
                            title: self.selection_action.label().to_owned(),
                            detail: Some("write".to_owned()),
                            stat: None,
                            key_hint: Some(NavKey::Enter),
                        }),
                        false,
                    )
                } else {
                    (None, false)
                }
            }
            NavLevel::Selection => (
                Some(NavNodeLabel {
                    title: "Write".to_owned(),
                    detail: Some(self.selection_action.label().to_owned()),
                    stat: None,
                    key_hint: Some(NavKey::Enter),
                }),
                false,
            ),
        }
    }

    fn file_child_preview(&self, ctx: &NavContext<'_>) -> (Option<NavNodeLabel>, bool) {
        let shown = self.shown_file(ctx);
        if shown.is_none() && ctx.files.is_empty() {
            return (None, false);
        }
        let file_name = shown
            .or_else(|| ctx.files.first().map(|f| f.path))
            .map(short_file_name);
        if ctx.hunks.is_empty() {
            if ctx.line_count == 0 {
                return (None, false);
            }
            let line = if self.line_cursor == 0 {
                ctx.active_line.clamp(1, ctx.line_count)
            } else {
                self.line_cursor.clamp(1, ctx.line_count)
            };
            let title =
                file_name.map_or_else(|| format!("line {line}"), |name| format!("{name}:{line}"));
            (
                Some(NavNodeLabel {
                    title,
                    detail: Some("lines".to_owned()),
                    stat: None,
                    key_hint: Some(NavKey::L),
                }),
                false,
            )
        } else {
            let active = ctx.active_hunk.unwrap_or(0);
            let title = ctx.hunks.get(active).map_or_else(
                || "No changes".to_owned(),
                |hunk| format_hunk_title(file_name, hunk.line, active),
            );
            let detail = match ctx.hunks.len() {
                1 => Some("1 hunk".to_owned()),
                count => Some(format!("{count} hunks")),
            };
            (
                Some(NavNodeLabel {
                    title,
                    detail,
                    stat: None,
                    key_hint: Some(NavKey::L),
                }),
                true,
            )
        }
    }

    fn composer_target(&self, ctx: &NavContext<'_>) -> Option<(ZenDiffView, u32, u32)> {
        if self.crossed_to_pending_file(ctx) {
            return None;
        }
        // Switching to an empty split pane can leave the previous cursor unmapped.
        ctx.composer_target
            .filter(|&(_, _, end)| self.level == NavLevel::Hunk || end <= ctx.line_count)
    }

    fn extra_hint(&self, ctx: &NavContext<'_>) -> Option<(NavKey, String)> {
        match self.level {
            NavLevel::Target if self.target_view == TargetView::Commits => {
                if self.visual_commit_anchor.is_some() {
                    Some((NavKey::V, "cancel range".to_owned()))
                } else {
                    Some((NavKey::V, "select range".to_owned()))
                }
            }
            NavLevel::Hunk => Some((NavKey::NextFile, "next file · C-B previous".into())),
            NavLevel::Line => {
                if ctx.line_count == 0 {
                    None
                } else if self.visual_anchor.is_some() {
                    Some((NavKey::V, "clear selection".to_owned()))
                } else {
                    Some((
                        NavKey::V,
                        if self.free_form() {
                            "select text"
                        } else {
                            "select lines"
                        }
                        .to_owned(),
                    ))
                }
            }
            _ => None,
        }
    }

    fn visual_banner(&self) -> Option<String> {
        if self.level == NavLevel::Target
            && self.target_view == TargetView::Commits
            && self.visual_commit_anchor.is_some()
        {
            return Some("VISUAL COMMITS  ·  J/K extend  ·  L open diff  ·  ESC cancel".to_owned());
        }
        if self.free_form() {
            let label = if self.visual_anchor.is_some() {
                "VISUAL · Esc clear"
            } else {
                "Esc lines"
            };
            return Some(format!(
                "H/L character  ·  J/K line  ·  W/B word  ·  0/$ edges  ·  {label}"
            ));
        }
        let (start, end) = self.visual_line_range()?;
        let range = if start == end {
            format!("L{start}")
        } else {
            format!("L{start}–L{end}")
        };
        match self.level {
            NavLevel::Line => Some(format!(
                "VISUAL {range}  ·  J/K extend  ·  Tab free-form  ·  Esc clear"
            )),
            NavLevel::Selection => Some(format!(
                "SELECTED {range}  ·  {}  ·  TAB cycles  ·  ENTER writes  ·  H back",
                self.selection_action.label()
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum SiblingDir {
    Next,
    Prev,
}

#[derive(Clone, Copy)]
enum ListJump {
    Top,
    Bottom,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
}

fn line_half_page_step(page_lines: u32) -> i64 {
    let visible = if page_lines == 0 {
        DEFAULT_PAGE_LINES
    } else {
        page_lines
    };
    i64::from((visible / 2).max(1))
}

fn line_full_page_step(page_lines: u32) -> i64 {
    let visible = if page_lines == 0 {
        DEFAULT_PAGE_LINES
    } else {
        page_lines
    };
    let step = if visible > FULL_PAGE_OVERLAP_LINES {
        visible - FULL_PAGE_OVERLAP_LINES
    } else {
        visible.max(1)
    };
    i64::from(step)
}

#[derive(Clone, Copy)]
struct JumpTarget {
    index: usize,
    transition: Option<TransitionKind>,
}

fn jump_index(len: usize, current: Option<usize>, jump: ListJump) -> Option<JumpTarget> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let cur = current.map(|idx| idx.min(last));
    let target = match jump {
        ListJump::Top => 0,
        ListJump::Bottom => last,
        ListJump::HalfPageDown => {
            cur.map_or(0, |idx| idx.saturating_add(HALF_PAGE_ITEMS).min(last))
        }
        ListJump::HalfPageUp => cur.map_or(last, |idx| idx.saturating_sub(HALF_PAGE_ITEMS)),
        ListJump::PageDown => cur.map_or(0, |idx| idx.saturating_add(FULL_PAGE_ITEMS).min(last)),
        ListJump::PageUp => cur.map_or(last, |idx| idx.saturating_sub(FULL_PAGE_ITEMS)),
    };
    let transition = match cur {
        Some(idx) if target > idx => Some(TransitionKind::SiblingNext),
        Some(idx) if target < idx => Some(TransitionKind::SiblingPrev),
        Some(_) => None,
        None => Some(match jump {
            ListJump::Top | ListJump::HalfPageUp | ListJump::PageUp => TransitionKind::SiblingPrev,
            ListJump::Bottom | ListJump::HalfPageDown | ListJump::PageDown => {
                TransitionKind::SiblingNext
            }
        }),
    };
    Some(JumpTarget {
        index: target,
        transition,
    })
}

fn step_slice<T>(items: &[T], is_current: impl Fn(&T) -> bool, dir: SiblingDir) -> Option<&T> {
    if items.is_empty() {
        return None;
    }
    let idx = items.iter().position(is_current);
    match (idx, dir) {
        (Some(i), SiblingDir::Next) if i + 1 < items.len() => items.get(i + 1),
        (Some(i), SiblingDir::Prev) if i > 0 => items.get(i - 1),
        (None, SiblingDir::Next) => items.first(),
        (None, SiblingDir::Prev) => items.last(),
        _ => None,
    }
}

struct WindowItem {
    title: String,
    detail: Option<String>,
    stat: Option<FileStat>,
}

impl WindowItem {
    fn plain(title: String, detail: Option<String>) -> Self {
        Self {
            title,
            detail,
            stat: None,
        }
    }

    fn with_stat(title: String, detail: Option<String>, stat: FileStat) -> Self {
        Self {
            title,
            detail,
            stat: Some(stat),
        }
    }
}

fn slice_window(items: &[WindowItem], active: usize, empty_label: &str) -> CenterColumn {
    if items.is_empty() {
        return CenterColumn::single(NavNodeLabel {
            title: empty_label.to_owned(),
            detail: None,
            stat: None,
            key_hint: None,
        });
    }
    let active = active.min(items.len() - 1);
    let start = active.saturating_sub(MAX_SIBLINGS_EACH_SIDE);
    let end = (active + MAX_SIBLINGS_EACH_SIDE + 1).min(items.len());
    let mut above = Vec::new();
    for (idx, item) in items[start..active].iter().enumerate() {
        let abs = start + idx;
        above.push(NavNodeLabel {
            title: item.title.clone(),
            detail: item.detail.clone(),
            stat: item.stat,
            key_hint: (abs + 1 == active).then_some(NavKey::K),
        });
    }
    let current = NavNodeLabel {
        title: items[active].title.clone(),
        detail: items[active].detail.clone(),
        stat: items[active].stat,
        key_hint: None,
    };
    let mut below = Vec::new();
    for (idx, item) in items[(active + 1)..end].iter().enumerate() {
        let abs = active + 1 + idx;
        below.push(NavNodeLabel {
            title: item.title.clone(),
            detail: item.detail.clone(),
            stat: item.stat,
            key_hint: (abs == active + 1).then_some(NavKey::J),
        });
    }
    CenterColumn {
        above,
        more_above: start > 0,
        current,
        below,
        more_below: end < items.len(),
        boundaries: Vec::new(),
        progress: list_progress(active, items.len()),
    }
}

fn short_file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Keeps at most the last two path segments (for example `nav/state.rs` or `src/main.rs`)
/// so the view-stack header disambiguates files like `mod.rs` while leaving room for the branch.
fn compact_context_path(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let Some(file) = parts.next() else {
        return path.to_owned();
    };
    match parts.next() {
        Some(parent) if !parent.is_empty() => format!("{parent}/{file}"),
        _ => file.to_owned(),
    }
}

/// Formats a cross-file wheel boundary path on the left side of the divider line:
/// top-level files stay as `Cargo.toml`, single-dir paths stay as `src/next.rs`,
/// and deeper paths compact to `…/next.rs`.
fn compact_boundary_path(path: &str) -> String {
    let slash_count = path.matches('/').count();
    if slash_count >= 2 {
        format!("…/{}", short_file_name(path))
    } else {
        path.to_owned()
    }
}

fn parent_dir_hint(path: &str) -> Option<String> {
    let (dir, _) = path.rsplit_once('/')?;
    if dir.is_empty() {
        None
    } else {
        Some(short_text(dir, 20))
    }
}

fn short_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn format_hunk_title(file_name: Option<&str>, line: u32, index: usize) -> String {
    if line == 0 {
        return format!("hunk {}", index + 1);
    }
    file_name.map_or_else(|| format!("line {line}"), |name| format!("{name}:{line}"))
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = (1.0 - t).clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[cfg(test)]
mod tests {
    use super::AUTO_HIDE_FADE_IN_SECS;
    use super::AUTO_HIDE_FADE_OUT_SECS;
    use super::AUTO_HIDE_HOLD_SECS;
    use super::BranchItem;
    use super::CommitItem;
    use super::DEFAULT_PAGE_LINES;
    use super::FileItem;
    use super::FileLanding;
    use super::FileStat;
    use super::HunkItem;
    use super::KEY_FLASH_SECS;
    use super::NavContext;
    use super::NavEffect;
    use super::NavHover;
    use super::NavKey;
    use super::NavLevel;
    use super::NavState;
    use super::SelectionAction;
    use super::TargetView;
    use super::ZenDiffView;

    const SAMPLE_HUNKS: [HunkItem<'static>; 2] = [
        HunkItem {
            line: 31,
            summary: "fn main()",
        },
        HunkItem {
            line: 84,
            summary: "fn run()",
        },
    ];

    fn plain_branches<'a>(names: &[&'a str]) -> Vec<BranchItem<'a>> {
        names
            .iter()
            .map(|name| BranchItem {
                name,
                stat: FileStat::Unknown,
            })
            .collect()
    }

    fn plain_files<'a>(paths: &[&'a str]) -> Vec<FileItem<'a>> {
        paths
            .iter()
            .map(|path| FileItem {
                path,
                stat: FileStat::Unknown,
            })
            .collect()
    }

    fn sample_ctx<'a>(
        branches: &'a [BranchItem<'a>],
        commits: &'a [CommitItem<'a>],
        files: &'a [FileItem<'a>],
    ) -> NavContext<'a> {
        NavContext {
            project_name: "reviewable",
            branches,
            active_branch: "add-vim-like-nav",
            commits,
            active_commit_oid: Some("abcdef1234567"),
            files,
            active_file: Some("src/main.rs"),
            hunks: &SAMPLE_HUNKS,
            active_hunk: Some(0),
            composer_target: None,
            line_count: 120,
            active_line: 10,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            split_right_oid: "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbb",
        }
    }

    #[test]
    fn levels_move_horizontally_and_siblings_move_vertically() {
        let branches = plain_branches(&["add-vim-like-nav", "master"]);
        let commits = vec![CommitItem {
            oid: "abcdef1234567",
            short_oid: "abcdef1",
            subject: "Add nav",
        }];
        let files = plain_files(&["src/lib.rs", "src/main.rs", "src/nav.rs"]);
        let mut ctx = sample_ctx(&branches, &commits, &files);
        let mut nav = NavState::new();
        assert_eq!(nav.level(), NavLevel::File, "starts at File level");

        // H steps out to Target, then Project.
        assert_eq!(nav.on_key(NavKey::H, &ctx, 1.0), None);
        assert_eq!(nav.level(), NavLevel::Target);
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.1),
            Some(NavEffect::SelectBranch("master".to_owned()))
        );
        assert_eq!(nav.on_key(NavKey::H, &ctx, 1.2), None);
        assert_eq!(nav.level(), NavLevel::Project);
        // Further H at root is a no-op.
        assert_eq!(nav.on_key(NavKey::H, &ctx, 1.3), None);
        assert_eq!(nav.level(), NavLevel::Project);

        // L drills back in: Project -> Target -> Hunk -> Line.
        assert_eq!(nav.on_key(NavKey::L, &ctx, 1.4), None);
        assert_eq!(nav.level(), NavLevel::Target);
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.5),
            Some(NavEffect::OpenFile {
                path: "src/lib.rs".into(),
                landing: FileLanding::FirstHunk
            })
        );
        assert_eq!(nav.level(), NavLevel::Hunk);
        ctx.active_file = Some("src/lib.rs");
        nav.settle_file_preview("src/lib.rs");
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.8),
            Some(NavEffect::FocusLine(31))
        );
        assert_eq!(nav.level(), NavLevel::Line);
        assert_eq!(nav.on_key(NavKey::H, &ctx, 1.9), None);
        assert_eq!(nav.level(), NavLevel::Hunk);
    }

    #[test]
    fn file_shortcuts_skip_remaining_hunks_and_land_on_the_first_change() {
        let files = plain_files(&["src/main.rs", "src/next.rs"]);
        let mut ctx = sample_ctx(&[], &[], &files);
        let mut nav = NavState::new();
        nav.sync_to_commit();
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.),
            Some(NavEffect::RevealHunk(0))
        );
        assert_eq!(nav.level(), NavLevel::Hunk);
        assert_eq!(nav.on_key(NavKey::PrevFile, &ctx, 1.1), None);
        assert_eq!(
            nav.on_key(NavKey::NextFile, &ctx, 1.2),
            Some(NavEffect::OpenFile {
                path: "src/next.rs".into(),
                landing: FileLanding::FirstHunk
            })
        );
        ctx.active_file = Some("src/next.rs");
        nav.settle_file_preview("src/next.rs");
        assert_eq!(nav.on_key(NavKey::NextFile, &ctx, 1.3), None);
        assert_eq!(
            nav.on_key(NavKey::PrevFile, &ctx, 1.4),
            Some(NavEffect::OpenFile {
                path: "src/main.rs".into(),
                landing: FileLanding::FirstHunk
            })
        );
        nav.on_key(NavKey::H, &ctx, 1.5);
        assert_eq!(nav.level(), NavLevel::Target);
    }

    #[test]
    fn hunk_view_crosses_file_boundaries_on_j_and_k() {
        let branches = plain_branches(&["add-vim-like-nav"]);
        let files = plain_files(&["src/a.rs", "src/main.rs", "src/z.rs"]);
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.active_hunk = Some(1);
        let mut nav = NavState::new();
        nav.on_key(NavKey::L, &ctx, 1.0);
        assert_eq!(nav.level(), NavLevel::Hunk);

        // At last hunk (1 of 2), J jumps to next file's first hunk.
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.1),
            Some(NavEffect::OpenFile {
                path: "src/z.rs".to_owned(),
                landing: FileLanding::FirstHunk,
            })
        );
        // The loaded file is still main.rs. The next key steps from z.rs.
        assert_eq!(
            nav.on_key(NavKey::K, &ctx, 1.16),
            Some(NavEffect::OpenFile {
                path: "src/main.rs".to_owned(),
                landing: FileLanding::LastHunk,
            })
        );

        // At first hunk (0 of 2), K jumps to the previous file's last hunk.
        ctx.active_hunk = Some(0);
        let mut at_first = NavState::new();
        at_first.on_key(NavKey::L, &ctx, 2.0);
        assert_eq!(
            at_first.on_key(NavKey::K, &ctx, 2.1),
            Some(NavEffect::OpenFile {
                path: "src/a.rs".to_owned(),
                landing: FileLanding::LastHunk,
            })
        );
    }

    #[test]
    fn only_hunks_offer_diff_layouts() {
        let files = plain_files(&["src/main.rs"]);
        let ctx = sample_ctx(&[], &[], &files);
        let mut nav = NavState::new();
        for key in [NavKey::Tab, NavKey::ShiftTab] {
            assert_eq!(nav.on_key(key, &ctx, 0.1), None);
            assert_eq!(nav.file_view(), ZenDiffView::Unified);
        }
        nav.on_key(NavKey::L, &ctx, 0.2);
        nav.on_key(NavKey::ShiftTab, &ctx, 0.3);
        assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);
        nav.on_key(NavKey::L, &ctx, 0.4);
        for key in [NavKey::Tab, NavKey::ShiftTab] {
            for (mode, next) in [("Lines", "Free-form"), ("Free-form", "Lines")] {
                let stack = nav.view_stack(&ctx).unwrap();
                assert_eq!(stack.current, mode);
                assert_eq!(stack.behind.len(), 1);
                assert_eq!(stack.behind[0].label, next);
                assert_eq!(nav.on_key(key, &ctx, 0.5), None);
                assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);
                assert_eq!(nav.free_form(), next == "Free-form");
            }
        }
    }

    #[test]
    fn tab_switches_branches_commits_and_three_layout_views() {
        let branches = plain_branches(&["add-vim-like-nav"]);
        let commits = vec![CommitItem {
            oid: "abcdef1234567",
            short_oid: "abcdef1",
            subject: "Add nav",
        }];
        let files = plain_files(&["src/main.rs"]);
        let ctx = sample_ctx(&branches, &commits, &files);
        let mut nav = NavState::new();

        // At Target level: Branches <-> Commits.
        nav.on_key(NavKey::H, &ctx, 1.0);
        assert_eq!(nav.target_view(), TargetView::Branches);
        assert_eq!(
            nav.on_key(NavKey::Tab, &ctx, 1.1),
            Some(NavEffect::SelectCommit("abcdef1234567".to_owned()))
        );
        assert_eq!(nav.target_view(), TargetView::Commits);
        assert_eq!(
            nav.on_key(NavKey::Tab, &ctx, 1.2),
            Some(NavEffect::RestoreBranchCompare)
        );
        assert_eq!(nav.target_view(), TargetView::Branches);

        // At Hunk level: Unified (default) -> Split right -> Split left -> Unified,
        // and Shift+Tab wraps backward from Unified directly to Split left.
        nav.on_key(NavKey::L, &ctx, 1.3);
        assert_eq!(nav.file_view(), ZenDiffView::Unified);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let model = nav.model(&ctx, 1.3, rect, None).unwrap();
        assert_eq!(model.child.as_ref().unwrap().title, "main.rs:31");
        let stack = model.view_stack.unwrap();
        assert_eq!(stack.current, "Unified");
        assert_eq!(stack.behind.len(), 2);
        assert_eq!(stack.behind[0].label, "Split right · After 2222222");
        assert_eq!(stack.behind[0].key, NavKey::Tab);
        assert_eq!(stack.behind[1].label, "Split left · Before 1111111");
        assert_eq!(stack.behind[1].key, NavKey::ShiftTab);

        assert_eq!(
            nav.on_key(NavKey::Tab, &ctx, 1.4),
            Some(NavEffect::SetZenDiffView {
                view: ZenDiffView::SplitAfter,
                from_view: ZenDiffView::Unified,
                anchor_line: 31,
                focus_hunk: Some(0),
            })
        );
        assert_eq!(nav.file_view(), ZenDiffView::SplitAfter);

        assert_eq!(
            nav.on_key(NavKey::Tab, &ctx, 1.5),
            Some(NavEffect::SetZenDiffView {
                view: ZenDiffView::SplitBefore,
                from_view: ZenDiffView::SplitAfter,
                anchor_line: 31,
                focus_hunk: Some(0),
            })
        );
        assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);

        // Wrap forward back to Unified, then Shift+Tab straight back to Split left.
        nav.on_key(NavKey::Tab, &ctx, 1.6);
        assert_eq!(nav.file_view(), ZenDiffView::Unified);
        nav.on_key(NavKey::ShiftTab, &ctx, 1.7);
        assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);
        let left_model = nav.model(&ctx, 1.7, rect, None).unwrap();
        assert_eq!(
            left_model.view_stack.unwrap().current,
            "Split left · Before 1111111"
        );
        // A pane with no commit keeps the plain view name.
        let mut bare = ctx;
        bare.split_left_oid = "";
        bare.split_right_oid = "";
        let bare_model = nav.model(&bare, 1.7, rect, None).unwrap();
        assert_eq!(bare_model.view_stack.unwrap().current, "Split left");
        assert_eq!(nav.level(), NavLevel::Hunk);
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.9),
            Some(NavEffect::FocusLine(31))
        );
        assert_eq!(nav.level(), NavLevel::Line);
        assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);
        let line_stack = nav
            .model(&ctx, 1.9, rect, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(line_stack.current, "Lines");
        assert_eq!(line_stack.behind[0].label, "Free-form");
        assert_eq!(line_stack.behind.len(), 1);
    }

    #[test]
    fn visual_commit_range_selection_in_commits_view() {
        let branches = plain_branches(&["main"]);
        let commits = vec![
            CommitItem {
                oid: "c3",
                short_oid: "c3",
                subject: "Newest",
            },
            CommitItem {
                oid: "c2",
                short_oid: "c2",
                subject: "Middle",
            },
            CommitItem {
                oid: "c1",
                short_oid: "c1",
                subject: "Oldest",
            },
        ];
        let files = plain_files(&["src/main.rs"]);
        let mut ctx = sample_ctx(&branches, &commits, &files);
        ctx.active_commit_oid = Some("c3");
        let mut nav = NavState::new();

        // Step out to Target, switch to Commits, press V to anchor c3.
        nav.on_key(NavKey::H, &ctx, 1.0);
        nav.on_key(NavKey::Tab, &ctx, 1.1);
        assert_eq!(nav.target_view(), TargetView::Commits);
        assert_eq!(
            nav.on_key(NavKey::V, &ctx, 1.2),
            Some(NavEffect::SelectCommit("c3".to_owned()))
        );
        assert_eq!(nav.visual_commit_anchor(), Some("c3"));

        // J extends range to c3..c2.
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.3),
            Some(NavEffect::SelectCommitRange {
                anchor_oid: "c3".to_owned(),
                target_oid: "c2".to_owned(),
            })
        );
        ctx.active_commit_oid = Some("c2");

        // J again extends range to c3..c1.
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.4),
            Some(NavEffect::SelectCommitRange {
                anchor_oid: "c3".to_owned(),
                target_oid: "c1".to_owned(),
            })
        );

        // L confirms range and drills straight into changed files, clearing transient anchor.
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.5),
            Some(NavEffect::RevealHunk(0))
        );
        assert_eq!(nav.level(), NavLevel::Hunk);
        assert_eq!(nav.visual_commit_anchor(), None);
    }

    #[test]
    fn zen_line_actions_ignore_a_cursor_left_on_an_empty_split_side() {
        let mut ctx = sample_ctx(&[], &[], &[]);
        let mut nav = NavState::new();
        nav.adopt_line_selection(3, 3);
        nav.finish_composing();
        nav.sync_diff_layout_for_side(crate::ui::DiffMode::Split, Some(0));
        assert_eq!(nav.file_view(), ZenDiffView::SplitBefore);
        ctx.line_count = 0;
        ctx.composer_target = nav.line_target();
        assert_eq!(nav.on_key(NavKey::Ask, &ctx, 1.1), None);
        assert_eq!(nav.visual_line_range(), None);
    }

    #[test]
    fn visual_line_selection_enters_selection_node_and_cycles_actions() {
        let branches = plain_branches(&["add-vim-like-nav"]);
        let files = plain_files(&["src/main.rs"]);
        let ctx = sample_ctx(&branches, &[], &files);
        let mut nav = NavState::new();

        // L enters Hunk, L enters Line (carrying active hunk's line 31 as the starting cursor).
        nav.on_key(NavKey::L, &ctx, 1.0);
        assert_eq!(nav.level(), NavLevel::Hunk);
        nav.on_key(NavKey::L, &ctx, 1.1);
        assert_eq!(nav.level(), NavLevel::Line);
        assert_eq!(nav.line_cursor(), 31);

        // V starts visual line mode, J twice selects 31..=33, L enters Selection.
        nav.on_key(NavKey::V, &ctx, 1.2);
        nav.on_key(NavKey::J, &ctx, 1.3);
        nav.on_key(NavKey::J, &ctx, 1.4);
        assert_eq!(nav.visual_line_range(), Some((31, 33)));

        // Tab changes granularity without opening an editor or moving the head.
        assert_eq!(nav.on_key(NavKey::Tab, &ctx, 1.5), None);
        assert!(nav.free_form());
        assert_eq!(nav.selection_action(), SelectionAction::Idle);
        assert_eq!(nav.visual_line_range(), Some((31, 33)));
        nav.on_key(NavKey::Tab, &ctx, 1.6);
        assert!(!nav.free_form());
        assert_eq!(nav.visual_line_range(), Some((31, 33)));

        // L still opens the selection node, and Tab there keeps cycling.
        nav.on_key(NavKey::L, &ctx, 1.8);
        assert_eq!(nav.level(), NavLevel::Selection);
        nav.on_key(NavKey::Tab, &ctx, 1.9);
        assert_eq!(nav.selection_action(), SelectionAction::Ask);
        assert_eq!(
            nav.on_key(NavKey::Enter, &ctx, 2.0),
            Some(NavEffect::FocusComposer)
        );
        assert_eq!(nav.visual_line_range(), Some((31, 33)));
    }

    #[test]
    fn key_flash_and_auto_hide_decay_smoothly_and_pause_on_hover() {
        let branches = plain_branches(&["add-vim-like-nav"]);
        let files = plain_files(&["src/a.rs", "src/main.rs"]);
        let ctx = sample_ctx(&branches, &[], &files);
        let mut nav = NavState::new();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));

        assert_eq!(nav.opacity(0.0), 0.0, "hidden before any nav key");
        nav.on_key(NavKey::J, &ctx, 10.0);
        let mid_fade_in = nav.opacity(10.0 + AUTO_HIDE_FADE_IN_SECS * 0.5);
        assert!(
            mid_fade_in > 0.0 && mid_fade_in < 1.0,
            "map fades in smoothly: {mid_fade_in}"
        );
        let model_now = nav
            .model(&ctx, 10.01, anchor, None)
            .expect("visible on key");
        assert!(
            model_now.key_flash.is_some_and(|f| f.intensity > 0.8),
            "key flash is bright immediately after press"
        );
        let model_after_flash = nav
            .model(&ctx, 10.0 + KEY_FLASH_SECS + 0.05, anchor, None)
            .expect("still visible during hold");
        assert!(
            model_after_flash.key_flash.is_none(),
            "key flash fades out after duration"
        );

        // Hovering keeps opacity full past the hold window.
        nav.set_hover(NavHover::Hovered, 10.0 + AUTO_HIDE_HOLD_SECS + 1.0);
        assert!(
            nav.opacity(10.0 + AUTO_HIDE_HOLD_SECS + 1.5) > 0.99,
            "hovered map stays opaque"
        );
        nav.set_hover(NavHover::Away, 10.0 + AUTO_HIDE_HOLD_SECS + 1.5);

        // After hold + fade out, map hides completely.
        let hidden_at =
            10.0 + AUTO_HIDE_HOLD_SECS + 1.5 + AUTO_HIDE_HOLD_SECS + AUTO_HIDE_FADE_OUT_SECS + 0.1;
        assert_eq!(nav.opacity(hidden_at), 0.0, "map hides after idle timeout");
        assert!(
            !nav.needs_repaint(hidden_at),
            "hidden map requests no repaints"
        );
    }

    #[test]
    fn large_file_list_is_bounded_with_edge_overflow_flags() {
        let branches = plain_branches(&["main"]);
        let files = plain_files(&[
            "src/0.rs", "src/1.rs", "src/2.rs", "src/3.rs", "src/4.rs", "src/5.rs", "src/6.rs",
            "src/7.rs", "src/8.rs",
        ]);
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.active_file = Some("src/4.rs");
        let mut nav = NavState::new();
        nav.reveal_at(5.0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let model = nav.model(&ctx, 5.2, anchor, None).expect("hud visible");
        assert_eq!(model.list_progress, Some(5.0 / 9.0));
        assert_eq!(model.siblings_above.len(), 3, "at most 3 above");
        assert_eq!(model.siblings_below.len(), 3, "at most 3 below");
        assert_eq!(
            model.overflow.top,
            super::EdgeOverflow::Clipped,
            "signals top overflow fade"
        );
        assert_eq!(
            model.overflow.bottom,
            super::EdgeOverflow::Clipped,
            "signals bottom overflow fade"
        );
    }

    #[test]
    fn hunk_wheel_marks_cross_file_boundaries_with_compact_paths_and_rolling_slots() {
        let branches = plain_branches(&["main"]);
        let files = plain_files(&[
            "src/ui/nav/prev.rs",
            "src/ui/nav/main.rs",
            "src/ui/nav/next.rs",
        ]);
        let hunks = [
            HunkItem {
                line: 12,
                summary: "fn first()",
            },
            HunkItem {
                line: 48,
                summary: "fn second()",
            },
        ];
        let ctx_first = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "main",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/ui/nav/main.rs"),
            hunks: &hunks,
            active_hunk: Some(0),
            composer_target: None,
            line_count: 100,
            active_line: 12,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();
        nav.on_key(NavKey::L, &ctx_first, 1.0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let model = nav
            .model(&ctx_first, 1.05, anchor, None)
            .expect("hud visible");

        assert_eq!(
            model.wheel_boundaries,
            vec![
                super::WheelBoundary {
                    slot: -0.5,
                    path_label: "…/prev.rs".to_owned(),
                },
                super::WheelBoundary {
                    slot: 1.5,
                    path_label: "…/next.rs".to_owned(),
                },
            ]
        );
        assert_eq!(model.siblings_above[0].title, "prev.rs");
        assert_eq!(model.siblings_above[0].detail, None);
        assert_eq!(model.siblings_below[1].title, "next.rs");
        assert_eq!(model.siblings_below[1].detail, None);

        // Moving to the last hunk shifts the next-file boundary directly below the active row (+0.5).
        let mut ctx_last = ctx_first;
        ctx_last.active_hunk = Some(1);
        let model_last = nav
            .model(&ctx_last, 1.1, anchor, None)
            .expect("hud visible");
        assert_eq!(
            model_last.wheel_boundaries,
            vec![
                super::WheelBoundary {
                    slot: -1.5,
                    path_label: "…/prev.rs".to_owned(),
                },
                super::WheelBoundary {
                    slot: 0.5,
                    path_label: "…/next.rs".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn changed_files_wheel_carries_line_change_stats() {
        let branches = plain_branches(&["main"]);
        let files = [
            FileItem {
                path: "src/a.rs",
                stat: FileStat::Lines {
                    added: 12,
                    removed: 3,
                },
            },
            FileItem {
                path: "src/main.rs",
                stat: FileStat::Lines {
                    added: 123,
                    removed: 456,
                },
            },
            FileItem {
                path: "assets/logo.png",
                stat: FileStat::Binary,
            },
        ];
        let ctx = sample_ctx(&branches, &[], &files);
        let mut nav = NavState::new();
        nav.reveal_at(1.0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let model = nav.model(&ctx, 1.05, anchor, None).expect("hud visible");

        assert_eq!(
            model.siblings_above[0].stat,
            Some(FileStat::Lines {
                added: 12,
                removed: 3,
            })
        );
        assert_eq!(
            model.current.stat,
            Some(FileStat::Lines {
                added: 123,
                removed: 456,
            })
        );
        assert_eq!(model.siblings_below[0].stat, Some(FileStat::Binary));
    }

    #[test]
    fn branches_wheel_carries_line_change_stats() {
        let branches = [
            BranchItem {
                name: "feat/a",
                stat: FileStat::Lines {
                    added: 123,
                    removed: 456,
                },
            },
            BranchItem {
                name: "feat/b",
                stat: FileStat::Lines {
                    added: 42,
                    removed: 7,
                },
            },
            BranchItem {
                name: "main",
                stat: FileStat::Lines {
                    added: 0,
                    removed: 0,
                },
            },
        ];
        let files = plain_files(&["src/main.rs"]);
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.active_branch = "feat/b";
        let mut nav = NavState::new();
        nav.on_key(NavKey::H, &ctx, 1.0);
        assert_eq!(nav.level(), NavLevel::Target);
        assert_eq!(nav.target_view(), TargetView::Branches);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let model = nav.model(&ctx, 1.05, anchor, None).expect("hud visible");

        assert_eq!(
            model.siblings_above[0].stat,
            Some(FileStat::Lines {
                added: 123,
                removed: 456,
            })
        );
        assert_eq!(
            model.current.stat,
            Some(FileStat::Lines {
                added: 42,
                removed: 7,
            })
        );
        assert_eq!(
            model.siblings_below[0].stat,
            Some(FileStat::Lines {
                added: 0,
                removed: 0,
            })
        );
    }

    #[test]
    fn branch_preview_holds_the_wheel_until_the_loaded_branch_catches_up() {
        let branches = plain_branches(&["alpha", "beta", "gamma"]);
        let files = plain_files(&["src/main.rs"]);
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.active_branch = "alpha";
        let mut nav = NavState::new();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));

        nav.on_key(NavKey::H, &ctx, 1.0);
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.1),
            Some(NavEffect::SelectBranch("beta".to_owned()))
        );
        // The session has not switched yet. Without a preview the wheel springs back to alpha.
        nav.preview_branch("beta");
        let loading = nav.model(&ctx, 1.15, anchor, None).expect("hud visible");
        assert_eq!(loading.current.title, "PR beta");
        assert_eq!(loading.list_progress, Some(2.0 / 3.0));
        assert_eq!(loading.siblings_above[0].title, "PR alpha");
        assert_eq!(loading.siblings_below[0].title, "PR gamma");

        // A second J steps from the preview, not from the branch still on screen.
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.2),
            Some(NavEffect::SelectBranch("gamma".to_owned()))
        );
        nav.preview_branch("gamma");
        let further = nav.model(&ctx, 1.25, anchor, None).expect("hud visible");
        assert_eq!(further.current.title, "PR gamma");

        ctx.active_branch = "gamma";
        nav.settle_branch_preview(ctx.active_branch);
        let settled = nav.model(&ctx, 1.3, anchor, None).expect("hud visible");
        assert_eq!(settled.current.title, "PR gamma");

        nav.preview_branch("beta");
        nav.clear_branch_preview();
        let cancelled = nav.model(&ctx, 1.35, anchor, None).expect("hud visible");
        assert_eq!(cancelled.current.title, "PR gamma");
    }

    #[test]
    fn held_steps_follow_the_cursor_and_do_not_restart_the_spring() {
        let branches = plain_branches(&["alpha", "beta", "gamma"]);
        let commits = [
            CommitItem {
                oid: "c1",
                short_oid: "c1",
                subject: "one",
            },
            CommitItem {
                oid: "c2",
                short_oid: "c2",
                subject: "two",
            },
            CommitItem {
                oid: "c3",
                short_oid: "c3",
                subject: "three",
            },
        ];
        let files = plain_files(&["src/a.rs", "src/b.rs", "src/c.rs"]);
        let mut ctx = sample_ctx(&branches, &commits, &files);
        ctx.active_branch = "alpha";
        ctx.active_commit_oid = None;
        ctx.active_file = Some("src/a.rs");
        ctx.hunks = &SAMPLE_HUNKS[..1];
        ctx.active_hunk = Some(0);
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let mut nav = NavState::new();

        nav.on_key(NavKey::H, &ctx, 1.0);
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.1),
            Some(NavEffect::SelectBranch("beta".to_owned()))
        );
        let tapped = nav.model(&ctx, 1.12, anchor, None).expect("hud visible");
        assert_eq!(tapped.current.title, "PR beta");
        assert!(
            tapped.transition.is_some(),
            "a single tap still springs the new row onto the reticle"
        );

        // The loaded branch is still alpha. The next key steps from beta, and
        // the reticle stays on gamma instead of springing back a row.
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 1.16),
            Some(NavEffect::SelectBranch("gamma".to_owned()))
        );
        let held = nav.model(&ctx, 1.18, anchor, None).expect("hud visible");
        assert_eq!(held.current.title, "PR gamma");
        assert!(
            held.transition.is_none(),
            "a repeat inside the spring must not pin the reticle on the previous row"
        );

        nav.on_key(NavKey::Tab, &ctx, 2.0);
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 2.4),
            Some(NavEffect::SelectCommit("c2".to_owned()))
        );
        let commits_wheel = nav.model(&ctx, 2.45, anchor, None).expect("hud visible");
        assert_eq!(commits_wheel.current.title, "c2");
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 2.5),
            Some(NavEffect::SelectCommit("c3".to_owned()))
        );

        nav.on_key(NavKey::L, &ctx, 3.0);
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 3.1),
            Some(NavEffect::OpenFile {
                path: "src/b.rs".to_owned(),
                landing: FileLanding::FirstHunk,
            })
        );
        assert_eq!(
            nav.on_key(NavKey::J, &ctx, 3.16),
            Some(NavEffect::OpenFile {
                path: "src/c.rs".to_owned(),
                landing: FileLanding::FirstHunk,
            })
        );
        let files_wheel = nav.model(&ctx, 3.2, anchor, None).expect("hud visible");
        assert_eq!(files_wheel.current.title, "c.rs");

        // Back on the loaded file, at the only hunk: the next J crosses files,
        // and the one after that keeps walking instead of reopening b.rs.
        let mut hunk_nav = NavState::new();
        hunk_nav.on_key(NavKey::L, &ctx, 4.0);
        assert_eq!(
            hunk_nav.on_key(NavKey::J, &ctx, 4.1),
            Some(NavEffect::OpenFile {
                path: "src/b.rs".to_owned(),
                landing: FileLanding::FirstHunk,
            })
        );
        assert_eq!(
            hunk_nav.on_key(NavKey::J, &ctx, 4.16),
            Some(NavEffect::OpenFile {
                path: "src/c.rs".to_owned(),
                landing: FileLanding::FirstHunk,
            })
        );
    }

    #[test]
    fn list_jump_keys_work_on_branches_and_files() {
        let branch_names: Vec<String> = (0..8).map(|i| format!("branch-{i}")).collect();
        let branches: Vec<BranchItem<'_>> = branch_names
            .iter()
            .map(|name| BranchItem {
                name: name.as_str(),
                stat: FileStat::Unknown,
            })
            .collect();
        let files = plain_files(&[
            "src/0.rs", "src/1.rs", "src/2.rs", "src/3.rs", "src/4.rs", "src/5.rs", "src/6.rs",
            "src/7.rs",
        ]);
        let mut ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "branch-3",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/2.rs"),
            hunks: &SAMPLE_HUNKS,
            active_hunk: Some(0),
            composer_target: None,
            line_count: 100,
            active_line: 20,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();

        // File level: G jumps to last file, gg jumps to first file, C-D / C-U jump by half-page.
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 1.0),
            Some(NavEffect::OpenFile {
                path: "src/7.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );
        ctx.active_file = Some("src/7.rs");
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 1.1),
            None,
            "already at last file"
        );
        assert_eq!(nav.on_g_press(&ctx, 1.2), None, "first g arms chord");
        assert_eq!(
            nav.on_g_press(&ctx, 1.3),
            Some(NavEffect::OpenFile {
                path: "src/0.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );
        ctx.active_file = Some("src/0.rs");
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 1.4),
            Some(NavEffect::OpenFile {
                path: "src/5.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );
        ctx.active_file = Some("src/5.rs");
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 1.5),
            Some(NavEffect::OpenFile {
                path: "src/0.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );

        // Branches level: G / gg / C-D / C-U work on branches; Project root ignores them.
        nav.on_key(NavKey::H, &ctx, 2.0);
        assert_eq!(nav.level(), NavLevel::Target);
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 2.1),
            Some(NavEffect::SelectBranch("branch-7".to_owned()))
        );
        ctx.active_branch = "branch-7";
        assert_eq!(nav.on_g_press(&ctx, 2.2), None);
        assert_eq!(
            nav.on_g_press(&ctx, 2.3),
            Some(NavEffect::SelectBranch("branch-0".to_owned()))
        );
        ctx.active_branch = "branch-0";
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 2.4),
            Some(NavEffect::SelectBranch("branch-5".to_owned()))
        );
        ctx.active_branch = "branch-5";
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 2.5),
            Some(NavEffect::SelectBranch("branch-0".to_owned()))
        );

        // Project root is not a list.
        nav.on_key(NavKey::H, &ctx, 2.6);
        assert_eq!(nav.level(), NavLevel::Project);
        assert_eq!(nav.on_g_press(&ctx, 2.7), None);
        assert_eq!(nav.on_g_press(&ctx, 2.8), None);
        assert_eq!(nav.on_key(NavKey::Bottom, &ctx, 2.9), None);
        assert_eq!(nav.on_key(NavKey::HalfPageDown, &ctx, 3.0), None);
    }

    #[test]
    fn list_jump_keys_work_on_hunks_lines_and_selection() {
        let branches = plain_branches(&["main"]);
        let files = plain_files(&["src/main.rs"]);
        let hunks = [
            HunkItem {
                line: 10,
                summary: "fn h0()",
            },
            HunkItem {
                line: 20,
                summary: "fn h1()",
            },
            HunkItem {
                line: 30,
                summary: "fn h2()",
            },
            HunkItem {
                line: 40,
                summary: "fn h3()",
            },
            HunkItem {
                line: 50,
                summary: "fn h4()",
            },
            HunkItem {
                line: 60,
                summary: "fn h5()",
            },
            HunkItem {
                line: 70,
                summary: "fn h6()",
            },
        ];
        let mut ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "main",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/main.rs"),
            hunks: &hunks,
            active_hunk: Some(1),
            composer_target: None,
            line_count: 100,
            active_line: 20,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();

        // Hunk level: G / gg / C-D / C-U jump within the file's hunks.
        nav.on_key(NavKey::L, &ctx, 1.0);
        assert_eq!(nav.level(), NavLevel::Hunk);
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 1.1),
            Some(NavEffect::RevealHunk(6))
        );
        ctx.active_hunk = Some(6);
        assert_eq!(nav.on_g_press(&ctx, 1.2), None);
        assert_eq!(nav.on_g_press(&ctx, 1.3), Some(NavEffect::RevealHunk(0)));
        ctx.active_hunk = Some(0);
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 1.4),
            Some(NavEffect::RevealHunk(5))
        );
        ctx.active_hunk = Some(5);
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 1.5),
            Some(NavEffect::RevealHunk(0))
        );

        // Line level: G / gg / C-D / C-U continue to jump lines.
        nav.on_key(NavKey::L, &ctx, 2.0);
        assert_eq!(nav.level(), NavLevel::Line);
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 2.1),
            Some(NavEffect::FocusLine(100))
        );
        assert_eq!(nav.on_g_press(&ctx, 2.2), None);
        assert_eq!(nav.on_g_press(&ctx, 2.3), Some(NavEffect::FocusLine(1)));
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 2.4),
            Some(NavEffect::FocusLine(21))
        );
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 2.5),
            Some(NavEffect::FocusLine(1))
        );

        // Selection level: G / gg / C-D / C-U jump between selection actions.
        nav.on_key(NavKey::V, &ctx, 3.0);
        nav.on_key(NavKey::L, &ctx, 3.1);
        assert_eq!(nav.level(), NavLevel::Selection);
        assert_eq!(nav.selection_action(), SelectionAction::Idle);
        assert_eq!(nav.on_key(NavKey::Bottom, &ctx, 3.2), None);
        assert_eq!(nav.selection_action(), SelectionAction::Review);
        assert_eq!(nav.on_g_press(&ctx, 3.3), None);
        assert_eq!(nav.on_g_press(&ctx, 3.4), None);
        assert_eq!(nav.selection_action(), SelectionAction::Idle);
        assert_eq!(nav.on_key(NavKey::HalfPageDown, &ctx, 3.5), None);
        assert_eq!(nav.selection_action(), SelectionAction::Review);
        assert_eq!(nav.on_key(NavKey::HalfPageUp, &ctx, 3.6), None);
        assert_eq!(nav.selection_action(), SelectionAction::Idle);
    }

    #[test]
    fn list_jump_keys_work_on_commits_and_extend_visual_commit_range() {
        let branches = plain_branches(&["main"]);
        let commits = vec![
            CommitItem {
                oid: "c6",
                short_oid: "c6",
                subject: "Six",
            },
            CommitItem {
                oid: "c5",
                short_oid: "c5",
                subject: "Five",
            },
            CommitItem {
                oid: "c4",
                short_oid: "c4",
                subject: "Four",
            },
            CommitItem {
                oid: "c3",
                short_oid: "c3",
                subject: "Three",
            },
            CommitItem {
                oid: "c2",
                short_oid: "c2",
                subject: "Two",
            },
            CommitItem {
                oid: "c1",
                short_oid: "c1",
                subject: "One",
            },
            CommitItem {
                oid: "c0",
                short_oid: "c0",
                subject: "Zero",
            },
        ];
        let files = plain_files(&["src/main.rs"]);
        let mut ctx = sample_ctx(&branches, &commits, &files);
        ctx.active_commit_oid = Some("c5");
        let mut nav = NavState::new();

        nav.on_key(NavKey::H, &ctx, 1.0);
        nav.on_key(NavKey::Tab, &ctx, 1.1);
        assert_eq!(nav.target_view(), TargetView::Commits);

        // Plain jump without visual mode selects the target commit directly.
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 1.2),
            Some(NavEffect::SelectCommit("c0".to_owned()))
        );
        ctx.active_commit_oid = Some("c0");
        assert_eq!(nav.on_g_press(&ctx, 1.3), None);
        assert_eq!(
            nav.on_g_press(&ctx, 1.4),
            Some(NavEffect::SelectCommit("c6".to_owned()))
        );
        ctx.active_commit_oid = Some("c6");

        // With V visual mode anchored at c6, C-D / G / gg extend the commit range.
        nav.on_key(NavKey::V, &ctx, 1.5);
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 1.6),
            Some(NavEffect::SelectCommitRange {
                anchor_oid: "c6".to_owned(),
                target_oid: "c1".to_owned(),
            })
        );
        ctx.active_commit_oid = Some("c1");
        assert_eq!(
            nav.on_key(NavKey::Bottom, &ctx, 1.7),
            Some(NavEffect::SelectCommitRange {
                anchor_oid: "c6".to_owned(),
                target_oid: "c0".to_owned(),
            })
        );
        ctx.active_commit_oid = Some("c0");
        assert_eq!(nav.on_g_press(&ctx, 1.8), None);
        assert_eq!(
            nav.on_g_press(&ctx, 1.9),
            Some(NavEffect::SelectCommitRange {
                anchor_oid: "c6".to_owned(),
                target_oid: "c6".to_owned(),
            })
        );

        // Switching levels clears a pending single g press so it does not leak across levels.
        assert_eq!(nav.on_g_press(&ctx, 2.0), None);
        nav.on_key(NavKey::L, &ctx, 2.1);
        assert_eq!(nav.level(), NavLevel::Hunk);
        assert_eq!(
            nav.on_g_press(&ctx, 2.2),
            None,
            "first g after level switch arms a fresh chord instead of firing gg"
        );
    }

    #[test]
    fn full_and_half_page_line_jumps_scale_with_window_page_lines() {
        let branches = plain_branches(&["main"]);
        let files = plain_files(&["src/main.rs"]);
        let mut ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "main",
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some("src/main.rs"),
            hunks: &[],
            active_hunk: None,
            composer_target: None,
            line_count: 200,
            active_line: 1,
            page_lines: 30,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();
        // Enter Line level (no hunks -> skips Hunk level directly to Line).
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.0),
            Some(NavEffect::FocusLine(1))
        );
        assert_eq!(nav.level(), NavLevel::Line);

        // Full page forward (Ctrl+F / PageDown) steps by page_lines - 2 (Vim overlap): 1 -> 29.
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 1.1),
            Some(NavEffect::FocusLine(29))
        );
        // Half page forward (Ctrl+D) steps by page_lines / 2: 29 -> 44.
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 1.2),
            Some(NavEffect::FocusLine(44))
        );
        // Full page backward (Ctrl+B / PageUp) steps back by 28: 44 -> 16.
        assert_eq!(
            nav.on_key(NavKey::PageUp, &ctx, 1.3),
            Some(NavEffect::FocusLine(16))
        );
        // Half page backward (Ctrl+U) steps back by 15: 16 -> 1.
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 1.4),
            Some(NavEffect::FocusLine(1))
        );

        // Resizing to a taller window grows full-page and half-page steps proportionally.
        ctx.page_lines = 50;
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 2.0),
            Some(NavEffect::FocusLine(49))
        );
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 2.1),
            Some(NavEffect::FocusLine(74))
        );

        // Visual selection extends across full-page jumps too.
        nav.on_key(NavKey::V, &ctx, 2.2);
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 2.3),
            Some(NavEffect::FocusLine(122))
        );
        assert_eq!(nav.visual_line_range(), Some((74, 122)));
        assert_eq!(
            nav.on_key(NavKey::PageUp, &ctx, 2.4),
            Some(NavEffect::FocusLine(74))
        );
        assert_eq!(nav.visual_line_range(), Some((74, 74)));
        nav.on_key(NavKey::Escape, &ctx, 2.5);

        // Tiny window heights never stall at zero step.
        ctx.page_lines = 2;
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 3.0),
            Some(NavEffect::FocusLine(76))
        );
        assert_eq!(
            nav.on_key(NavKey::HalfPageDown, &ctx, 3.1),
            Some(NavEffect::FocusLine(77))
        );
        ctx.page_lines = 1;
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 3.2),
            Some(NavEffect::FocusLine(78))
        );
        assert_eq!(
            nav.on_key(NavKey::HalfPageUp, &ctx, 3.3),
            Some(NavEffect::FocusLine(77))
        );
    }

    #[test]
    fn full_page_keys_step_non_line_lists_by_full_page_items() {
        let branch_names: Vec<String> = (0..15).map(|i| format!("b-{i}")).collect();
        let branches: Vec<BranchItem<'_>> = branch_names
            .iter()
            .map(|name| BranchItem {
                name: name.as_str(),
                stat: FileStat::Unknown,
            })
            .collect();
        let files: Vec<String> = (0..15).map(|i| format!("src/f{i}.rs")).collect();
        let file_items: Vec<FileItem<'_>> = files
            .iter()
            .map(|p| FileItem {
                path: p.as_str(),
                stat: FileStat::Unknown,
            })
            .collect();
        let mut ctx = NavContext {
            project_name: "reviewable",
            branches: &branches,
            active_branch: "b-1",
            commits: &[],
            active_commit_oid: None,
            files: &file_items,
            active_file: Some("src/f2.rs"),
            hunks: &SAMPLE_HUNKS,
            active_hunk: Some(0),
            composer_target: None,
            line_count: 100,
            active_line: 1,
            page_lines: DEFAULT_PAGE_LINES,
            line_text: "",
            line_window: None,
            split_left_oid: "",
            split_right_oid: "",
        };
        let mut nav = NavState::new();
        assert_eq!(nav.level(), NavLevel::File);

        // Full page down steps by FULL_PAGE_ITEMS (10): 2 -> 12.
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 1.0),
            Some(NavEffect::OpenFile {
                path: "src/f12.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );
        ctx.active_file = Some("src/f12.rs");
        assert_eq!(
            nav.on_key(NavKey::PageUp, &ctx, 1.1),
            Some(NavEffect::OpenFile {
                path: "src/f2.rs".to_owned(),
                landing: FileLanding::Keep,
            })
        );

        // Target / Branches also steps by 10 on PageDown / PageUp.
        nav.on_key(NavKey::H, &ctx, 2.0);
        assert_eq!(nav.level(), NavLevel::Target);
        assert_eq!(
            nav.on_key(NavKey::PageDown, &ctx, 2.1),
            Some(NavEffect::SelectBranch("b-11".to_owned()))
        );
        ctx.active_branch = "b-11";
        assert_eq!(
            nav.on_key(NavKey::PageUp, &ctx, 2.2),
            Some(NavEffect::SelectBranch("b-1".to_owned()))
        );
    }

    #[test]
    fn view_stack_carries_file_and_branch_context_across_levels() {
        let branches = plain_branches(&["feature/hunk-center"]);
        let commits = vec![CommitItem {
            oid: "1234567890abcdef",
            short_oid: "1234567",
            subject: "Center hunks",
        }];
        let files = plain_files(&["src/ui/nav/state.rs"]);
        let mut ctx = sample_ctx(&branches, &commits, &files);
        ctx.active_branch = "feature/hunk-center";
        ctx.active_file = Some("src/ui/nav/state.rs");
        ctx.active_commit_oid = Some("1234567890abcdef");

        let mut nav = NavState::new();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));

        // File level: shows parent/file · branch.
        nav.reveal_at(0.5);
        let file_stack = nav
            .model(&ctx, 1.0, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(file_stack.behind, Vec::new());
        assert_eq!(
            file_stack.context.as_deref(),
            Some("nav/state.rs · feature/hunk-center")
        );

        // Hunk level keeps the same file · branch context beside the layout title.
        nav.on_key(NavKey::L, &ctx, 1.1);
        let hunk_stack = nav
            .model(&ctx, 1.1, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(hunk_stack.current, "Unified");
        assert_eq!(
            hunk_stack.context.as_deref(),
            Some("nav/state.rs · feature/hunk-center")
        );

        // Line level offers only cursor modes.
        nav.on_key(NavKey::L, &ctx, 1.15);
        let line_stack = nav
            .model(&ctx, 1.15, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(line_stack.current, "Lines");
        assert_eq!(line_stack.behind[0].label, "Free-form");
        assert_eq!(line_stack.behind.len(), 1);
        assert_eq!(
            line_stack.context.as_deref(),
            Some("nav/state.rs · feature/hunk-center")
        );
        nav.on_key(NavKey::H, &ctx, 1.16);

        // Target level: Branches shows project name, Commits shows active branch.
        nav.on_key(NavKey::H, &ctx, 1.2);
        let branches_stack = nav
            .model(&ctx, 1.3, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(branches_stack.current, "Branches");
        assert_eq!(branches_stack.context.as_deref(), Some("reviewable"));

        nav.on_key(NavKey::Tab, &ctx, 1.4);
        let commits_stack = nav
            .model(&ctx, 1.4, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(commits_stack.current, "Commits");
        assert_eq!(
            commits_stack.context.as_deref(),
            Some("feature/hunk-center")
        );

        // Drilling into File under Commits view uses the active commit's short oid.
        nav.on_key(NavKey::L, &ctx, 1.5);
        let commit_file_stack = nav
            .model(&ctx, 1.5, anchor, None)
            .unwrap()
            .view_stack
            .unwrap();
        assert_eq!(
            commit_file_stack.context.as_deref(),
            Some("nav/state.rs · 1234567")
        );
    }

    #[test]
    fn empty_side_hides_line_entry_and_shows_no_lines_placeholder() {
        let branches = plain_branches(&["main"]);
        let hunks = [HunkItem {
            line: 0,
            summary: "fn added()",
        }];
        let files = [FileItem {
            path: "src/new.rs",
            stat: FileStat::Lines {
                added: 4,
                removed: 0,
            },
        }];
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.hunks = &hunks;
        ctx.active_file = Some("src/new.rs");
        ctx.active_hunk = Some(0);
        ctx.line_count = 0;
        ctx.active_line = 0;

        let mut nav = NavState::new();
        nav.reveal_at(1.0);
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.05),
            Some(NavEffect::RevealHunk(0))
        );
        assert_eq!(nav.level(), NavLevel::Hunk);

        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let hunk_model = nav.model(&ctx, 1.1, anchor, None).expect("hud visible");
        assert_eq!(hunk_model.current.title, "hunk 1");
        assert_eq!(hunk_model.list_progress, None);
        assert!(
            hunk_model.child.is_none(),
            "empty side must not advertise L -> lines preview"
        );
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.15),
            None,
            "pressing L at hunk on empty side must stay at hunk"
        );
        assert_eq!(nav.level(), NavLevel::Hunk);

        // Enter Line mode on a populated side, then switch to an empty side.
        let mut populated = ctx;
        populated.line_count = 4;
        populated.active_line = 1;
        let _ = nav.on_key(NavKey::L, &populated, 1.2);
        assert_eq!(nav.level(), NavLevel::Line);

        let empty_line_model = nav.model(&ctx, 1.25, anchor, None).expect("hud visible");
        assert_eq!(empty_line_model.current.title, "No lines");
        assert_eq!(empty_line_model.list_progress, None);
        assert_eq!(
            empty_line_model.current.detail.as_deref(),
            Some("empty side")
        );
        assert_eq!(nav.on_key(NavKey::J, &ctx, 1.3), None);
        assert_eq!(nav.on_key(NavKey::K, &ctx, 1.35), None);
        assert_eq!(nav.on_key(NavKey::V, &ctx, 1.4), None);
    }

    #[test]
    fn cycle_view_at_hunk_preserves_active_hunk_index_even_when_lines_collide() {
        let branches = plain_branches(&["main"]);
        let hunks = [
            HunkItem {
                line: 0,
                summary: "first",
            },
            HunkItem {
                line: 0,
                summary: "second",
            },
        ];
        let files = [FileItem {
            path: "src/new.rs",
            stat: FileStat::Lines {
                added: 8,
                removed: 0,
            },
        }];
        let mut ctx = sample_ctx(&branches, &[], &files);
        ctx.hunks = &hunks;
        ctx.active_file = Some("src/new.rs");
        ctx.active_hunk = Some(1);
        ctx.line_count = 0;
        ctx.active_line = 0;

        let mut nav = NavState::new();
        let _ = nav.on_key(NavKey::L, &ctx, 1.0);
        assert_eq!(nav.level(), NavLevel::Hunk);
        let effect = nav.on_key(NavKey::Tab, &ctx, 1.1);
        assert_eq!(
            effect,
            Some(NavEffect::SetZenDiffView {
                view: ZenDiffView::SplitAfter,
                from_view: ZenDiffView::Unified,
                anchor_line: 0,
                focus_hunk: Some(1),
            })
        );
    }
    #[test]
    fn zen_diff_enters_hunks_from_target_and_returns_in_one_step() {
        let files = plain_files(&["src/main.rs", "src/z.rs"]);
        let ctx = sample_ctx(&[], &[], &files);
        let mut nav = NavState::new();
        nav.sync_to_commit();
        assert_eq!(
            nav.on_key(NavKey::L, &ctx, 1.),
            Some(NavEffect::RevealHunk(0))
        );
        assert_eq!(nav.level(), NavLevel::Hunk);
        nav.on_key(NavKey::H, &ctx, 2.);
        assert_eq!(nav.level(), NavLevel::Target);
    }
}
