//! Glue between the Zen keyboard navigation state machine, the floating minimap, and `ReviewApp`.

use crate::diff::DiffLineWindow;
use crate::diff::DiffSide;
use crate::diff::LineStepDir;
use crate::diff::ScanScope;
use crate::git::FileStat;
use crate::ui::Center;
use crate::ui::Cmd;
use crate::ui::DiffMode;
use crate::ui::NavMode;
use crate::ui::OsFullscreenSync;
use crate::ui::ZenFullscreen;
use crate::ui::commits::CommitClick;
use crate::ui::commits::CommitSelection;
use crate::ui::marks;
use crate::ui::nav::BranchItem;
use crate::ui::nav::CommitItem;
use crate::ui::nav::DEFAULT_PAGE_LINES;
use crate::ui::nav::FileItem;
use crate::ui::nav::FileLanding;
use crate::ui::nav::FileView;
use crate::ui::nav::HunkItem;
use crate::ui::nav::NavContext;
use crate::ui::nav::NavEffect;
use crate::ui::nav::NavKey;
use crate::ui::nav::NavLevel;
use crate::ui::tabs::JumpSource;
use crate::ui::tabs::TabTarget;

/// How long a local skill-action notice stays visible on the navigation map.
const NOTICE_SECS: f64 = 4.0;
/// Total duration of the post-view-switch line highlight pulse (brief peak hold + smooth fade).
const VIEW_SWITCH_PULSE_SECS: f64 = 0.95;
/// Fraction of `VIEW_SWITCH_PULSE_SECS` held at peak brightness before smoothly fading out.
const VIEW_SWITCH_PULSE_HOLD: f64 = 0.16;
/// How long the current-line flash stays up before the row tint is gone.
const LINE_BORDER_FADE_SECS: f64 = 1.15;
/// Fraction of [`LINE_BORDER_FADE_SECS`] held at full brightness before the fade.
const LINE_BORDER_FADE_HOLD: f64 = 0.2;
/// How long a navigated hunk stays lit on the mini-map before the highlight is gone.
const MINIMAP_HUNK_FLASH_SECS: f64 = 0.8;
/// Fraction of [`MINIMAP_HUNK_FLASH_SECS`] held at full brightness before the fade.
const MINIMAP_HUNK_FLASH_HOLD: f64 = 0.22;
/// Bottom clearance reserved for the floating Zen HUD when keeping focused lines clear.
pub(in crate::ui) const ZEN_HUD_CLEARANCE: f32 = 210.0;
/// Fraction of the split diff viewport moved per `[` / `]` keypress in Zen Split mode.
const SPLIT_KEY_STEP: f32 = 0.05;
/// Delay before a repeated `J` or `K` starts a compare or a file open.
/// One tap does not wait.
const NAV_LOAD_COALESCE: std::time::Duration = std::time::Duration::from_millis(120);

/// Row that `deferred_nav` opens: a branch, a commit, a commit range, the branch diff, or a file.
pub(in crate::ui) enum DeferredNavLoad {
    Branch(String),
    Commit(String),
    CommitRange {
        anchor_oid: String,
        target_oid: String,
    },
    RestoreBranch,
    File {
        path: String,
        landing: FileLanding,
    },
}

struct OwnedNavSnapshot {
    project_name: String,
    branches: Vec<(String, FileStat)>,
    active_branch: String,
    commits: Vec<(String, String, String)>,
    active_commit_oid: Option<String>,
    files: Vec<(String, FileStat)>,
    active_file: Option<String>,
    hunks: Vec<(u32, String)>,
    active_hunk: Option<usize>,
    composer_target: Option<(FileView, u32, u32)>,
    line_count: u32,
    active_line: u32,
    page_lines: u32,
    line_window: Option<DiffLineWindow>,
    split_left_oid: String,
    split_right_oid: String,
}

fn placed_rows(app: &crate::ui::ReviewApp) -> Option<(&crate::ui::viewer::ViewerLayout, f32)> {
    app.code.viewer_layout.as_ref().map(|cached| {
        (
            cached.layout.as_ref(),
            app.code.scroll_offset.map_or(0.0, |offset| offset.y),
        )
    })
}

impl OwnedNavSnapshot {
    fn from_app(app: &crate::ui::ReviewApp) -> Option<Self> {
        let session = app.session.as_ref()?;
        let project_name = session
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Project")
            .to_owned();
        let active_file = super::session::selected_path(session).map(str::to_owned);
        let file_view = app.nav.file_view();
        let (hunks, active_hunk, line_count) =
            center_metrics(&session.center, app.hunk_at, app.hunk_index, file_view);
        let composer_target =
            composer_target(&session.center, active_hunk, &app.nav, app.draft.as_ref())
                .filter(|_| !app.search.find.is_open());
        let active_line = active_line_for_view(session, file_view, line_count, &hunks, active_hunk);
        let line_window = match &session.center {
            Center::Diff { parsed, .. } if line_count > 0 => {
                let cursor = app.nav.line_cursor();
                let focus = if cursor > 0 { cursor } else { active_line };
                crate::diff::diff_side_line_window(
                    parsed,
                    focus.clamp(1, line_count),
                    diff_side_for_view(file_view),
                )
            }
            _ => None,
        };
        let commits = session
            .history
            .commits
            .iter()
            .map(|c| (c.oid.clone(), c.short_oid.clone(), c.subject.clone()))
            .collect();
        let visual_commit_anchor = app.nav.visual_commit_anchor();
        let active_commit_oid = match &session.history.selection {
            CommitSelection::None => None,
            CommitSelection::One { oid } => Some(oid.clone()),
            CommitSelection::Pair {
                base_oid,
                review_oid,
                ..
            } => {
                if let Some(anchor) = visual_commit_anchor {
                    if anchor == review_oid {
                        Some(base_oid.clone())
                    } else {
                        Some(review_oid.clone())
                    }
                } else {
                    Some(review_oid.clone())
                }
            }
        };
        let branches = session
            .branches
            .iter()
            .map(|branch| {
                let stat = session
                    .branch_stats
                    .get(branch)
                    .copied()
                    .unwrap_or(FileStat::Unknown);
                (branch.clone(), stat)
            })
            .collect();
        let files = session
            .changes
            .iter()
            .map(|file| (file.path.clone(), file.stat))
            .collect();
        let page_lines =
            crate::ui::text_view::visible_line_count(app.code.viewport, placed_rows(app))
                .unwrap_or(DEFAULT_PAGE_LINES);
        let (split_left_oid, split_right_oid) = split_pane_oids(&SplitPaneSource {
            showing_diff: matches!(session.center, Center::Diff { .. }),
            commit_range: session.history.selection.is_active(),
            three_dot: session.three_dot,
            base_oid: &session.base_oid,
            review_oid: &session.review_oid,
            merge_base_oid: session.branch_merge_base_oid.as_deref(),
        });
        Some(Self {
            project_name,
            branches,
            active_branch: session.review_branch.clone(),
            commits,
            active_commit_oid,
            files,
            active_file,
            hunks,
            active_hunk,
            composer_target,
            line_count,
            active_line,
            page_lines,
            line_window,
            split_left_oid,
            split_right_oid,
        })
    }

    fn with_ctx<R>(&self, f: impl FnOnce(&NavContext<'_>) -> R) -> R {
        let branch_items: Vec<BranchItem<'_>> = self
            .branches
            .iter()
            .map(|(name, stat)| BranchItem {
                name: name.as_str(),
                stat: *stat,
            })
            .collect();
        let commit_items: Vec<CommitItem<'_>> = self
            .commits
            .iter()
            .map(|(oid, short_oid, subject)| CommitItem {
                oid: oid.as_str(),
                short_oid: short_oid.as_str(),
                subject: subject.as_str(),
            })
            .collect();
        let hunk_items: Vec<HunkItem<'_>> = self
            .hunks
            .iter()
            .map(|(line, summary)| HunkItem {
                line: *line,
                summary: summary.as_str(),
            })
            .collect();
        let file_refs: Vec<FileItem<'_>> = self
            .files
            .iter()
            .map(|(path, stat)| FileItem {
                path: path.as_str(),
                stat: *stat,
            })
            .collect();
        let ctx = NavContext {
            project_name: &self.project_name,
            branches: &branch_items,
            active_branch: &self.active_branch,
            commits: &commit_items,
            active_commit_oid: self.active_commit_oid.as_deref(),
            files: &file_refs,
            active_file: self.active_file.as_deref(),
            hunks: &hunk_items,
            active_hunk: self.active_hunk,
            composer_target: self.composer_target,
            line_count: self.line_count,
            active_line: self.active_line,
            page_lines: self.page_lines,
            line_text: "",
            line_window: self.line_window,
            split_left_oid: &self.split_left_oid,
            split_right_oid: &self.split_right_oid,
        };
        f(&ctx)
    }
}

pub(in crate::ui) const fn diff_side_for_view(file_view: FileView) -> DiffSide {
    match file_view {
        FileView::SplitLeft => DiffSide::Left,
        FileView::SplitRight | FileView::Unified => DiffSide::Right,
    }
}

const fn highlight_side_matches_view(highlight_side: Option<u8>, file_view: FileView) -> bool {
    match file_view {
        FileView::SplitLeft => matches!(highlight_side, Some(0)),
        FileView::SplitRight | FileView::Unified => !matches!(highlight_side, Some(0)),
    }
}

fn active_line_for_view(
    session: &crate::ui::Session,
    file_view: FileView,
    line_count: u32,
    hunks: &[(u32, String)],
    active_hunk: Option<usize>,
) -> u32 {
    if line_count == 0 {
        return 0;
    }
    match &session.center {
        Center::Diff { .. } => {
            if highlight_side_matches_view(session.highlight_side, file_view)
                && let Some(line) = session.highlight_line
                && line > 0
            {
                return line.clamp(1, line_count);
            }
            active_hunk
                .and_then(|idx| hunks.get(idx))
                .map(|(line, _)| *line)
                .filter(|line| *line > 0)
                .unwrap_or(1)
                .clamp(1, line_count)
        }
        Center::File { .. } | Center::None => {
            session.highlight_line.unwrap_or(1).clamp(1, line_count)
        }
    }
}

struct SplitPaneSource<'a> {
    showing_diff: bool,
    commit_range: bool,
    three_dot: bool,
    base_oid: &'a str,
    review_oid: &'a str,
    merge_base_oid: Option<&'a str>,
}

/// Commits drawn in the split panes. A three-dot branch diff's left pane is the merge
/// base. A commit range is two-dot, so its left pane stays `base_oid` even if a branch
/// merge base is still stored. A file view has no split commits.
fn split_pane_oids(source: &SplitPaneSource<'_>) -> (String, String) {
    if !source.showing_diff {
        return (String::new(), String::new());
    }
    let left = if source.three_dot && !source.commit_range {
        source
            .merge_base_oid
            .filter(|oid| !oid.is_empty())
            .unwrap_or(source.base_oid)
    } else {
        source.base_oid
    };
    (left.to_owned(), source.review_oid.to_owned())
}

pub(in crate::ui) fn composer_target(
    center: &Center,
    index: Option<usize>,
    nav: &crate::ui::nav::NavState,
    draft: Option<&crate::shell::ReviewDraft>,
) -> Option<(FileView, u32, u32)> {
    let view = nav.file_view();
    let path = match center {
        Center::Diff { path, .. } | Center::File { path, .. } => path,
        Center::None => return None,
    };
    let (target, start, end) = if nav.level() == NavLevel::Hunk {
        let Center::Diff { cache, .. } = center else {
            return None;
        };
        let mark = cache.hunk_marks.get(index?)?;
        // Empty panes show adjacent context. Only whole-hunk shortcuts
        // switch to the side that contains the change.
        let (side, (start, end)) = match (view, mark.removed, mark.added) {
            (FileView::SplitLeft, Some(lines), _) | (_, Some(lines), None) => {
                (FileView::SplitLeft, lines)
            }
            (FileView::Unified, _, Some(lines)) => (FileView::Unified, lines),
            (_, _, Some(lines)) => (FileView::SplitRight, lines),
            (_, None, None) => return None,
        };
        (side, start, end)
    } else {
        nav.line_target()?
    };
    // A composer with unsent text owns its range. Never redirect its input
    // or repurpose a failed submission as a draft on another range.
    if let Some(draft) = draft
        && draft.path == *path
        && (draft.reply_to.is_some()
            || draft.has_text()
                && (draft.lines.is_base() != (target == FileView::SplitLeft)
                    || (draft.start_line, draft.end_line) != (start, end)))
    {
        return None;
    }
    Some((target, start, end))
}

pub(in crate::ui) fn center_metrics(
    center: &Center,
    hunk_at: u32,
    hunk_index: Option<usize>,
    file_view: FileView,
) -> (Vec<(u32, String)>, Option<usize>, u32) {
    match center {
        Center::Diff { parsed, cache, .. } => {
            let marks = &cache.hunk_marks;
            let active_hunk = cache.active_hunk_index(hunk_index, hunk_at);
            let unified = (file_view == FileView::Unified).then_some(&cache.unified);
            let hunks = marks
                .iter()
                .map(|mark| {
                    let line = super::events::hunk_line_for_view(parsed, mark, file_view, unified)
                        .unwrap_or(0);
                    (line, hunk_header_context(&mark.label))
                })
                .collect();
            let max_line =
                crate::diff::diff_side_max_line(parsed, diff_side_for_view(file_view)).unwrap_or(0);
            (hunks, active_hunk, max_line)
        }
        Center::File { lines, .. } => {
            let count = u32::try_from(lines.len()).unwrap_or(u32::MAX).max(1);
            (Vec::new(), None, count)
        }
        Center::None => (Vec::new(), None, 1),
    }
}

/// Consumes `Alt+Z` or `Ctrl/Cmd+Shift+Z` to toggle Zen navigation mode.
fn take_zen_toggle_shortcut(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| {
        let mut hit = false;
        input.events.retain(|event| {
            let egui::Event::Key {
                key: egui::Key::Z,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if hit {
                return true;
            }
            let alt_z = modifiers.alt
                && !modifiers.ctrl
                && !modifiers.command
                && !modifiers.mac_cmd
                && !modifiers.shift;
            let ctrl_shift_z =
                modifiers.shift && (modifiers.ctrl || modifiers.command) && !modifiers.alt;
            if alt_z || ctrl_shift_z {
                hit = true;
                false
            } else {
                true
            }
        });
        hit
    })
}

/// Computes the brightness (`0.0..=1.0`) of a post-view-switch line highlight pulse:
/// holds full brightness briefly so the eye locks onto the line, then smoothly eases out to zero.
fn nav_line_pulse_intensity(pulse: crate::ui::NavLinePulse, now: f64) -> f32 {
    held_fade(pulse.started, pulse.duration, VIEW_SWITCH_PULSE_HOLD, now)
}

/// Extra brightness on the current-line border. `1` is the arrival flash; `0` is the resting outline.
fn line_border_emphasis(started: f64, now: f64) -> f32 {
    held_fade(started, LINE_BORDER_FADE_SECS, LINE_BORDER_FADE_HOLD, now)
}

fn minimap_hunk_flash_intensity(flash: crate::ui::MinimapHunkFlash, now: f64) -> f32 {
    held_fade(flash.started, flash.duration, MINIMAP_HUNK_FLASH_HOLD, now)
}

/// Holds full brightness for `hold` of the duration, then eases the remainder to zero.
fn held_fade(started: f64, duration: f64, hold: f64, now: f64) -> f32 {
    if duration <= 0.0 || now < started {
        return 0.0;
    }
    let progress = (now - started) / duration;
    if progress >= 1.0 {
        return 0.0;
    }
    if progress <= hold {
        return 1.0;
    }
    let span = (1.0 - hold).max(f64::EPSILON);
    let decay = (progress - hold) / span;
    let remaining = (1.0 - decay).clamp(0.0, 1.0);
    crate::ui::kit::narrow_f32(remaining * remaining)
}

/// Maps `anchor_line` across `from_view -> to_view` by finding the same visual split row so
/// switching between `Split right` (review) and `Split left` (base) stays at the exact same spot
/// even after insertions or deletions shift line numbers. Returns `None` when `to_view`'s side
/// has no lines in `parsed`.
pub(in crate::ui) fn map_line_between_views(
    parsed: &crate::diff::ParsedDiff,
    from_view: FileView,
    to_view: FileView,
    anchor_line: u32,
) -> Option<u32> {
    let from_side = diff_side_for_view(from_view);
    let to_side = diff_side_for_view(to_view);
    if from_side == to_side {
        if anchor_line > 0 && crate::diff::diff_side_has_line(parsed, anchor_line, to_side) {
            return Some(anchor_line);
        }
        return crate::diff::diff_side_nearest_line(parsed, anchor_line.max(1), to_side);
    }
    if anchor_line == 0 {
        return crate::diff::diff_side_nearest_line(parsed, 1, to_side);
    }
    let row_index = parsed
        .rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| {
            let no = row.line_no(from_side)?;
            Some((idx, no.abs_diff(anchor_line)))
        })
        .min_by_key(|(_, dist)| *dist)
        .map(|(idx, _)| idx);
    let Some(idx) = row_index else {
        return crate::diff::diff_side_nearest_line(parsed, anchor_line, to_side);
    };
    crate::diff::split_row_line_for_side(&parsed.rows, idx, to_side, ScanScope::WholeFile)
}

fn nearest_mark_index_for_view(
    parsed: &crate::diff::ParsedDiff,
    marks: &[crate::diff::HunkMark],
    target: u32,
    file_view: FileView,
) -> Option<usize> {
    let unified =
        (file_view == FileView::Unified).then(|| crate::diff::unified_model(&parsed.lines));
    marks
        .iter()
        .enumerate()
        .filter_map(|(idx, mark)| {
            let line =
                super::events::hunk_line_for_view(parsed, mark, file_view, unified.as_ref())?;
            Some((idx, line.abs_diff(target)))
        })
        .min_by_key(|(_, dist)| *dist)
        .map(|(idx, _)| idx)
}

/// Extracts optional trailing context from a unified diff hunk header (`@@ -a,b +c,d @@ fn foo`).
fn hunk_header_context(label: &str) -> String {
    let Some(rest) = label.strip_prefix("@@") else {
        return String::new();
    };
    let Some((_, tail)) = rest.split_once("@@") else {
        return String::new();
    };
    tail.trim().to_owned()
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "private snapshot of Zen shortcut gating flags for one frame"
)]
struct ZenShortcutContext {
    hud_active: bool,
    in_list: bool,
    level: NavLevel,
    has_visual: bool,
    find_open: bool,
    is_split: bool,
    split_ratio: f32,
}

// The pointer belongs to the window, including across keyboard-driven file changes.
fn hover_pause_id() -> egui::Id {
    egui::Id::unique("zen-stationary-pointer")
}

pub(in crate::ui) fn pause_symbol_hover(ctx: &egui::Context) {
    if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
        ctx.data_mut(|data| data.insert_temp(hover_pause_id(), pos));
    }
}

pub(in crate::ui) fn symbol_hover_paused(ctx: &egui::Context) -> bool {
    let (pos, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_pressed()));
    ctx.data_mut(|data| {
        let id = hover_pause_id();
        let Some(saved) = data.get_temp::<egui::Pos2>(id) else {
            return false;
        };
        if pressed || Some(saved) != pos {
            data.remove::<egui::Pos2>(id);
            return false;
        }
        true
    })
}

// Keep motions before search or composition. Subsequent input belongs to the field.
fn capture_zen_keys(input: &mut egui::InputState, ctx: &ZenShortcutContext) -> (Vec<Cmd>, bool) {
    let mut found = Vec::new();
    let mut search = false;
    let mut captured_key: Option<egui::Key> = None;
    let mut composing = false;
    input.events.retain(|event| {
        // egui-winit pairs printable keys with Text. Consume each navigation
        // letter, including motions before a composer opens in this frame.
        if let (Some(key), egui::Event::Text(text)) = (captured_key.take(), event)
            && (text.eq_ignore_ascii_case(key.symbol_or_name())
                || (key == egui::Key::Num4 && text == "$"))
        {
            return false;
        }
        if search || composing {
            return true;
        }
        let egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return true;
        };
        if *key == egui::Key::Slash && modifiers.is_none() {
            search = true;
            captured_key = Some(*key);
            return false;
        }
        if let Some(cmd) = map_zen_shortcut(*key, *modifiers, ctx) {
            composing = matches!(cmd, Cmd::NavKey(NavKey::Comment | NavKey::Ask));
            captured_key = Some(*key);
            found.push(cmd);
            return false;
        }
        true
    });
    (found, search)
}

fn map_zen_shortcut(
    key: egui::Key,
    modifiers: egui::Modifiers,
    ctx: &ZenShortcutContext,
) -> Option<Cmd> {
    let no_ctrl_alt = !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd && !modifiers.alt;
    let plain = no_ctrl_alt && !modifiers.shift;
    let shift_only = no_ctrl_alt && modifiers.shift;
    let ctrl_only = modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd;

    let compose = plain
        && !ctx.find_open
        && matches!(
            ctx.level,
            NavLevel::Hunk | NavLevel::Line | NavLevel::Selection
        );
    match key {
        egui::Key::W if plain && ctx.level == NavLevel::Line => Some(Cmd::NavKey(NavKey::Word)),
        egui::Key::B if plain && ctx.level == NavLevel::Line => Some(Cmd::NavKey(NavKey::BackWord)),
        egui::Key::Num0 if plain && ctx.level == NavLevel::Line => {
            Some(Cmd::NavKey(NavKey::LineStart))
        }
        egui::Key::Num4 if shift_only && ctx.level == NavLevel::Line => {
            Some(Cmd::NavKey(NavKey::LineEnd))
        }
        egui::Key::H if plain => Some(Cmd::NavKey(NavKey::H)),
        egui::Key::J if plain => Some(Cmd::NavKey(NavKey::J)),
        egui::Key::K if plain => Some(Cmd::NavKey(NavKey::K)),
        egui::Key::L if plain => Some(Cmd::NavKey(NavKey::L)),
        egui::Key::C if compose => Some(Cmd::NavKey(NavKey::Comment)),
        egui::Key::A if compose => Some(Cmd::NavKey(NavKey::Ask)),
        egui::Key::V if plain => Some(Cmd::NavKey(NavKey::V)),
        egui::Key::F if plain => Some(Cmd::ToggleZenFullscreen),
        egui::Key::F if ctrl_only && ctx.level == NavLevel::Hunk && !ctx.find_open => {
            Some(Cmd::NavKey(NavKey::NextFile))
        }
        egui::Key::B if ctrl_only && ctx.level == NavLevel::Hunk && !ctx.find_open => {
            Some(Cmd::NavKey(NavKey::PrevFile))
        }
        egui::Key::F if ctrl_only && ctx.in_list && !ctx.find_open => {
            Some(Cmd::NavKey(NavKey::PageDown))
        }
        egui::Key::B if ctrl_only && ctx.in_list => Some(Cmd::NavKey(NavKey::PageUp)),
        egui::Key::Tab if plain => Some(Cmd::NavKey(NavKey::Tab)),
        egui::Key::Tab if shift_only => Some(Cmd::NavKey(NavKey::ShiftTab)),
        egui::Key::G if shift_only => Some(Cmd::NavKey(NavKey::Bottom)),
        egui::Key::G if plain => Some(Cmd::NavG),
        egui::Key::Home if plain => Some(Cmd::NavKey(NavKey::Top)),
        egui::Key::End if plain => Some(Cmd::NavKey(NavKey::Bottom)),
        egui::Key::D if ctrl_only => Some(Cmd::NavKey(NavKey::HalfPageDown)),
        egui::Key::U if ctrl_only => Some(Cmd::NavKey(NavKey::HalfPageUp)),
        egui::Key::PageDown if plain => Some(Cmd::NavKey(NavKey::PageDown)),
        egui::Key::PageUp if plain => Some(Cmd::NavKey(NavKey::PageUp)),
        egui::Key::OpenBracket if plain && ctx.is_split && !ctx.find_open => {
            Some(Cmd::SetSplitRatio(ctx.split_ratio - SPLIT_KEY_STEP))
        }
        egui::Key::CloseBracket if plain && ctx.is_split && !ctx.find_open => {
            Some(Cmd::SetSplitRatio(ctx.split_ratio + SPLIT_KEY_STEP))
        }
        egui::Key::Equals if plain && ctx.is_split && !ctx.find_open => {
            Some(Cmd::SetSplitRatio(0.5))
        }
        egui::Key::Enter
            if plain && (ctx.level == NavLevel::Selection || ctx.has_visual || ctx.hud_active) =>
        {
            Some(Cmd::NavKey(NavKey::Enter))
        }
        egui::Key::Escape
            if plain
                && !ctx.find_open
                && (ctx.level == NavLevel::Selection || ctx.has_visual || ctx.hud_active) =>
        {
            Some(Cmd::NavKey(NavKey::Escape))
        }
        _ => None,
    }
}

fn zen_map_allowed(mode: crate::ui::NavMode, hud: crate::settings::ZenHud) -> bool {
    mode == crate::ui::NavMode::Zen && hud == crate::settings::ZenHud::Shown
}

impl crate::ui::ReviewApp {
    /// Toggles Zen keyboard navigation mode, releasing widget focus and showing the minimap on entry.
    pub(super) fn toggle_zen_mode(&mut self, ctx: &egui::Context) {
        self.toggle_zen_without_ctx();
        if self.nav_mode == NavMode::Zen {
            ctx.memory_mut(|mem| {
                if let Some(focused) = mem.focused() {
                    mem.surrender_focus(focused);
                }
                mem.move_focus(egui::FocusDirection::None);
            });
        }
    }

    /// True while optional Zen Fullscreen is active (native monitor fullscreen hiding the top
    /// bar, the left sidebar, file tabs, and history buttons). The context
    /// column keeps its open, collapsed, or expanded width.
    pub(super) fn is_zen_fullscreen(&self) -> bool {
        self.session.is_some()
            && self.nav_mode == NavMode::Zen
            && self.zen_fullscreen == ZenFullscreen::Active
    }

    /// Reconciles Zen Fullscreen state with native OS fullscreen changes reported by the viewport
    /// (such as exiting monitor fullscreen through OS window controls or shortcuts).
    pub(super) fn observe_zen_fullscreen_viewport(&mut self, ctx: &egui::Context) {
        let os_is_fullscreen = ctx.input(|input| input.viewport().fullscreen);
        match self.os_fullscreen {
            OsFullscreenSync::Idle => {}
            OsFullscreenSync::Entering => {
                if self.is_zen_fullscreen() && os_is_fullscreen == Some(true) {
                    self.os_fullscreen = OsFullscreenSync::Entered;
                }
            }
            OsFullscreenSync::Entered | OsFullscreenSync::PreExisting => {
                if self.is_zen_fullscreen() && os_is_fullscreen == Some(false) {
                    self.zen_fullscreen = ZenFullscreen::Off;
                    self.os_fullscreen = OsFullscreenSync::Idle;
                    self.nav_notice = None;
                }
            }
            OsFullscreenSync::Exiting => {
                if os_is_fullscreen != Some(true) {
                    self.os_fullscreen = OsFullscreenSync::Idle;
                }
            }
        }
    }

    /// Dispatches native OS monitor fullscreen commands whenever Zen Fullscreen activates or exits.
    pub(super) fn sync_zen_fullscreen_viewport(&mut self, ctx: &egui::Context) {
        let os_is_fullscreen = ctx.input(|input| input.viewport().fullscreen);
        if self.is_zen_fullscreen() {
            match self.os_fullscreen {
                OsFullscreenSync::Idle => {
                    if os_is_fullscreen == Some(true) {
                        self.os_fullscreen = OsFullscreenSync::PreExisting;
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                        self.os_fullscreen = OsFullscreenSync::Entering;
                    }
                }
                OsFullscreenSync::Exiting => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    self.os_fullscreen = OsFullscreenSync::Entering;
                }
                OsFullscreenSync::Entering => {
                    if os_is_fullscreen == Some(true) {
                        self.os_fullscreen = OsFullscreenSync::Entered;
                    }
                }
                OsFullscreenSync::Entered | OsFullscreenSync::PreExisting => {}
            }
        } else {
            match self.os_fullscreen {
                OsFullscreenSync::Idle => {}
                OsFullscreenSync::Entering | OsFullscreenSync::Entered => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    self.os_fullscreen = if os_is_fullscreen == Some(true) {
                        OsFullscreenSync::Exiting
                    } else {
                        OsFullscreenSync::Idle
                    };
                }
                OsFullscreenSync::PreExisting => {
                    self.os_fullscreen = OsFullscreenSync::Idle;
                }
                OsFullscreenSync::Exiting => {
                    if os_is_fullscreen != Some(true) {
                        self.os_fullscreen = OsFullscreenSync::Idle;
                    }
                }
            }
        }
    }

    /// Toggles optional Zen Fullscreen while Zen mode is active.
    pub(super) fn toggle_zen_fullscreen(&mut self) {
        if self.nav_mode != NavMode::Zen {
            self.zen_fullscreen = ZenFullscreen::Off;
            return;
        }
        match self.zen_fullscreen {
            ZenFullscreen::Off => {
                self.zen_fullscreen = ZenFullscreen::Active;
                self.nav_notice = Some(("Zen Fullscreen · F to exit".to_owned(), self.frame_time));
                self.nav.reveal_at(self.frame_time);
            }
            ZenFullscreen::Active => {
                self.zen_fullscreen = ZenFullscreen::Off;
                self.nav_notice = None;
            }
        }
    }

    pub(super) fn toggle_zen_without_ctx(&mut self) {
        match self.nav_mode {
            NavMode::Off => {
                self.nav_mode = NavMode::Zen;
                if self.nav.level() == NavLevel::File
                    && matches!(
                        self.session.as_ref().map(|s| &s.center),
                        Some(Center::Diff { .. })
                    )
                {
                    self.nav_sync_hunk(self.session.as_ref().and_then(|s| s.highlight_side));
                }
                if let Some(session) = &self.session
                    && session.highlight_line.is_some()
                {
                    self.nav
                        .sync_diff_layout_for_side(self.diff_mode, session.highlight_side);
                } else {
                    self.nav.sync_diff_layout(self.diff_mode);
                }
                self.nav.reveal_at(self.frame_time);
            }
            NavMode::Zen => {
                self.nav_mode = NavMode::Off;
                if let Some(ctx) = self.repaint_ctx.get() {
                    ctx.data_mut(|data| data.remove::<egui::Pos2>(hover_pause_id()));
                }
                self.zen_fullscreen = ZenFullscreen::Off;
                self.nav.exit_zen();
                self.nav_notice = None;
                if self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.source == crate::shell::DraftSource::Zen)
                {
                    self.leave_zen_draft();
                    self.review_flags.draft_focus = false;
                }
            }
        }
    }

    fn follows_zen_line(&self) -> bool {
        self.nav_mode == NavMode::Zen
            && self.nav.visual_line_range().is_none()
            && matches!(
                self.nav.level(),
                NavLevel::File | NavLevel::Hunk | NavLevel::Line
            )
    }

    pub(super) fn code_scroll_input(
        &self,
        ui: &egui::Ui,
    ) -> Option<crate::ui::text_view::ScrollInput> {
        let local_diff = self.nav_mode == NavMode::Off
            && matches!(self.session.as_ref()?.center, Center::Diff { .. });
        if !local_diff && !self.follows_zen_line() {
            return None;
        }
        let last_key = self
            .nav
            .last_key_at()
            .into_iter()
            .chain(self.marks.advanced_at)
            .max_by(f64::total_cmp);
        self.code.scroll_input(ui, last_key)
    }

    /// Update progress without revealing the hunk or changing normal-mode selection.
    pub(super) fn sync_code_position(&mut self, clicked: Option<usize>) {
        let mode = self.painted_diff_mode();
        let follow_line = self.follows_zen_line();
        if !follow_line && self.nav_mode != NavMode::Off {
            return;
        }
        let Some(session) = &mut self.session else {
            return;
        };
        if let Center::Diff { cache, .. } = &session.center
            && let Some(index) = self.code.visible_hunk(&cache.hunk_marks, mode, clicked)
        {
            self.hunk_index = Some(index);
            self.hunk_at = cache.hunk_marks[index].line;
        }
        if !follow_line {
            return;
        }
        let Some(cached) = &self.code.viewer_layout else {
            return;
        };
        let view = self.nav.file_view();
        let (mapped, side) = match &session.center {
            Center::File { cache, .. } => (&cache.mapped, None),
            Center::Diff { cache, .. }
                if view.is_split() == (cached.key.kind == crate::ui::LayoutKind::Split) =>
            {
                let mapped = if view.is_split() {
                    &cache.mapped_split
                } else {
                    &cache.mapped_unified
                };
                (mapped, view.pulse_side())
            }
            _ => return,
        };
        let source_line = |row: usize| {
            let code = mapped.rows.get(row)?;
            if side == Some(1) {
                code.side1
            } else {
                code.side0
            }
        };
        let line = if let Some(row) = clicked {
            source_line(row)
        } else {
            self.code.visible_rows().and_then(|rows| {
                rows.filter_map(|(distance, row)| Some((distance, source_line(row)?)))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, line)| line)
            })
        };
        // An entire screen of additions may be blank on the focused side.
        let Some(line) = line else { return };
        self.nav.set_line_cursor(line);
        session.highlight_line = Some(line);
        session.highlight_side = side;
        self.nav_line_pulse = None;
        self.jump = None;
        self.line_border_fade = Some(crate::ui::LineBorderFade {
            line,
            side,
            started: self.frame_time - LINE_BORDER_FADE_SECS,
        });
    }

    /// Syncs navigation position silently when the user picks a branch with the mouse.
    /// Does not reveal the floating keyboard HUD.
    pub(super) fn nav_sync_branch(&mut self) {
        self.nav.sync_to_branch();
    }

    /// Syncs navigation position silently when the user clicks a commit with the mouse.
    /// Does not reveal the floating keyboard HUD.
    pub(super) fn nav_sync_commit(&mut self) {
        self.nav.sync_to_commit();
    }

    pub(super) fn sync_loaded_nav_level(&mut self) {
        // Sidebar and tab commands can run while the previous document is
        // still visible. Align the level once the requested document arrives.
        if let Some(session) = &self.session {
            match (self.nav.level(), &session.center) {
                (NavLevel::File, Center::Diff { .. }) => self.nav_sync_hunk(session.highlight_side),
                (NavLevel::Hunk, Center::File { .. }) => {
                    self.nav.sync_to_file(session.highlight_line);
                }
                _ => {}
            }
        }
    }

    /// Syncs navigation position silently when the user clicks a file or tab with the mouse.
    /// Does not reveal the floating keyboard HUD.
    pub(super) fn nav_sync_file(&mut self, line: Option<u32>) {
        if matches!(
            self.session.as_ref().map(|s| &s.center),
            Some(Center::Diff { .. })
        ) {
            self.nav_sync_hunk(self.session.as_ref().and_then(|s| s.highlight_side));
        } else {
            self.nav.sync_to_file(line);
        }
    }

    /// Syncs navigation position silently for hunk navigation.
    /// Does not reveal the floating keyboard HUD.
    pub(super) fn nav_sync_hunk(&mut self, side: Option<u8>) {
        self.nav.sync_to_hunk(self.diff_mode, side);
    }

    /// Starts a bright arrival highlight on `line` (optionally scoped to one split pane `side`)
    /// that smoothly fades away after switching layouts.
    pub(super) fn start_nav_line_pulse(&mut self, side: Option<u8>, line: u32, now: f64) {
        self.nav_line_pulse = Some(crate::ui::NavLinePulse::new(side, line, now));
    }

    /// Samples the active view-switch line highlight pulse at the current frame time,
    /// requesting repaints until it has completely faded away.
    pub(super) fn active_nav_line_pulse(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<(Option<u8>, u32, f32)> {
        crate::ui::NavLinePulse::sample(&mut self.nav_line_pulse, ctx)
    }

    /// Brightness above the resting outline for the current line.
    ///
    /// Landing on a line, jumping, or switching views restarts a short hold, then the
    /// border eases down. The outline stays, quieter, after the flash is gone.
    pub(super) fn line_border_arrival(&mut self, ctx: &egui::Context) -> f32 {
        let current = self.session.as_ref().and_then(|session| {
            session
                .highlight_line
                .map(|line| (line, session.highlight_side))
        });
        let Some((line, side)) = current else {
            self.line_border_fade = None;
            return 0.0;
        };
        let now = ctx.input(|input| input.time);
        let restart = match self.line_border_fade {
            None => true,
            Some(fade) => {
                fade.line != line
                    || fade.side != side
                    || self
                        .jump
                        .as_ref()
                        .is_some_and(|jump| jump.started > fade.started)
                    || self
                        .nav_line_pulse
                        .as_ref()
                        .is_some_and(|pulse| pulse.started > fade.started)
            }
        };
        if restart {
            self.line_border_fade = Some(crate::ui::LineBorderFade {
                line,
                side,
                started: now,
            });
        }
        let Some(fade) = self.line_border_fade else {
            return 0.0;
        };
        let emphasis = line_border_emphasis(fade.started, now);
        if emphasis > 0.0 {
            ctx.request_repaint();
        }
        emphasis
    }

    pub(super) fn start_minimap_hunk_flash(&mut self, line: u32, now: f64) {
        self.code.minimap.start_minimap_hunk_flash(line, now);
        if let Some(ctx) = self.repaint_ctx.get() {
            ctx.request_repaint();
        }
    }

    /// Keeps the same screen row when the user toggles Unified / Split via the
    /// center header button.
    ///
    /// A selected line keeps its fade-away highlight. A scroll with no selected
    /// line stays on the row at the top of the viewport and does not flash
    /// line 1. The new layout is not painted on the click frame. The next frame
    /// opens already on that row, with no scroll easing. The left pane then
    /// eases open or shut.
    pub(super) fn preserve_position_after_mode_button(&mut self, mode: DiffMode) {
        let prev_mode = self.diff_mode;
        let from_view = match (
            prev_mode,
            self.session.as_ref().and_then(|s| s.highlight_side),
        ) {
            (DiffMode::Unified, _) => FileView::Unified,
            (DiffMode::Split, Some(0)) => FileView::SplitLeft,
            (DiffMode::Split, Some(1)) => FileView::SplitRight,
            (DiffMode::Split, _) => {
                if self
                    .session
                    .as_ref()
                    .and_then(|s| s.highlight_line)
                    .is_some()
                {
                    FileView::SplitRight
                } else {
                    self.nav.file_view()
                }
            }
        };
        self.diff_mode = mode;
        self.nav.sync_diff_layout_for_side(
            mode,
            match from_view {
                FileView::SplitLeft => Some(0),
                FileView::SplitRight => Some(1),
                FileView::Unified => None,
            },
        );
        let to_view = self.nav.file_view();
        // The viewport owns the ordinary scroll anchor, including a
        // reversal or wheel movement during closing. Only a focused
        // source line needs the explicit navigation landing and pulse.
        self.deferred_layout_scroll = None;
        let Some(anchor_line) = self.session.as_ref().and_then(|s| s.highlight_line) else {
            return;
        };
        let focus_hunk = self.session.as_ref().and_then(|session| {
            let Center::Diff { parsed, cache, .. } = &session.center else {
                return None;
            };
            self.hunk_index
                .filter(|idx| *idx < cache.hunk_marks.len())
                .or_else(|| {
                    nearest_mark_index_for_view(parsed, &cache.hunk_marks, anchor_line, from_view)
                })
        });
        self.preserve_position_after_view_switch(
            from_view,
            to_view,
            anchor_line,
            focus_hunk,
            self.frame_time,
        );
    }

    /// Captures Zen mode toggle (`Alt+Z` / `Ctrl+Shift+Z`) and, while Zen mode is active,
    /// captures Vim-inspired navigation shortcuts before any widgets paint so `Tab` never
    /// moves focus into inputs or toolbar buttons.
    pub(super) fn take_nav_shortcuts(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        if self.session.is_none()
            || self.picker.is_some()
            || self.command_panel.is_open()
            || egui::Popup::is_any_open(ctx)
            || ctx.egui_wants_keyboard_input()
            || self.find_has_focus(ctx)
        {
            return;
        }

        if self.can_mark_hunk()
            && let Some(action) = ctx.input_mut(marks::take_shortcut)
        {
            cmds.push(Cmd::ReviewMark(action));
            return;
        }

        if take_zen_toggle_shortcut(ctx) {
            cmds.push(Cmd::ToggleZen);
            return;
        }

        if self.nav_mode != NavMode::Zen {
            return;
        }

        if self.internal_page().is_some() && !self.pull_navigation() {
            if ctx.input_mut(|input| {
                input.modifiers.is_none() && input.consume_key(egui::Modifiers::NONE, egui::Key::F)
            }) {
                cmds.push(Cmd::ToggleZenFullscreen);
            }
            return;
        }

        // Prevent egui's begin_pass Tab / Shift+Tab focus traversal from moving focus onto
        // top-bar TextEdit or buttons while Zen mode owns keyboard navigation.
        ctx.memory_mut(|mem| {
            mem.move_focus(egui::FocusDirection::None);
        });

        let now = ctx.input(|input| input.time);
        let patch = self
            .pull_navigation()
            .then(|| self.pulls.diff_controls())
            .flatten();
        let level = if self.pull_navigation() {
            patch.map_or(NavLevel::Target, |p| p.level)
        } else {
            self.nav.level()
        };
        let shortcut_ctx = ZenShortcutContext {
            hud_active: self.pull_navigation()
                || self.nav.free_form()
                || self.nav.opacity(now) > 0.01,
            in_list: level != NavLevel::Project && (!self.in_review() || patch.is_some()),
            level,
            has_visual: patch.map_or_else(
                || {
                    self.nav.visual_line_range().is_some()
                        || self.nav.visual_commit_anchor().is_some()
                },
                |p| p.visual,
            ),
            find_open: patch.map_or_else(|| self.search.find.is_open(), |p| p.find_open),
            is_split: patch.map_or(self.diff_mode == DiffMode::Split, |p| p.split),
            split_ratio: patch.map_or(self.split_ratio, |p| p.ratio),
        };

        let (captured, search) = ctx.input_mut(|input| capture_zen_keys(input, &shortcut_ctx));
        if search || !captured.is_empty() {
            pause_symbol_hover(ctx);
        }
        for cmd in captured {
            // Resolve the search scope after any earlier movement in this frame.
            if search && matches!(cmd, Cmd::NavKey(_) | Cmd::NavG) {
                self.apply(cmd);
            } else {
                cmds.push(cmd);
            }
        }
        if search {
            if let Some(list) = self.zen_list() {
                self.toggle_command_panel(ctx, crate::ui::command_panel::PanelMode::Zen(list));
            } else if shortcut_ctx.in_list {
                cmds.push(Cmd::Palette(
                    crate::ui::command_panel::CommandId::FindInFile,
                ));
            }
        }
    }

    pub(super) fn pull_navigation(&self) -> bool {
        matches!(
            self.internal_page(),
            Some(crate::shell::InternalPage::PullRequest(_))
        ) || (self.internal_page().is_none()
            && self.side_tab == crate::ui::SideTab::Pulls
            && self.pulls.has_pulls())
    }

    /// Starts a compare or a file open for the selected row.
    /// If a load is active, stop that load and wait [`NAV_LOAD_COALESCE`]. Then load the last row.
    fn follow_nav_load(&mut self, load: DeferredNavLoad) {
        if self.view_wait.is_some() || self.deferred_nav.is_some() {
            // Stop the active load. It is for an old row.
            // If it completes, the session shows that old row.
            self.drop_in_flight_view_load();
            self.deferred_nav = Some((std::time::Instant::now() + NAV_LOAD_COALESCE, load));
            if let Some(ctx) = self.repaint_ctx.get() {
                ctx.request_repaint_after(NAV_LOAD_COALESCE);
            }
            return;
        }
        self.dispatch_nav_load(load);
    }

    pub(super) fn poll_deferred_nav_load(&mut self, ctx: &egui::Context) {
        let Some(due) = self.deferred_nav.as_ref().map(|(due, _)| *due) else {
            return;
        };
        let now = std::time::Instant::now();
        if now < due {
            ctx.request_repaint_after(due.saturating_duration_since(now));
            return;
        }
        let Some((_, load)) = self.deferred_nav.take() else {
            return;
        };
        self.dispatch_nav_load(load);
    }

    #[cfg(test)]
    pub(super) fn flush_deferred_nav_load(&mut self) {
        if let Some((_, load)) = self.deferred_nav.take() {
            self.dispatch_nav_load(load);
        }
    }

    fn dispatch_nav_load(&mut self, load: DeferredNavLoad) {
        match load {
            DeferredNavLoad::Branch(branch) => self.select_branch(branch),
            DeferredNavLoad::Commit(oid) => self.click_commit(&oid, CommitClick::Single),
            DeferredNavLoad::CommitRange {
                anchor_oid,
                target_oid,
            } => self.select_commit_range(&anchor_oid, &target_oid),
            DeferredNavLoad::RestoreBranch => self.clear_commit_selection(),
            DeferredNavLoad::File { path, landing } => {
                // J/K across a file boundary reopens the diff. Keep the pane the
                // user already chose; a fresh jump snapshot has no side and would
                // otherwise land on Split right.
                let kept_side = self.nav.file_view().pulse_side();
                self.open_nav_target(&path, JumpSource::Diff, TabTarget::Current);
                let pending = crate::ui::PendingFileLanding { landing, kept_side };
                if let Some(wait) = &mut self.view_wait {
                    wait.pending_file_landing = Some(pending);
                } else {
                    self.apply_pending_file_landing(pending);
                }
            }
        }
    }

    fn can_mark_hunk(&self) -> bool {
        if self.context_ui.open && self.context_ui.expanded {
            return false;
        }
        if self.nav_mode == NavMode::Zen {
            let at_hunk = if self.in_review() {
                self.pulls
                    .diff_controls()
                    .is_some_and(|p| p.level == NavLevel::Hunk)
            } else {
                self.nav.level() == NavLevel::Hunk && !self.pull_navigation()
            };
            if !at_hunk {
                return false;
            }
        }
        self.mark_view().current.is_some()
    }

    pub(super) fn review_hunk(
        &self,
        session: &crate::ui::Session,
        cache: &crate::ui::DiffCache,
    ) -> Option<usize> {
        // Symbol and history jumps may carry only a source line. Prefer the
        // closest changed range on that side over the initial hunk fallback.
        if self.hunk_index.is_none()
            && self.hunk_at == 0
            && let Some(line) = session.highlight_line
        {
            let Center::Diff { parsed, .. } = &session.center else {
                return None;
            };
            let view = match (self.diff_mode, session.highlight_side) {
                (DiffMode::Split, Some(0)) => FileView::SplitLeft,
                (DiffMode::Split, _) => FileView::SplitRight,
                _ => FileView::Unified,
            };
            return cache
                .hunk_marks
                .iter()
                .enumerate()
                .min_by_key(|(_, mark)| {
                    let range = if view == FileView::SplitLeft {
                        mark.removed
                    } else {
                        mark.added
                    };
                    if let Some((start, end)) = range {
                        (line.abs_diff(line.clamp(start, end)), false)
                    } else {
                        let anchor = super::events::hunk_line_for_view(
                            parsed,
                            mark,
                            view,
                            Some(&cache.unified),
                        );
                        (anchor.map_or(u32::MAX, |n| n.abs_diff(line)), true)
                    }
                })
                .map(|(index, _)| index);
        }
        cache.active_hunk_index(self.hunk_index, self.hunk_at)
    }

    fn mark_diff(&self) -> Option<marks::Diff<'_>> {
        let session = self.session.as_ref()?;
        if self.in_review() {
            return self.pulls.mark_diff(&session.root);
        }
        if self.internal_page().is_some() {
            return None;
        }
        let key = marks::Comparison {
            root: session.root.clone(),
            pull: None,
            base: session.before_oid().unwrap_or(&session.base_oid).to_owned(),
            head: session.review_oid.clone(),
        };
        let (current, loaded) = if let Center::Diff { path, cache, .. } = &session.center
            && self.view_wait.is_none()
            && self.deferred_nav.is_none()
        {
            let file = session.changes.iter().position(|f| f.path == *path);
            (
                file.zip(self.review_hunk(session, cache)),
                cache.hunk_marks.len(),
            )
        } else {
            (None, 0)
        };
        Some(marks::Diff {
            key,
            changes: &session.changes,
            current,
            loaded,
        })
    }

    pub(super) fn mark_view(&self) -> marks::View<'_> {
        let Some(diff) = self.mark_diff() else {
            return marks::View::default();
        };
        let files = self.marks.files(&diff.key);
        let current = files.and_then(|m| {
            diff.current
                .map(|(f, h)| m.rating(&diff.changes[f].path, h))
        });
        marks::View { files, current }
    }

    pub(super) fn sync_review_marks(&mut self, path: Option<&str>) {
        let files = self.mark_view().files;
        if self.in_review() {
            self.pulls.show_marks(files);
        } else {
            self.code.review_marks = path.and_then(|p| files?.hunks(p));
        }
    }

    fn remember_short_patch(&mut self) {
        if self.in_review() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let Center::Diff { path, cache, .. } = &session.center else {
            return;
        };
        let loaded = cache.hunk_marks.len();
        if session
            .changes
            .iter()
            .any(|f| f.path == *path && loaded < f.hunk_count)
            && let Some(diff) = self.mark_diff()
        {
            self.marks.remember_limit(diff.key, path.clone(), loaded);
        }
    }

    pub(super) fn review_mark(&mut self, action: marks::Action) {
        use marks::{Action, Rating, Target};
        self.remember_short_patch();
        let Some(diff) = self.mark_diff() else { return };
        let Some(files) = self.marks.files(&diff.key) else {
            return;
        };
        if let Action::File(i, rating) = action {
            let Some(change) = diff.changes.get(i).filter(|c| c.hunk_count > 0) else {
                return;
            };
            let path = change.path.clone();
            let name = path.rsplit('/').next().unwrap_or(&path);
            let status = match rating {
                Rating::Good => "✓ All good",
                Rating::Bad => "× All bad",
                Rating::Question => "? All marked as questions",
                Rating::Clear => "Marks cleared",
            };
            let notice = format!("{status} · {name}");
            self.marks.set(marks::Update {
                key: diff.key,
                path,
                target: Target::File(change.hunk_count),
                rating,
            });
            self.marks.notice = Some((self.frame_time, notice));
            return;
        }
        let Some((file, mut hunk)) = diff.current else {
            return;
        };
        let path = diff.changes[file].path.clone();
        let next = match action {
            Action::Jump(r) => files.find(diff.changes, (file, hunk), diff.loaded, r),
            Action::Advance(_) => files.next(diff.changes, (file, hunk), diff.loaded),
            _ => None,
        }
        .map(|(f, h)| (f, h, diff.changes[f].path.clone()));
        if let Action::Jump(r) = action {
            if next.is_none() {
                self.marks.notice =
                    Some((self.frame_time, format!("No other {} hunks", r.label())));
            }
        } else {
            let rating = match action {
                Action::Hunk(i, r) if i < diff.loaded => {
                    hunk = i;
                    files.rating(&path, i).toggle(r)
                }
                Action::Toggle(r) => files.rating(&path, hunk).toggle(r),
                Action::Advance(r) => r,
                _ => return,
            };
            let name = path.rsplit('/').next().unwrap_or(&path);
            let status = match rating {
                Rating::Clear => "Mark cleared",
                Rating::Good if next.is_none() && matches!(action, Action::Advance(_)) => {
                    if files.limited() {
                        "✓ Marked good · Some hunks unavailable"
                    } else {
                        "✓ All hunks marked good"
                    }
                }
                Rating::Good => "✓ Marked good",
                Rating::Question => "? Question",
                Rating::Bad => "× Marked bad",
            };
            let notice = format!("{status}  ·  {name}  ·  Hunk {}", hunk + 1);
            self.marks.set(marks::Update {
                key: diff.key,
                path,
                target: Target::Hunk(hunk),
                rating,
            });
            self.marks.notice = Some((self.frame_time, notice));
        }
        if matches!(action, Action::Advance(_) | Action::Jump(_)) {
            self.marks.advanced_at = Some(self.frame_time);
        }
        let Some((f, h, target)) = next else { return };
        if self.in_review() {
            self.apply(Cmd::PullRequest(crate::ui::pulls::Event::JumpHunk(f, h)));
        } else {
            let side = self.session.as_ref().and_then(|s| s.highlight_side);
            self.nav_sync_hunk(side);
            if file == f {
                self.reveal_hunk_index(h);
            } else {
                self.follow_nav_load(DeferredNavLoad::File {
                    path: target,
                    landing: FileLanding::Hunk(h),
                });
            }
        }
    }

    /// The keyboard HUD previews the first hunk before any explicit jump.
    /// The sidebar starts at that first hunk and then follows the same path as J/K.
    pub(super) fn step_changed_hunk(&mut self, key: NavKey) {
        let side = self.session.as_ref().and_then(|s| s.highlight_side);
        self.nav_sync_hunk(side);
        if key == NavKey::J
            && self.hunk_index.is_none()
            && self.hunk_at == 0
            && self.view_wait.is_none()
            && self.deferred_nav.is_none()
            && matches!(self.session.as_ref().map(|s|&s.center),Some(Center::Diff{cache,..}) if !cache.hunk_marks.is_empty())
        {
            self.reveal_hunk_index(0);
        } else {
            self.apply_nav_key(key, self.frame_time);
        }
    }

    pub(super) fn apply_nav_key(&mut self, key: NavKey, now: f64) {
        if self.pull_navigation() {
            self.nav.reveal_at(now);
            let from = self.pulls.hud_position();
            if let Some(event) = self.pulls.zen_at(Some(key), now) {
                self.apply(Cmd::PullRequest(event));
            }
            self.pulls.finish_hud_key(from, key, now);
            return;
        }
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let effect = snap.with_ctx(|ctx| {
            let mut step = *ctx;
            if self.nav.free_form()
                && let Some(session) = &self.session
            {
                step.line_text = crate::ui::nav::source_line(
                    &session.center,
                    self.nav.file_view(),
                    self.nav.line_cursor(),
                )
                .unwrap_or_default();
            }
            self.nav.on_key(key, &step, now)
        });
        if matches!(key, NavKey::Tab | NavKey::ShiftTab)
            && self.nav.visual_line_range().is_some()
            && self.nav.selection_action() == crate::shell::ComposerMode::Review
        {
            self.focus_nav_composer();
        }
        if let Some(effect) = effect {
            self.apply_nav_effect(effect, now);
        }
    }

    pub(super) fn apply_nav_g(&mut self, now: f64) {
        if self.pull_navigation() {
            self.nav.reveal_at(now);
            if let Some(event) = self.pulls.zen_at(None, now) {
                self.apply(Cmd::PullRequest(event));
            }
            return;
        }
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let effect = snap.with_ctx(|ctx| self.nav.on_g_press(ctx, now));
        if let Some(effect) = effect {
            self.apply_nav_effect(effect, now);
        }
    }

    /// Layer of the Zen Fullscreen exit pill.
    ///
    /// Tooltip sits above every Foreground area, including sticky scope headers, the
    /// progress pill, and the nav map. Those headers move themselves to the top of
    /// Foreground when they appear, which covered a Foreground pill.
    pub(super) fn zen_fullscreen_chip_layer() -> egui::LayerId {
        egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("zen-fullscreen-chip"),
        )
    }

    /// Shrinks `code` so a bottom-right progress pill sits above the exit pill.
    pub(super) fn anchor_above_chip(code: egui::Rect, chip: egui::Rect) -> egui::Rect {
        let gap = 8.0;
        if chip.height() > 4.0 && chip.height() < 96.0 && code.intersects(chip) {
            let bottom = (chip.top() - gap).max(code.top());
            if bottom > code.top() + 24.0 {
                return egui::Rect::from_min_max(code.min, egui::pos2(code.right(), bottom));
            }
        }
        code
    }

    /// Paints a compact floating exit pill at the lower-right of the code column while
    /// Zen Fullscreen is active. Sticky scope headers occupy the top of that column, and
    /// the context column owns the right side, including its hide and expand buttons.
    pub(super) fn paint_zen_fullscreen_chip(
        &self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        cmds: &mut Vec<Cmd>,
    ) -> egui::Rect {
        let layer = Self::zen_fullscreen_chip_layer();
        let chip_pos = egui::pos2(area.right() - 12.0, area.bottom() - 12.0);
        let shown = egui::Area::new(layer.id)
            .order(layer.order)
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(chip_pos)
            .constrain_to(area)
            .movable(false)
            .interactable(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(if ui.visuals().dark_mode {
                        egui::Color32::from_rgba_unmultiplied(18, 22, 30, 215)
                    } else {
                        ui.visuals().window_fill
                    })
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(110, 175, 255, 130),
                    ))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        if self.preview.is_some()
                            && let Some(cmd) =
                                super::events::version_badge(ui, self.preview.as_deref())
                        {
                            cmds.push(cmd);
                        }
                        let resp = ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Zen Fullscreen · F")
                                        .size(11.5)
                                        .color(ui.visuals().strong_text_color()),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Exit Zen Fullscreen (F) · Exit Zen mode (Alt+Z)");
                        if resp.clicked() {
                            cmds.push(Cmd::ToggleZenFullscreen);
                        }
                    });
            });
        shown.response.rect
    }

    pub(super) fn paint_nav_map(
        &mut self,
        ui: &mut egui::Ui,
        anchor: egui::Rect,
        cmds: &mut Vec<Cmd>,
    ) {
        if (self.internal_page().is_some() && !self.pull_navigation())
            || !zen_map_allowed(self.nav_mode, self.preferences.zen_hud())
        {
            return;
        }
        let now = ui.ctx().input(|input| input.time);
        if self.pull_navigation() {
            if let Some(model) = self.pulls.map(anchor, self.nav.opacity(now), now) {
                let hovered = super::events::show_nav_map(ui, &model, cmds);
                self.nav.set_hover(hovered, now);
            }
            if self.nav.needs_repaint(now) {
                ui.ctx().request_repaint();
            }
            return;
        }
        if let Some((_, shown_at)) = &self.nav_notice
            && now - *shown_at > NOTICE_SECS
        {
            self.nav_notice = None;
        }
        let Some(snap) = OwnedNavSnapshot::from_app(self) else {
            return;
        };
        let notice = self.nav_notice.as_ref().map(|(text, _)| text.as_str());
        let hovered = snap
            .with_ctx(|ctx| super::events::nav_map(ui, &self.nav, ctx, now, anchor, notice, cmds));
        #[cfg(test)]
        {
            self.zen_map_frames = self.zen_map_frames.saturating_add(1);
        }
        self.nav.set_hover(hovered, now);
        if self.nav.needs_repaint(now) {
            ui.ctx().request_repaint();
        }
    }

    /// Returns the active split-diff pane (`Some(0)` for Split left, `Some(1)` for Split right)
    /// while Zen mode is active in split layout so its text frame border can be highlighted.
    pub(super) fn nav_split_focus(&self) -> Option<u8> {
        if self.nav_mode != NavMode::Zen || self.diff_mode != DiffMode::Split {
            return None;
        }
        match self.nav.file_view() {
            FileView::SplitLeft => Some(0),
            FileView::SplitRight => Some(1),
            FileView::Unified => None,
        }
    }

    /// Returns the `(side, start_line, end_line)` highlight band for active Vim visual line mode.
    pub(super) fn nav_visual_span(&self) -> Option<(u8, u32, u32)> {
        if self.nav_mode != NavMode::Zen {
            return None;
        }
        if self.nav.free_form() {
            return None;
        }
        let (start, end) = self.nav.visual_line_range()?;
        let side = self.nav_active_side();
        Some((side, start, end))
    }

    fn nav_active_side(&self) -> u8 {
        let is_split_diff = self.diff_mode == DiffMode::Split
            && self
                .session
                .as_ref()
                .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
        if is_split_diff {
            self.nav.file_view().active_side()
        } else {
            0
        }
    }

    fn nav_line_origin(&self) -> crate::shell::LineOrigin {
        if self.diff_mode == DiffMode::Split && self.nav.file_view() == FileView::SplitLeft {
            crate::shell::LineOrigin::Base
        } else {
            crate::shell::LineOrigin::Review
        }
    }

    pub(super) fn apply_nav_effect(&mut self, effect: NavEffect, now: f64) {
        self.frame_time = now;
        match effect {
            NavEffect::SelectBranch(branch) => {
                self.follow_nav_load(DeferredNavLoad::Branch(branch));
            }
            NavEffect::SelectCommit(oid) => {
                self.follow_nav_load(DeferredNavLoad::Commit(oid));
            }
            NavEffect::SelectCommitRange {
                anchor_oid,
                target_oid,
            } => {
                self.follow_nav_load(DeferredNavLoad::CommitRange {
                    anchor_oid,
                    target_oid,
                });
            }
            NavEffect::RestoreBranchCompare => {
                self.follow_nav_load(DeferredNavLoad::RestoreBranch);
            }
            NavEffect::OpenFile { path, landing } => {
                self.follow_nav_load(DeferredNavLoad::File { path, landing });
            }
            NavEffect::SetFileView {
                view,
                from_view,
                anchor_line,
                focus_hunk,
            } => {
                self.diff_mode = if view.is_split() {
                    DiffMode::Split
                } else {
                    DiffMode::Unified
                };
                self.preserve_position_after_view_switch(
                    from_view,
                    view,
                    anchor_line,
                    focus_hunk,
                    now,
                );
            }
            NavEffect::RevealHunk(index) => {
                self.reveal_hunk_index(index);
            }
            NavEffect::FocusLine(line) => {
                if let Some(actual) = self.focus_nav_line(line)
                    && self.nav.level() == NavLevel::Line
                    && self.nav.visual_line_range().is_none()
                {
                    self.start_nav_line_pulse(self.nav.file_view().pulse_side(), actual, now);
                }
            }
            NavEffect::FocusComposer => {
                if self.nav.file_view().is_split() {
                    self.diff_mode = DiffMode::Split;
                }
                self.focus_nav_composer();
            }
        }
    }

    fn preserve_position_after_view_switch(
        &mut self,
        from_view: FileView,
        to_view: FileView,
        anchor_line: u32,
        focus_hunk: Option<usize>,
        now: f64,
    ) {
        self.arm_view_switch_land(from_view, anchor_line, focus_hunk);
        let pulse_side = to_view.pulse_side();
        if self.nav.level() == NavLevel::Hunk
            && let Some(idx) = focus_hunk
            && matches!(
                self.session.as_ref().map(|s| &s.center),
                Some(Center::Diff { .. })
            )
        {
            self.reveal_hunk_index(idx);
            if let Some(actual) = self.session.as_ref().and_then(|s| s.highlight_line) {
                self.nav.reset_file_cursor(actual);
                self.start_nav_line_pulse(pulse_side, actual, now);
            } else {
                self.nav.clear_file_cursor();
                self.nav_line_pulse = None;
                self.line_border_fade = None;
            }
            return;
        }
        let (target_line, hunk_info) = self.session.as_ref().map_or(
            (Some(anchor_line.max(1)), None),
            |session| match &session.center {
                Center::Diff { parsed, cache, .. } => {
                    let hunk_info = focus_hunk
                        .and_then(|idx| cache.hunk_marks.get(idx).map(|mark| (idx, mark.line)));
                    let mapped = map_line_between_views(parsed, from_view, to_view, anchor_line);
                    (mapped, hunk_info)
                }
                Center::File { lines, .. } => {
                    let max_line = u32::try_from(lines.len()).unwrap_or(u32::MAX).max(1);
                    (Some(anchor_line.clamp(1, max_line)), None)
                }
                Center::None => (Some(anchor_line.max(1)), None),
            },
        );
        if let Some((idx, line)) = hunk_info {
            self.hunk_at = line;
            self.hunk_index = Some(idx);
        }
        self.jump_span = None;
        if let Some(target_line) = target_line {
            if self.nav.free_form() {
                self.nav.set_line_cursor(target_line);
            } else {
                self.nav.reset_file_cursor(target_line);
            }
            let actual = self.focus_nav_line(target_line).unwrap_or(target_line);
            self.start_nav_line_pulse(pulse_side, actual, now);
        } else {
            self.nav.clear_file_cursor();
            if let Some(session) = &mut self.session {
                session.highlight_line = None;
                session.highlight_side = pulse_side;
                session.scroll_line = None;
                session.scroll_row = None;
                session.scroll_name.clear();
                session.land_name.clear();
            }
            self.nav_line_pulse = None;
            self.line_border_fade = None;
        }
        // Split panes share one scroller. A mapped neighbor can sit many rows
        // away, and an empty side has no line to scroll to. Either one would
        // move the file, or leave a jump ease running.
        self.keep_view_switch_scroll(from_view, to_view, anchor_line);
    }

    /// Keep the scroll target on the row the switch measured.
    ///
    /// Both split panes share a scroll area, so scrolling to a neighbor line
    /// slides the whole file. A switch with no row still has to cancel an
    /// ease that is already running on that area.
    fn keep_view_switch_scroll(
        &mut self,
        from_view: FileView,
        to_view: FileView,
        anchor_line: u32,
    ) {
        if self.nav.level() == NavLevel::Hunk {
            return;
        }
        if from_view.is_split() && to_view.is_split() {
            if let Some(row) = self.view_switch_row(from_view, anchor_line, None) {
                self.assign_land_row(row);
            } else {
                self.hold_landed_scroll();
            }
            return;
        }
        let has_target = self
            .session
            .as_ref()
            .is_some_and(|session| session.scroll_line.is_some() || session.scroll_row.is_some());
        if has_target {
            return;
        }
        if let Some(row) = self.row_in_destination(from_view, to_view, anchor_line) {
            self.assign_land_row(row);
        } else {
            self.hold_landed_scroll();
        }
    }

    fn assign_land_row(&mut self, row: u32) {
        if let Some(session) = &mut self.session {
            session.scroll_row = Some((row, row));
            session.scroll_line = None;
        }
    }

    fn hold_landed_scroll(&mut self) {
        if let Some(session) = &mut self.session {
            session.scroll_row = None;
            session.scroll_line = None;
            session.scroll_motion = crate::ui::ScrollMotion::Hold;
        }
    }

    /// 1-based row of `anchor_line` in `to_view`, on the side it had in `from_view`.
    fn row_in_destination(
        &self,
        from_view: FileView,
        to_view: FileView,
        anchor_line: u32,
    ) -> Option<u32> {
        if anchor_line == 0 {
            return None;
        }
        let session = self.session.as_ref()?;
        let Center::Diff { parsed, cache, .. } = &session.center else {
            return Some(anchor_line);
        };
        let mode = if to_view.is_split() {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        let side = if from_view.is_split() {
            from_view.pulse_side()
        } else {
            let on_review = cache
                .unified
                .rows
                .iter()
                .any(|row| row.new_no == Some(anchor_line));
            Some(u8::from(on_review))
        };
        super::super::text_view::diff_row_for_side_line(
            parsed,
            &cache.unified,
            anchor_line,
            mode,
            side,
        )
    }

    /// The next scroll opens on this row instead of easing toward it.
    ///
    /// `from_top` is measured from the layout still on screen, so the new
    /// view's first frame already has that row in the same place.
    fn arm_view_switch_land(
        &mut self,
        from_view: FileView,
        anchor_line: u32,
        focus_hunk: Option<usize>,
    ) {
        let row = self.view_switch_row(from_view, anchor_line, focus_hunk);
        let from_top = row.and_then(|row| self.row_viewport_offset(from_view, row));
        if let Some(session) = &mut self.session {
            session.scroll_motion = crate::ui::ScrollMotion::Land { from_top };
        }
    }

    /// 1-based viewport row the switch should keep on screen, in `from_view`.
    fn view_switch_row(
        &self,
        from_view: FileView,
        anchor_line: u32,
        focus_hunk: Option<usize>,
    ) -> Option<u32> {
        let session = self.session.as_ref()?;
        let Center::Diff { parsed, cache, .. } = &session.center else {
            return (anchor_line > 0).then_some(anchor_line);
        };
        if self.nav.level() == NavLevel::Hunk
            && let Some(mark) = focus_hunk.and_then(|idx| cache.hunk_marks.get(idx))
        {
            let layout = if from_view == FileView::Unified {
                crate::diff::DiffLayout::Unified
            } else {
                crate::diff::DiffLayout::Split
            };
            return Some(crate::diff::hunk_scroll_row(mark, layout));
        }
        let mode = if from_view == FileView::Unified {
            DiffMode::Unified
        } else {
            DiffMode::Split
        };
        super::super::text_view::diff_row_for_side_line(
            parsed,
            &cache.unified,
            anchor_line,
            mode,
            from_view.pulse_side(),
        )
    }

    /// Pixels from the viewport top to `row_1based` in the layout just painted.
    fn row_viewport_offset(&self, from_view: FileView, row_1based: u32) -> Option<f32> {
        let cached = self.code.viewer_layout.as_ref()?;
        let kind_matches = matches!(
            (cached.key.kind, from_view),
            (crate::ui::LayoutKind::Unified, FileView::Unified)
                | (
                    crate::ui::LayoutKind::Split,
                    FileView::SplitLeft | FileView::SplitRight
                )
        );
        if !kind_matches {
            return None;
        }
        let row = crate::idx(row_1based.saturating_sub(1));
        let strip = cached.layout.strips.iter().find(|placed| {
            matches!(
                placed.strip,
                crate::ui::viewer::Strip::Code { row: found, .. } if found == row
            )
        })?;
        let scroll_y = self.code.scroll_offset.map_or(0.0, |offset| offset.y);
        Some(strip.y - scroll_y)
    }

    fn focus_nav_line(&mut self, line: u32) -> Option<u32> {
        let policy = if self.nav_mode == NavMode::Zen
            && self.preferences.zen_hud() == crate::settings::ZenHud::Shown
        {
            crate::ui::ScrollPolicy::AvoidBottom(ZEN_HUD_CLEARANCE)
        } else {
            crate::ui::ScrollPolicy::IfOffscreen
        };
        let file_view = self.nav.file_view();
        let side = diff_side_for_view(file_view);
        let pulse_side = file_view.pulse_side();
        let resolved = self
            .session
            .as_ref()
            .and_then(|session| match &session.center {
                Center::Diff { parsed, .. } => {
                    let prev = highlight_side_matches_view(session.highlight_side, file_view)
                        .then_some(session.highlight_line)
                        .flatten();
                    let dir = match prev {
                        Some(prev_line) if line > prev_line => LineStepDir::Forward,
                        Some(prev_line) if line < prev_line => LineStepDir::Backward,
                        _ => LineStepDir::Nearest,
                    };
                    crate::diff::diff_side_snap_line(parsed, line, side, dir)
                }
                Center::File { .. } | Center::None => Some(line.max(1)),
            });
        let Some(actual) = resolved else {
            self.nav.clear_file_cursor();
            self.line_border_fade = None;
            if let Some(session) = &mut self.session {
                session.highlight_line = None;
                session.highlight_side = pulse_side;
                session.scroll_line = None;
                session.scroll_row = None;
                session.scroll_name.clear();
                session.land_name.clear();
            }
            return None;
        };
        if actual != line {
            self.nav.set_line_cursor(actual);
        }
        if let Some(session) = &mut self.session {
            session.highlight_line = Some(actual);
            session.highlight_side = match &session.center {
                Center::Diff { .. } => pulse_side,
                Center::File { .. } | Center::None => None,
            };
            session.scroll_line = Some(actual);
            session.scroll_row = None;
            session.scroll_policy = policy;
            session.scroll_name.clear();
            session.land_name.clear();
        }
        Some(actual)
    }

    pub(super) fn apply_pending_file_landing(&mut self, pending: crate::ui::PendingFileLanding) {
        self.nav
            .sync_diff_layout_for_side(self.diff_mode, pending.kept_side);
        if let Some(session) = &mut self.session
            && matches!(session.center, Center::Diff { .. })
        {
            session.highlight_side = pending.kept_side;
        }
        self.apply_file_landing(pending.landing);
    }

    pub(super) fn apply_file_landing(&mut self, landing: FileLanding) {
        match landing {
            FileLanding::Hunk(index) => {
                self.nav.clear_file_cursor();
                if matches!(self.session.as_ref().map(|s|&s.center),Some(Center::Diff{cache,..}) if index>=cache.hunk_marks.len())
                {
                    self.remember_short_patch();
                    self.marks.notice = Some((
                        self.frame_time,
                        format!("Hunk {} unavailable in this diff", index + 1),
                    ));
                } else {
                    self.reveal_hunk_index(index);
                }
            }
            FileLanding::Keep => {
                self.nav.clear_file_cursor();
            }
            FileLanding::FirstHunk => {
                self.nav.clear_file_cursor();
                self.reveal_hunk_index(0);
            }
            FileLanding::LastHunk => {
                self.nav.clear_file_cursor();
                let count = self
                    .session
                    .as_ref()
                    .map_or(0, |session| match &session.center {
                        Center::Diff { cache, .. } => cache.hunk_marks.len(),
                        _ => 0,
                    });
                if count > 0 {
                    self.reveal_hunk_index(count - 1);
                }
            }
        }
    }

    fn reveal_hunk_index(&mut self, index: usize) {
        let file_view = self.nav.file_view();
        let reveal = self.session.as_ref().and_then(|session| {
            let Center::Diff { parsed, cache, .. } = &session.center else {
                return None;
            };
            let mark = cache.hunk_marks.get(index)?;
            let reveal_for = |view| {
                let unified = (view == FileView::Unified).then_some(&cache.unified);
                super::events::hunk_reveal(parsed, mark, Some(index), view, unified)
            };
            let reveal = reveal_for(file_view);
            // Outside Zen, use the populated pane for added or deleted files.
            if self.nav_mode == NavMode::Off && matches!(reveal, Cmd::RevealHunk { nav: None, .. })
            {
                let other = match file_view {
                    FileView::SplitLeft => FileView::SplitRight,
                    FileView::SplitRight => FileView::SplitLeft,
                    FileView::Unified => return Some(reveal),
                };
                let fallback = reveal_for(other);
                if matches!(fallback, Cmd::RevealHunk { nav: Some(_), .. }) {
                    return Some(fallback);
                }
            }
            Some(reveal)
        });
        if let Some(Cmd::RevealHunk {
            line,
            row,
            end_row,
            nav,
            side,
            index,
        }) = reveal
        {
            let policy = if self.nav_mode == NavMode::Zen {
                crate::ui::ScrollPolicy::Center
            } else {
                crate::ui::ScrollPolicy::IfOffscreen
            };
            if side != file_view.pulse_side() {
                self.nav.sync_diff_layout_for_side(self.diff_mode, side);
            }
            self.apply_reveal_hunk(line, (row, end_row), nav, side, index, policy);
        }
    }

    fn open_nav_comment_draft(&mut self, start_line: u32, end_line: u32) {
        let Some(path) = self
            .session
            .as_ref()
            .and_then(super::session::selected_path)
            .map(str::to_owned)
        else {
            return;
        };
        let side = self.nav_active_side();
        let origin = self.nav_line_origin();
        let mut draft =
            crate::shell::ReviewDraft::from_lines(&path, start_line, end_line, side, origin);
        draft.source = crate::shell::DraftSource::Zen;
        draft.mode = self.nav.selection_action();
        self.pin_review_address(&mut draft);
        self.draft = Some(draft);
        self.review_flags.draft_scroll = true;
        self.review_flags.draft_focus = true;
    }

    /// Keep the composer in sync for both whole hunks and manual line ranges.
    pub(in crate::ui) fn sync_zen_composer(&mut self) {
        if self.nav_mode != NavMode::Zen {
            return;
        }
        if self.nav.selection_action() != crate::shell::ComposerMode::Idle
            && let Some((start, end)) = self.nav.visual_line_range()
        {
            self.ensure_zen_draft(start, end);
            return;
        }
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.source == crate::shell::DraftSource::Zen)
        {
            self.leave_zen_draft();
            self.review_flags.draft_focus = false;
        }
    }

    fn leave_zen_draft(&mut self) {
        if let Some(draft) = &mut self.draft
            && draft.has_text()
        {
            draft.source = crate::shell::DraftSource::Pointer;
        } else {
            self.draft = None;
        }
    }

    /// Copies a focused composer's mode onto the Zen map so Tab and the HUD agree.
    pub(super) fn mirror_composer_mode_to_nav(&mut self) {
        if self.nav_mode != NavMode::Zen {
            return;
        }
        // The editor consumes Tab during paint. The raw event still carries its direction.
        let tab = self.repaint_ctx.get().and_then(|ctx| {
            ctx.input(|input| {
                input.raw.events.iter().rev().find_map(|event| match event {
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some(if modifiers.shift {
                        NavKey::ShiftTab
                    } else {
                        NavKey::Tab
                    }),
                    _ => None,
                })
            })
        });
        if self.pull_navigation() {
            if let Some(key) = tab
                && self.pulls.composer_tab(key, self.frame_time)
            {
                self.nav.reveal_at(self.frame_time);
            }
            return;
        }
        let Some(mode) = self
            .draft
            .as_ref()
            .filter(|draft| draft.source == crate::shell::DraftSource::Zen)
            .map(|draft| draft.mode)
        else {
            return;
        };
        self.nav.set_composer_mode(mode, tab, self.frame_time);
    }

    fn focus_nav_composer(&mut self) {
        if self.nav.selection_action() == crate::shell::ComposerMode::Idle {
            return;
        }
        if let Some((start, end)) = self.nav.visual_line_range() {
            // A motion earlier in this frame may have changed either endpoint.
            self.review_flags.draft_focus = self.ensure_zen_draft(start, end);
            if self.review_flags.draft_focus
                && let Some(draft) = &mut self.draft
                && !draft.has_text()
            {
                draft.excerpt = self
                    .session
                    .as_ref()
                    .and_then(|session| self.nav.excerpt(&session.center));
            }
        }
    }

    /// Returns whether the draft now belongs to the requested range.
    fn ensure_zen_draft(&mut self, start_line: u32, end_line: u32) -> bool {
        let Some(path) = self
            .session
            .as_ref()
            .and_then(super::session::selected_path)
        else {
            return false;
        };
        let origin = self.nav_line_origin();
        if let Some(draft) = &mut self.draft {
            if draft.path == path
                && draft.lines == origin
                && draft.start_line == start_line
                && draft.end_line == end_line
                && draft.reply_to.is_none()
            {
                draft.mode = self.nav.selection_action();
                draft.source = crate::shell::DraftSource::Zen;
                return true;
            }
            if draft.has_text() {
                return false;
            }
        }
        self.open_nav_comment_draft(start_line, end_line);
        self.review_flags.draft_focus = false;
        true
    }
}

impl crate::ui::NavLinePulse {
    pub(in crate::ui) fn new(side: Option<u8>, line: u32, now: f64) -> Self {
        Self {
            side,
            line: line.max(1),
            started: now,
            duration: VIEW_SWITCH_PULSE_SECS,
        }
    }
    pub(in crate::ui) fn sample(
        slot: &mut Option<Self>,
        ctx: &egui::Context,
    ) -> Option<(Option<u8>, u32, f32)> {
        let pulse = (*slot)?;
        let intensity = nav_line_pulse_intensity(pulse, ctx.input(|i| i.time));
        if intensity <= 0.0 {
            *slot = None;
            return None;
        }
        ctx.request_repaint();
        Some((pulse.side, pulse.line, intensity))
    }
}

impl crate::ui::DocumentMinimap {
    /// Lights `line` on the mini-map. The highlight holds, then fades out.
    pub(in crate::ui) fn start_minimap_hunk_flash(&mut self, line: u32, now: f64) {
        if line == 0 {
            return;
        }
        self.hunk_flash = Some(crate::ui::MinimapHunkFlash {
            line,
            started: now,
            duration: MINIMAP_HUNK_FLASH_SECS,
        });
    }

    /// Samples the mini-map hunk flash and keeps the UI painting until it has faded out.
    ///
    /// The line is the hunk the navigation landed on. Intensity is `0.0` once the highlight is gone.
    pub(in crate::ui) fn active_minimap_hunk_flash(&mut self, ctx: &egui::Context) -> (u32, f32) {
        let Some(flash) = self.hunk_flash else {
            return (0, 0.0);
        };
        let now = ctx.input(|input| input.time);
        let intensity = minimap_hunk_flash_intensity(flash, now);
        if intensity <= 0.0 {
            self.hunk_flash = None;
            return (0, 0.0);
        }
        ctx.request_repaint();
        (flash.line, intensity)
    }
}

#[cfg(test)]
mod tests {
    use super::FileView;
    use super::NavKey;
    use super::NavLevel;
    use super::SplitPaneSource;
    use super::split_pane_oids;
    use crate::ui::Center;
    use crate::ui::Cmd;
    use crate::ui::DiffMode;
    use crate::ui::NavMode;
    use crate::ui::ReviewApp;
    use crate::ui::ZenFullscreen;
    use crate::ui::commits::CommitClick;
    use crate::ui::fixtures::file_session;
    use crate::ui::fixtures::regions_diff;

    #[test]
    fn split_pane_oids_follow_the_tree_each_pane_shows() {
        let branch = split_pane_oids(&SplitPaneSource {
            showing_diff: true,
            commit_range: false,
            three_dot: true,
            base_oid: "base-tip",
            review_oid: "review-tip",
            merge_base_oid: Some("merge-base"),
        });
        assert_eq!(branch, ("merge-base".to_owned(), "review-tip".to_owned()));

        let missing_merge_base = split_pane_oids(&SplitPaneSource {
            showing_diff: true,
            commit_range: false,
            three_dot: true,
            base_oid: "base-tip",
            review_oid: "review-tip",
            merge_base_oid: Some(""),
        });
        assert_eq!(
            missing_merge_base,
            ("base-tip".to_owned(), "review-tip".to_owned())
        );

        let commit_pair = split_pane_oids(&SplitPaneSource {
            showing_diff: true,
            commit_range: true,
            three_dot: true,
            base_oid: "older",
            review_oid: "newer",
            merge_base_oid: Some("stale-merge-base"),
        });
        assert_eq!(commit_pair, ("older".to_owned(), "newer".to_owned()));

        let file = split_pane_oids(&SplitPaneSource {
            showing_diff: false,
            commit_range: false,
            three_dot: true,
            base_oid: "base-tip",
            review_oid: "review-tip",
            merge_base_oid: Some("merge-base"),
        });
        assert_eq!(file, (String::new(), String::new()));
    }

    fn mark_app() -> ReviewApp {
        let mut app = test_app();
        app.nav_mode = NavMode::Off;
        let mut change = crate::ui::fixtures::changes().remove(0);
        change.path = "src/lib.rs".into();
        change.hunk_count = 3;
        app.session.as_mut().unwrap().changes = vec![change].into();
        app
    }

    #[test]
    fn review_edge_jump_prefers_the_changed_line_over_a_deletion_on_the_other_side() {
        use crate::ui::marks::{Action, Rating};
        let mut app = mark_app();
        let session = app.session.as_mut().unwrap();
        session.center = crate::ui::Center::diff(
            "src/lib.rs".into(),
            crate::diff::parse_unified("@@ -1,6 +1,3 @@\n-A\n B\n-C\n D\n-E\n-F\n+X\n"),
            crate::ui::DiffOrigin::Gitoxide,
        );
        session.highlight_line = Some(3);
        app.apply(Cmd::ReviewMark(Action::Toggle(Rating::Bad)));
        let files = app.mark_view().files.unwrap();
        assert_eq!(files.rating("src/lib.rs", 2), Rating::Bad);
        assert_eq!(files.rating("src/lib.rs", 1), Rating::Clear);
    }

    #[test]
    fn review_edge_capped_placeholder_and_partial_change_are_not_reviewable() {
        use crate::ui::marks::{Action, Rating};
        for tail in [" keep", " keep\n-old\n+partial"] {
            let mut app = mark_app();
            let session = app.session.as_mut().unwrap();
            let mut change = session.changes[0].clone();
            change.hunk_count = 1;
            session.changes = vec![change].into();
            session.center = crate::ui::Center::diff(
                "src/lib.rs".into(),
                crate::diff::parse_unified(&format!(
                    "@@ -1,5 +1,5 @@\n{tail}\n\n[diff truncated]\n"
                )),
                crate::ui::DiffOrigin::Gitoxide,
            );
            app.apply(Cmd::ReviewMark(Action::Advance(Rating::Good)));
            assert_eq!(app.mark_view().files.unwrap().count("src/lib.rs"), 0);
            assert_eq!(app.mark_view().current, None);
        }
    }

    #[test]
    fn review_edge_incomplete_document_never_reports_all_good() {
        use crate::ui::marks::{Action, Rating};
        let mut app = mark_app();
        let session = app.session.as_mut().unwrap();
        session.center = crate::ui::Center::diff(
            "src/lib.rs".into(),
            crate::diff::parse_unified("@@ -1,6 +1,6 @@\n-A\n+X\n B\n\n[diff truncated]\n"),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.apply(Cmd::ReviewMark(Action::Advance(Rating::Good)));
        assert_eq!(app.mark_view().files.unwrap().count("src/lib.rs"), 1);
        assert!(!app.marks.notice.as_ref().unwrap().1.contains("All hunks"));
    }

    #[test]
    fn review_edge_unavailable_landing_is_reported() {
        let mut app = mark_app();
        app.apply_file_landing(crate::ui::nav::FileLanding::Hunk(9));
        assert!(
            app.marks
                .notice
                .as_ref()
                .is_some_and(|(_, text)| text.contains("unavailable"))
        );
    }

    #[test]
    fn flags_advance_to_gaps_then_bad_then_questions_and_clear_in_place() {
        use crate::ui::marks::Rating;
        use egui::{Key, Modifiers};
        let ctx = egui::Context::default();
        let mut app = mark_app();
        app.reveal_hunk_index(0);
        let mut press = |key, mods| {
            let mut input = egui::RawInput {
                events: vec![
                    key_event(key, mods),
                    egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: false,
                        modifiers: mods,
                        repeat: false,
                    },
                ],
                ..Default::default()
            };
            if mods.shift {
                input.events.insert(0, key_event(Key::ShiftLeft, mods));
            }
            ctx.run_ui(input, |ui| {
                let mut cmds = Vec::new();
                app.take_nav_shortcuts(ui.ctx(), &mut cmds);
                for cmd in cmds {
                    app.apply(cmd);
                }
            })
            .drop_without_applying_deltas();
            (app.hunk_index.unwrap(), app.mark_view().current.unwrap())
        };
        assert_eq!(press(Key::Q, Modifiers::NONE), (1, Rating::Clear));
        assert_eq!(press(Key::X, Modifiers::NONE), (2, Rating::Clear));
        assert_eq!(press(Key::Space, Modifiers::NONE), (1, Rating::Bad));
        assert_eq!(press(Key::Q, Modifiers::SHIFT), (0, Rating::Question));
        assert_eq!(press(Key::X, Modifiers::SHIFT), (1, Rating::Bad));
        assert_eq!(press(Key::Space, Modifiers::NONE), (0, Rating::Question));
        assert_eq!(press(Key::Backspace, Modifiers::NONE), (0, Rating::Clear));
    }

    #[test]
    fn feedback_stays_beside_the_reviewed_hunk_after_space_advances() {
        let ctx = egui::Context::default();
        let mut app = mark_app();
        let paint = |app: &mut ReviewApp, time, events| {
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 800.),
                )),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            let viewport = app.code.viewport.unwrap();
            let check = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Circle(c)
                    if c.center.x < viewport.left() && c.center.x > viewport.left() - 20. =>
                {
                    Some(c.center.y)
                }
                _ => None,
            });
            let labels = painted_text(&output);
            output.drop_without_applying_deltas();
            (viewport, check, labels)
        };
        let (before, empty, _) = paint(&mut app, 1., vec![]);
        assert!(empty.is_none());
        let (after, check, labels) = paint(
            &mut app,
            1.1,
            vec![key_event(egui::Key::Space, egui::Modifiers::NONE)],
        );
        assert_eq!(before, after);
        assert_eq!(app.hunk_index, Some(1));
        assert!(
            labels
                .iter()
                .any(|s| s.contains("Marked good") && s.contains("lib.rs") && s.contains("Hunk 1"))
        );
        let first = app
            .code
            .geoms
            .iter()
            .find(|row| row.line_no == Some(2))
            .unwrap();
        assert!(first.rect.y_range().contains(check.unwrap()));
        let (_, later, labels) = paint(&mut app, 4., vec![]);
        assert_eq!(later, check);
        assert!(!labels.iter().any(|s| s.contains("Marked good")));
        app.reveal_hunk_index(0);
        app.apply(Cmd::ReviewMark(crate::ui::marks::Action::Toggle(
            crate::ui::marks::Rating::Good,
        )));
        assert!(paint(&mut app, 4.1, vec![]).1.is_none());
    }

    #[test]
    fn marks_follow_a_jump_to_a_later_change() {
        let mut app = mark_app();
        app.session.as_mut().unwrap().highlight_line = Some(4);
        app.apply(Cmd::ReviewMark(crate::ui::marks::Action::Advance(
            crate::ui::marks::Rating::Good,
        )));
        let files = app.mark_view().files.unwrap();
        assert!(files.contains("src/lib.rs", 1));
        assert!(!files.contains("src/lib.rs", 0));
        assert_eq!(app.hunk_index, Some(2));
    }

    #[test]
    fn marks_yield_to_an_earlier_zen_comment_key() {
        let mut app = mark_app();
        app.nav_mode = NavMode::Zen;
        app.nav_sync_hunk(None);
        let input = egui::RawInput {
            events: vec![
                key_event(egui::Key::C, egui::Modifiers::NONE),
                key_event(egui::Key::Space, egui::Modifiers::NONE),
            ],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        ctx.run_ui(input, |ui| {
            let mut cmds = Vec::new();
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
            assert!(matches!(cmds.first(), Some(Cmd::NavKey(NavKey::Comment))));
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn marks_ignore_space_when_context_covers_the_diff() {
        let mut app = mark_app();
        app.context_ui.open = true;
        app.context_ui.expanded = true;
        assert!(!app.can_mark_hunk());
    }

    #[test]
    fn space_skips_marked_hunks_and_stops_when_finished() {
        let ctx = egui::Context::default();
        let mut app = mark_app();
        app.reveal_hunk_index(1);
        app.apply(Cmd::ReviewMark(crate::ui::marks::Action::Toggle(
            crate::ui::marks::Rating::Good,
        )));
        app.reveal_hunk_index(0);
        let space = |app: &mut ReviewApp, repeat| {
            let mut event = key_event(egui::Key::Space, egui::Modifiers::NONE);
            if let egui::Event::Key { repeat: r, .. } = &mut event {
                *r = repeat;
            }
            let input = egui::RawInput {
                events: vec![event],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let mut cmds = Vec::new();
                app.take_nav_shortcuts(ui.ctx(), &mut cmds);
                for cmd in cmds {
                    app.apply(cmd);
                }
            })
            .textures_delta
            .clear();
        };
        space(&mut app, false);
        assert_eq!(app.hunk_index, Some(2));
        space(&mut app, true);
        assert_eq!(
            app.mark_view().current,
            Some(crate::ui::marks::Rating::Clear)
        );
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        app.apply(Cmd::ReviewMark(crate::ui::marks::Action::Advance(
            crate::ui::marks::Rating::Good,
        )));
        assert_eq!(app.hunk_index, Some(2));
        assert_eq!(app.mark_view().files.unwrap().count("src/lib.rs"), 3);
        app.apply(Cmd::ReviewMark(crate::ui::marks::Action::Toggle(
            crate::ui::marks::Rating::Good,
        )));
        assert_eq!(
            app.mark_view().current,
            Some(crate::ui::marks::Rating::Clear)
        );
    }

    fn test_app() -> ReviewApp {
        let mut app = ReviewApp::new(None);
        let mut session = file_session(
            std::path::PathBuf::from("."),
            crate::symbols::SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\nfn b() {}\nfn c() {}\n",
        );
        session.center = Center::diff(
            "src/lib.rs".to_owned(),
            regions_diff(3),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.session = Some(session);
        app.nav_mode = NavMode::Zen;
        app
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn zen_line_actions_focus_the_cursor_or_selection_without_typing_the_key() {
        use crate::shell::{ComposerMode, LineOrigin};
        use egui::Key;
        let patch =
            "@@ -10,5 +20,6 @@\n before\n-old\n-older\n+new\n+newer\n+newest\n after\n last\n";
        for (keys, mode, range) in [
            (&[Key::C][..], ComposerMode::Review, (12, 12)),
            (&[Key::V, Key::K, Key::A], ComposerMode::Ask, (11, 12)),
            (
                &[Key::V, Key::J, Key::L, Key::C],
                ComposerMode::Review,
                (12, 13),
            ),
        ] {
            let mut app = diff_test_app(patch);
            for key in [NavKey::L, NavKey::ShiftTab, NavKey::L, NavKey::J] {
                app.apply_nav_key(key, 1.);
            }
            assert_eq!(app.nav.line_cursor(), 12);
            let mut input = egui::RawInput::default();
            for &key in keys {
                input.events.push(key_event(key, egui::Modifiers::NONE));
                input
                    .events
                    .push(egui::Event::Text(key.symbol_or_name().to_lowercase()));
            }
            input.events.push(egui::Event::Text("Hello".into()));
            egui::Context::default()
                .run_ui(input, |ui| {
                    app.apply_navigation_shortcuts(ui.ctx());
                    ui.input(|i| {
                        assert!(
                            matches!(i.events.as_slice(), [egui::Event::Text(s)] if s == "Hello")
                        );
                    });
                })
                .drop_without_applying_deltas();
            let draft = app.draft.unwrap();
            assert_eq!(draft.mode, mode);
            assert_eq!(draft.lines, LineOrigin::Base);
            assert_eq!((draft.start_line, draft.end_line), range);
            assert!(app.review_flags.draft_focus);
        }
    }

    #[test]
    fn zen_line_actions_focus_the_extended_range_over_an_empty_draft() {
        let mut app = test_app();
        for key in [NavKey::L, NavKey::L, NavKey::V, NavKey::Ask] {
            app.apply_nav_key(key, 1.);
        }
        app.sync_zen_composer();
        let start = app.draft.as_ref().unwrap().start_line;
        app.review_flags.draft_focus = false;

        // Both keys arrive before the next paint.
        app.apply_nav_key(NavKey::J, 1.1);
        app.apply_nav_key(NavKey::Comment, 1.1);
        app.sync_zen_composer();
        let draft = app.draft.unwrap();
        assert_eq!((draft.start_line, draft.end_line), (start, start + 1));
        assert_eq!(draft.mode, crate::shell::ComposerMode::Review);
        assert!(app.review_flags.draft_focus);
    }

    #[test]
    fn zen_hunk_actions_focus_only_changed_lines_without_typing_the_shortcut() {
        use crate::shell::{ComposerMode, LineOrigin};
        let patch =
            "@@ -10,5 +20,6 @@\n before\n-old\n-older\n+new\n+newer\n+newest\n after\n last\n";
        for (key, text, mode, left, origin, range) in [
            (
                egui::Key::C,
                "c",
                ComposerMode::Review,
                false,
                LineOrigin::Review,
                (21, 23),
            ),
            (
                egui::Key::A,
                "a",
                ComposerMode::Ask,
                true,
                LineOrigin::Base,
                (11, 12),
            ),
        ] {
            let mut app = diff_test_app(patch);
            app.apply_nav_key(NavKey::L, 1.);
            if left {
                app.apply_nav_key(NavKey::ShiftTab, 1.1);
            }
            let input = egui::RawInput {
                events: vec![
                    key_event(egui::Key::K, egui::Modifiers::NONE),
                    egui::Event::Text("k".into()),
                    key_event(key, egui::Modifiers::NONE),
                    egui::Event::Text(text.into()),
                    egui::Event::Text("Hello".into()),
                ],
                ..Default::default()
            };
            egui::Context::default()
                .run_ui(input, |ui| {
                    app.apply_navigation_shortcuts(ui.ctx());
                    ui.input(|i| {
                        assert!(
                            matches!(i.events.as_slice(), [egui::Event::Text(s)] if s == "Hello")
                        );
                    });
                })
                .drop_without_applying_deltas();
            let draft = app.draft.as_ref().unwrap();
            assert_eq!(draft.mode, mode);
            assert_eq!(draft.lines, origin);
            assert_eq!((draft.start_line, draft.end_line), range);
            assert!(app.review_flags.draft_focus);
        }
    }

    #[test]
    fn free_form_retargets_an_empty_same_line_editor_after_moving() {
        let mut app = diff_test_app("@@ -1 +1 @@\n-old\n+hello world\n");
        for key in [
            NavKey::L,
            NavKey::L,
            NavKey::Tab,
            NavKey::Comment,
            NavKey::Word,
            NavKey::Ask,
        ] {
            app.apply_nav_key(key, 1.);
        }
        let draft = app.draft.unwrap();
        assert_eq!(draft.mode, crate::shell::ComposerMode::Ask);
        assert_eq!(
            draft.excerpt,
            Some(crate::shell::Excerpt { start: 6, end: 7 })
        );
    }

    #[test]
    fn zen_free_form_keeps_combining_marks_and_backward_endpoints() {
        use NavKey::{Ask, BackWord, Escape, H, J, K, L, LineEnd, LineStart, Tab, V, Word};
        let patch = "@@ -1 +1,4 @@\n-old\n+a\te\u{301}x word\n+\n+x\n+0123456789\n";
        let mut app = diff_test_app(patch);
        for key in [L, L, Tab, Word, V, J, J, J] {
            app.apply_nav_key(key, 1.);
        }
        let excerpt = |app: &ReviewApp| {
            app.nav
                .excerpt(&app.session.as_ref().unwrap().center)
                .unwrap()
        };
        assert_eq!(excerpt(&app), crate::shell::Excerpt { start: 2, end: 3 });
        for key in [Escape, LineEnd, H, V, K, K, K, LineStart, L, L, Ask] {
            app.apply_nav_key(key, 2.);
        }
        let draft = app.draft.as_ref().unwrap();
        let source = draft.excerpt.as_ref().unwrap();
        assert_eq!((source.start, source.end), (2, 9));
        assert_eq!((draft.start_line, draft.end_line), (1, 4));
        app.nav.finish_composing();
        assert!(app.nav.free_form());
        assert_eq!(excerpt(&app), crate::shell::Excerpt { start: 2, end: 4 });
        for key in [LineEnd, BackWord] {
            app.apply_nav_key(key, 3.);
        }
        assert_eq!(excerpt(&app), crate::shell::Excerpt { start: 6, end: 7 });
        app.apply_nav_key(Escape, 4.);
        assert!(!app.nav.free_form());
        assert_eq!(app.nav.line_cursor(), 1);
    }

    #[test]
    fn zen_after_asking_resumes_at_the_last_selected_line() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = test_app();
        run_sized_frame(&ctx, &mut app, 800., vec![], 1.);
        for key in [NavKey::L, NavKey::L, NavKey::V, NavKey::J, NavKey::Ask] {
            app.apply_nav_key(key, 1.1);
        }
        assert_eq!(app.nav.visual_line_range(), Some((2, 3)));
        app.draft.as_mut().unwrap().question = "Why?".into();
        run_sized_frame(&ctx, &mut app, 800., vec![], 1.2);
        run_sized_frame(
            &ctx,
            &mut app,
            800.,
            vec![key_event(egui::Key::Enter, egui::Modifiers::COMMAND)],
            1.3,
        );
        run_sized_frame(&ctx, &mut app, 800., vec![], 1.4);
        assert!(app.draft.is_none());
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.nav.line_cursor(), 3);
        assert_eq!(app.nav.visual_line_range(), None);
    }

    #[test]
    fn zen_hunk_actions_resume_at_the_next_hunk_after_closing() {
        for key in [egui::Key::C, egui::Key::A] {
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let mut app = test_app();
            app.apply_nav_key(NavKey::L, 1.);
            let press = |app: &mut ReviewApp, key, time| {
                run_sized_frame(
                    &ctx,
                    app,
                    800.,
                    vec![key_event(key, egui::Modifiers::NONE)],
                    time,
                );
            };
            press(&mut app, key, 1.1);
            assert!(app.draft.is_some());
            press(&mut app, egui::Key::Escape, 1.2);
            assert!(app.draft.is_none());
            press(&mut app, egui::Key::J, 1.3);
            assert_eq!(app.hunk_index, Some(1));
            press(&mut app, egui::Key::K, 1.4);
            assert_eq!(app.hunk_index, Some(0));
        }
    }

    #[test]
    fn zen_hunk_actions_leave_a_different_draft_alone() {
        let mut app = test_app();
        app.apply_nav_key(NavKey::L, 1.);
        app.open_nav_comment_draft(50, 51);
        let draft = app.draft.as_mut().unwrap();
        draft.source = crate::shell::DraftSource::Pointer;
        draft.body = "unfinished".into();
        app.review_flags.draft_focus = false;
        app.apply_nav_key(NavKey::Ask, 1.1);
        app.sync_zen_composer();
        assert!(!app.review_flags.draft_focus);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(app.draft.unwrap().body, "unfinished");
    }

    #[test]
    fn zen_hunk_actions_use_the_populated_side_instead_of_adjacent_context() {
        let mut app = diff_test_app("@@ -1,5 +1,4 @@\n a\n+added\n b\n-old\n-older\n end\n");
        app.apply_nav_key(NavKey::L, 1.);
        app.apply_nav_key(NavKey::J, 1.1);
        app.apply_nav_key(NavKey::Comment, 1.2);
        app.sync_zen_composer();
        let draft = app.draft.as_ref().unwrap();
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(draft.lines, crate::shell::LineOrigin::Base);
        assert_eq!((draft.start_line, draft.end_line), (3, 4));
    }

    #[test]
    fn zen_hunk_shortcuts_keep_paging_available() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.nav_mode = NavMode::Off;
        app.toggle_zen_without_ctx();
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        let mut cmds = Vec::new();
        let input = egui::RawInput {
            events: vec![
                key_event(egui::Key::F, egui::Modifiers::CTRL),
                key_event(egui::Key::B, egui::Modifiers::CTRL),
                key_event(egui::Key::PageDown, egui::Modifiers::NONE),
            ],
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.take_nav_shortcuts(ui.ctx(), &mut cmds))
            .drop_without_applying_deltas();
        assert!(matches!(
            cmds.as_slice(),
            [
                Cmd::NavKey(NavKey::NextFile),
                Cmd::NavKey(NavKey::PrevFile),
                Cmd::NavKey(NavKey::PageDown),
            ]
        ));
    }

    #[test]
    fn zen_search_uses_the_level_reached_before_slash_and_drops_replaced_diffs() {
        use crate::ui::command_panel::{PanelMode, ZenList};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let mut app = test_app();
        app.nav.sync_to_hunk(app.diff_mode, None);
        let frame = |app: &mut ReviewApp, keys: &[egui::Key]| {
            let input = egui::RawInput {
                events: keys
                    .iter()
                    .map(|&k| key_event(k, egui::Modifiers::NONE))
                    .collect(),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.paint_ui(ui))
                .drop_without_applying_deltas();
        };
        frame(&mut app, &[egui::Key::Slash]);
        assert!(app.command_panel.is_open());
        app.session.as_mut().unwrap().center = Center::diff(
            "other.rs".into(),
            regions_diff(2),
            crate::ui::DiffOrigin::Gitoxide,
        );
        frame(&mut app, &[]);
        assert!(!app.command_panel.is_open());
        frame(&mut app, &[egui::Key::H, egui::Key::Slash]);
        assert!(app.command_panel.is_open());
        assert_eq!(app.command_panel.mode(), PanelMode::Zen(ZenList::Branches));
    }

    #[test]
    fn zen_search_matches_both_sides_and_reveals_the_original_hunk() {
        use crate::ui::command_panel::ZenList;
        let mut app = diff_test_app("@@ -1,3 +1,3 @@\n-old\n+new\n same\n-removed\n+added\n");
        app.nav.sync_to_hunk(app.diff_mode, None);
        let source = app.zen_source(ZenList::Hunks).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for term in ["REMOVED", "added"] {
            let (hits, total) = source.search(term, &cancel);
            assert_eq!(total, 1);
            assert!(hits[0].label.contains(&term.to_lowercase()));
            app.apply(Cmd::ChooseZen(hits[0].target.clone()));
            assert_eq!(app.hunk_index, Some(1));
        }
        assert_eq!(source.search("same", &cancel).1, 0);
        app.session.as_mut().unwrap().center = Center::diff(
            "other.rs".into(),
            regions_diff(3),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.hunk_index = None;
        app.apply(Cmd::ChooseZen(
            source.search("added", &cancel).0[0].target.clone(),
        ));
        assert_eq!(app.hunk_index, None);
    }

    #[test]
    fn zen_branch_search_keeps_typed_navigation_keys_and_cancels_without_moving() {
        use crate::ui::command_panel::{ZenList, ZenTarget};
        let mut app = test_app();
        app.nav.sync_to_branch();
        app.session.as_mut().unwrap().branches = vec!["main".into(), "feature/jump".into()];
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let frame = |app: &mut ReviewApp, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960., 640.),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.paint_ui(ui))
                .drop_without_applying_deltas();
        };
        let key = |k| key_event(k, egui::Modifiers::NONE);
        frame(
            &mut app,
            vec![
                key(egui::Key::Slash),
                egui::Event::Text("/".into()),
                key(egui::Key::J),
                egui::Event::Text("j".into()),
            ],
        );
        assert!(app.command_panel.is_open());
        assert_eq!(app.command_panel.query(), "j");
        frame(&mut app, vec![egui::Event::Text("ump".into())]);
        assert_eq!(app.command_panel.query(), "jump");
        let source = app.zen_source(ZenList::Branches).unwrap();
        let (hits, total) = source.search(
            app.command_panel.query(),
            &std::sync::atomic::AtomicBool::new(false),
        );
        assert_eq!(total, 1);
        assert_eq!(hits[0].target, ZenTarget::Branch("feature/jump".into()));
        frame(&mut app, vec![key(egui::Key::Escape)]);
        assert!(!app.command_panel.is_open());
        assert_eq!(app.nav.level(), NavLevel::Target);
        assert!(app.view_wait.is_none());
    }

    #[test]
    fn one_frame_keeps_every_repeated_j() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::L, 1.05);
        assert_eq!(app.nav.level(), NavLevel::Line);
        let start = app.nav.line_cursor();
        assert!(start > 0, "entering lines places the cursor");
        app.frame_time = 1.2;
        let mut cmds = Vec::new();
        let press = |repeat: bool| egui::Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            time: Some(1.2),
            events: vec![press(false), press(true), press(true)],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
        });
        output.textures_delta.clear();
        assert_eq!(
            cmds.len(),
            3,
            "repeats in one frame must all become nav keys"
        );
        for cmd in cmds {
            app.apply(cmd);
        }
        assert_eq!(
            app.nav.line_cursor(),
            start + 3,
            "each press walks one line, including repeats"
        );
    }

    fn run_top_bar_frame(
        ctx: &egui::Context,
        app: &mut ReviewApp,
        events: Vec<egui::Event>,
        time: f64,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            app.frame_time = time;
            let mut cmds = Vec::new();
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
            egui::Panel::top("top").show(ui, |ui| app.top_bar(ui, &mut cmds));
            for cmd in cmds {
                if matches!(cmd, Cmd::ToggleZen) {
                    app.toggle_zen_mode(ui.ctx());
                } else {
                    app.apply(cmd);
                }
            }
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn annotations_follow_their_file_and_comparison() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        let frame = |app: &mut ReviewApp| {
            ctx.run_ui(egui::RawInput::default(), |ui| app.paint_ui(ui))
                .drop_without_applying_deltas();
        };
        frame(&mut app);
        app.open_nav_comment_draft(1, 2);
        let draft = app.draft.as_mut().unwrap();
        draft.mode = crate::shell::ComposerMode::Review;
        draft.body = "Still editing".into();
        let switch = |app: &mut ReviewApp, path: &str| {
            app.session.as_mut().unwrap().center = Center::diff(
                path.into(),
                regions_diff(3),
                crate::ui::DiffOrigin::Gitoxide,
            );
            frame(app);
        };
        switch(&mut app, "other.rs");
        assert!(
            app.draft.is_none(),
            "an invisible draft blocks the next file"
        );
        switch(&mut app, "src/lib.rs");
        assert_eq!(app.draft.as_ref().unwrap().body, "Still editing");
        let original = std::mem::replace(
            &mut app.session.as_mut().unwrap().review_oid,
            "b".repeat(40),
        );
        frame(&mut app);
        assert!(app.draft.is_none());
        app.session.as_mut().unwrap().review_oid = original;
        frame(&mut app);
        assert_eq!(app.draft.as_ref().unwrap().body, "Still editing");
    }
    #[test]
    fn focused_composer_mode_changes_wake_and_animate_the_stack_once() {
        use crate::ui::nav::{TransitionKind, ViewStep};
        let mut app = test_app();
        for key in [NavKey::L, NavKey::L, NavKey::V, NavKey::Ask] {
            app.apply_nav_key(key, 1.);
        }
        app.sync_zen_composer();
        app.frame_time = 5.;
        let keys = egui::Context::default();
        keys.run_ui(
            egui::RawInput {
                events: vec![key_event(egui::Key::Tab, egui::Modifiers::SHIFT)],
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        let _ = app.repaint_ctx.set(keys);
        app.draft.as_mut().unwrap().mode = crate::shell::ComposerMode::Review;
        app.mirror_composer_mode_to_nav();
        app.frame_time = 5.1;
        app.mirror_composer_mode_to_nav();
        super::OwnedNavSnapshot::from_app(&app)
            .unwrap()
            .with_ctx(|ctx| {
                let model = app.nav.model(ctx, 5.1, egui::Rect::ZERO, None).unwrap();
                assert_eq!(model.view_stack.unwrap().current, "Review comment");
                let tr = model.transition.unwrap();
                assert_eq!(tr.kind, TransitionKind::ViewSwitch(ViewStep::Prev));
                assert!(
                    tr.progress > 0.2,
                    "painting again must not restart the switch"
                );
            });
    }

    #[test]
    fn zen_visual_lines_start_idle_then_offer_ask_and_review() {
        let mut app = test_app();
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::L, 1.1);
        assert_eq!(app.nav.level(), NavLevel::Line);
        app.apply_nav_key(NavKey::V, 1.2);
        app.apply_nav_key(NavKey::J, 1.3);
        app.sync_zen_composer();
        assert!(
            app.draft.is_none(),
            "selection alone must not open a composer"
        );
        app.apply_nav_key(NavKey::Tab, 1.32);
        app.sync_zen_composer();
        assert!(app.nav.free_form() && app.draft.is_none());
        app.apply_nav_key(NavKey::Tab, 1.33);
        assert!(!app.nav.free_form());
        app.apply_nav_key(NavKey::Ask, 1.35);
        app.sync_zen_composer();
        let draft = app.draft.as_ref().expect("composer follows the selection");
        assert_eq!(draft.mode, crate::shell::ComposerMode::Ask);
        assert_eq!(draft.source, crate::shell::DraftSource::Zen);
        assert!(app.review_flags.draft_focus);
        let range = app.nav.visual_line_range().expect("visual range");
        assert_eq!((draft.start_line, draft.end_line), range);

        app.apply_nav_key(NavKey::Comment, 1.4);
        app.sync_zen_composer();
        let draft = app.draft.as_ref().expect("composer stays open");
        assert_eq!(draft.mode, crate::shell::ComposerMode::Review);
        assert_eq!(app.nav.visual_line_range(), Some(range));
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(draft.body, "");
        assert!(app.review_flags.draft_focus, "C focuses Review");

        app.apply_nav_key(NavKey::Enter, 1.5);
        assert!(app.review_flags.draft_focus);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(
            app.draft.as_ref().map(|draft| draft.mode),
            Some(crate::shell::ComposerMode::Review)
        );
    }

    #[test]
    fn tab_in_zen_mode_never_focuses_top_bar_inputs_and_cycles_views() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        assert_eq!(app.diff_mode, DiffMode::Unified);
        assert_eq!(app.nav.file_view(), FileView::Unified);

        // Warm-up frame so top_bar widgets register in egui's focus cache.
        run_top_bar_frame(&ctx, &mut app, Vec::new(), 1.0);
        assert_eq!(ctx.memory(egui::Memory::focused), None);

        app.apply_nav_key(NavKey::L, 0.9);
        // Tab -> Split right, and NO widget steals keyboard focus.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
            1.1,
        );
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(
            ctx.memory(egui::Memory::focused),
            None,
            "Tab in Zen mode must not focus top-bar TextEdit or buttons"
        );

        // Tab -> Split left.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
            1.2,
        );
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(ctx.memory(egui::Memory::focused), None);

        // Tab -> wraps back to Unified.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
            1.3,
        );
        assert_eq!(app.nav.file_view(), FileView::Unified);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        assert_eq!(ctx.memory(egui::Memory::focused), None);

        // Shift+Tab from Unified wraps straight back to Split left.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::SHIFT)],
            1.4,
        );
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(ctx.memory(egui::Memory::focused), None);
    }

    #[test]
    fn tab_outside_zen_mode_does_not_trigger_nav_switching() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.nav_mode = NavMode::Off;

        run_top_bar_frame(&ctx, &mut app, Vec::new(), 1.0);
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
            1.1,
        );
        assert_eq!(
            app.nav.file_view(),
            FileView::Unified,
            "Tab must not switch file views when Zen mode is off"
        );
    }

    #[test]
    fn mouse_actions_sync_nav_position_silently_without_showing_hud() {
        let mut app = test_app();
        // Start with the floating HUD hidden (opacity == 0).
        app.frame_time = 20.0;
        assert_eq!(app.nav.opacity(app.frame_time), 0.0);

        app.apply(Cmd::SelectBranch("main".to_owned()));
        assert_eq!(app.nav.level(), NavLevel::Target);
        assert_eq!(
            app.nav.opacity(app.frame_time),
            0.0,
            "selecting a branch with the mouse must not pop up the floating HUD"
        );

        app.apply(Cmd::ClickCommit {
            oid: "deadbeef".to_owned(),
            click: CommitClick::Single,
        });
        assert_eq!(app.nav.level(), NavLevel::Target);
        assert_eq!(
            app.nav.opacity(app.frame_time),
            0.0,
            "clicking a commit with the mouse must not pop up the floating HUD"
        );

        app.apply(Cmd::Change {
            path: "src/lib.rs".to_owned(),
            new_tab: false,
        });
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(
            app.nav.opacity(app.frame_time),
            0.0,
            "clicking a file with the mouse must not pop up the floating HUD"
        );

        app.apply(Cmd::RevealHunk {
            line: 2,
            row: 2,
            end_row: 2,
            nav: Some(2),
            side: None,
            index: Some(0),
        });
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(
            app.nav.opacity(app.frame_time),
            0.0,
            "clicking a hunk with the mouse must not pop up the floating HUD"
        );
    }

    #[test]
    fn switching_views_preserves_position_and_fades_highlight_pulse() {
        let ctx = egui::Context::default();
        let mut app = test_app();

        // Enter Hunk level and jump to hunk #1 (second hunk in the 3-region diff).
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        let start_line = app
            .session
            .as_ref()
            .and_then(|s| s.highlight_line)
            .expect("second hunk sets highlight_line");
        assert!(start_line > 1, "expected second hunk past line 1");

        // Tab -> Split right: same line, right-pane pulse starts.
        app.apply_nav_key(NavKey::Tab, 2.0);
        assert_eq!(app.diff_mode, DiffMode::Split);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(start_line)
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        assert!(
            app.session.as_ref().and_then(|s| s.scroll_row).is_some(),
            "hunk view switch scrolls to the hunk's viewport row"
        );
        assert!(
            matches!(
                app.session.as_ref().map(|session| session.scroll_motion),
                Some(crate::ui::ScrollMotion::Land { .. })
            ),
            "hunk view switch lands on the row instead of easing"
        );
        let pulse = app.nav_line_pulse.expect("view switch starts line pulse");
        assert_eq!(pulse.side, Some(1));
        assert_eq!(pulse.line, start_line);
        assert_eq!(super::nav_line_pulse_intensity(pulse, 2.0), 1.0);
        let mid = super::nav_line_pulse_intensity(pulse, 2.5);
        assert!(mid > 0.0 && mid < 1.0, "pulse should fade smoothly: {mid}");
        assert_eq!(super::nav_line_pulse_intensity(pulse, 3.2), 0.0);

        // Tab -> Split left: maps to same split row on left pane, left-pane pulse starts.
        app.apply_nav_key(NavKey::Tab, 4.0);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        let left_pulse = app.nav_line_pulse.expect("Split left starts line pulse");
        assert_eq!(left_pulse.side, Some(0));
        assert_eq!(left_pulse.started, 4.0);

        // Tab -> Unified: back to full-row pulse.
        app.apply_nav_key(NavKey::Tab, 5.0);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        let unified_pulse = app.nav_line_pulse.expect("Unified starts line pulse");
        assert_eq!(unified_pulse.side, None);
        assert_eq!(unified_pulse.started, 5.0);

        // Verify active_nav_line_pulse expires and clears cleanly after duration elapses.
        let expired = egui::RawInput {
            time: Some(7.0),
            ..Default::default()
        };
        let mut output = ctx.run_ui(expired, |ui| {
            assert_eq!(app.active_nav_line_pulse(ui.ctx()), None);
        });
        output.textures_delta.clear();
        assert!(app.nav_line_pulse.is_none());
    }

    #[test]
    fn clicking_a_scope_from_a_zen_hunk_focuses_the_scope_line() {
        let mut app = split_test_app();
        app.apply_nav_key(NavKey::L, 0.8);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        app.apply(crate::ui::Cmd::RevealScope {
            row: 2,
            line: 1,
            side: Some(0),
        });
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav.line_cursor(), 1);
    }

    #[test]
    fn revealing_a_scope_scrolls_to_the_row_and_flashes_the_line() {
        let mut app = test_app();
        app.frame_time = 4.0;
        app.apply(crate::ui::Cmd::RevealScope {
            row: 12,
            line: 40,
            side: Some(1),
        });
        assert_eq!(
            app.code.pending_minimap_scroll,
            Some(crate::ui::PendingMinimapScroll::Row(12))
        );
        let pulse = app.nav_line_pulse.expect("scope click starts a flash");
        assert_eq!(pulse.line, 40);
        assert_eq!(pulse.side, Some(1));
        assert_eq!(pulse.started, 4.0);
        let session = app.session.as_ref().expect("session");
        assert_eq!(session.highlight_line, Some(40));
        assert_eq!(session.highlight_side, Some(1));
        assert_eq!(super::nav_line_pulse_intensity(pulse, 4.0), 1.0);
        assert_eq!(
            super::nav_line_pulse_intensity(pulse, 4.0 + super::VIEW_SWITCH_PULSE_SECS + 0.05),
            0.0
        );

        app.nav_line_pulse = None;
        app.apply(crate::ui::Cmd::ScrollToRow(3));
        assert!(
            app.nav_line_pulse.is_none(),
            "a plain row scroll does not flash"
        );
    }

    #[test]
    fn current_line_border_flashes_then_fades_to_rest() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let session = app.session.as_mut().expect("session");
        session.highlight_line = Some(4);
        session.highlight_side = Some(1);

        let sample = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 240.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut emphasis = 0.0;
            let mut output = ctx.run_ui(input, |ui| {
                emphasis = app.line_border_arrival(ui.ctx());
            });
            output.textures_delta.clear();
            emphasis
        };

        assert_eq!(sample(&mut app, 1.0), 1.0);
        let mid = sample(&mut app, 1.0 + super::LINE_BORDER_FADE_SECS * 0.55);
        assert!(
            mid > 0.0 && mid < 1.0,
            "border emphasis should be fading, got {mid}"
        );
        assert_eq!(
            sample(&mut app, 1.0 + super::LINE_BORDER_FADE_SECS + 0.05),
            0.0
        );
        assert_eq!(sample(&mut app, 3.0), 0.0, "the same line stays at rest");

        app.session.as_mut().expect("session").highlight_line = Some(9);
        assert_eq!(sample(&mut app, 3.2), 1.0, "a new line restarts the flash");

        app.session.as_mut().expect("session").highlight_line = None;
        assert_eq!(sample(&mut app, 4.0), 0.0);
        app.session.as_mut().expect("session").highlight_line = Some(9);
        assert_eq!(
            sample(&mut app, 4.1),
            1.0,
            "returning to a line flashes again"
        );
    }

    #[test]
    fn current_line_flash_is_painted_then_fades_off_the_row() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let session = app.session.as_mut().expect("session");
        session.highlight_line = Some(2);
        session.highlight_side = None;

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
            let mut stroke_alpha = 0_u8;
            let mut wash_alpha = 0_u8;
            for clipped in &output.shapes {
                sample_line_flash(&clipped.shape, &mut stroke_alpha, &mut wash_alpha);
            }
            (stroke_alpha, wash_alpha)
        };

        let (stroke, wash) = paint(&mut app, 1.0);
        assert!(
            stroke >= 240 && wash >= 80,
            "arrival should tint the row and brighten the border, stroke {stroke} wash {wash}"
        );
        let (later_stroke, later_wash) = paint(&mut app, 1.0 + super::LINE_BORDER_FADE_SECS + 0.05);
        assert!(
            later_wash < 8 && later_stroke > 0 && later_stroke < stroke,
            "the tint should leave and the border should quiet down, stroke {later_stroke} wash {later_wash}"
        );
    }

    fn sample_line_flash(shape: &egui::Shape, stroke_alpha: &mut u8, wash_alpha: &mut u8) {
        match shape {
            egui::Shape::Rect(rect)
                if (rect.rect.height() - crate::ui::text_view::ROW_H).abs() < 1.5 =>
            {
                let color = rect.stroke.color;
                if rect.stroke.width >= 1.5 && color.a() >= 150 && color.b() > color.g() {
                    *stroke_alpha = (*stroke_alpha).max(color.a());
                }
                let fill = rect.fill;
                // The arrival tint is stored premultiplied, so the channels are darker than the source blue.
                if (100..=160).contains(&fill.a()) && fill.b() > fill.g() && fill.g() > fill.r() {
                    *wash_alpha = (*wash_alpha).max(fill.a());
                }
            }
            egui::Shape::Vec(list) => {
                for item in list {
                    sample_line_flash(item, stroke_alpha, wash_alpha);
                }
            }
            _ => {}
        }
    }

    /// Switching Unified to Split while a hunk is on screen must open Split
    /// with that hunk already in the same place. A later frame must not ease.
    #[test]
    fn hunk_view_switch_opens_already_on_the_row() {
        use std::fmt::Write as _;

        let mut diff = String::from("@@ -1,90 +1,88 @@\n-old_a\n-old_b\n-old_c\n+new_first\n");
        for i in 2..=40 {
            let _ = writeln!(diff, " ctx_{i}");
        }
        diff.push_str("-old_second\n+new_second\n");
        for i in 42..=90 {
            let _ = writeln!(diff, " ctx_{i}");
        }
        let parsed = crate::diff::parse_unified(&diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert!(marks.len() >= 2, "expected two hunks, got {}", marks.len());
        let unified_row = crate::idx(
            crate::diff::hunk_scroll_row(&marks[1], crate::diff::DiffLayout::Unified)
                .saturating_sub(1),
        );
        let split_row = crate::idx(
            crate::diff::hunk_scroll_row(&marks[1], crate::diff::DiffLayout::Split)
                .saturating_sub(1),
        );
        assert_ne!(
            unified_row, split_row,
            "unified hides the deletions, so the second hunk's row must differ"
        );

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            parsed,
            crate::ui::DiffOrigin::Gitoxide,
        );

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };
        let row_on_screen = |app: &ReviewApp, row: usize| -> Option<f32> {
            let viewport = app.code.viewport?;
            let geom = app
                .code
                .geoms
                .iter()
                .find(|geom| geom.row == row && geom.side == 0)
                .or_else(|| app.code.geoms.iter().find(|geom| geom.row == row))?;
            Some(geom.rect.top() - viewport.top())
        };

        paint(&mut app, 0.5);
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        for step in 0..=12 {
            paint(&mut app, 1.1 + f64::from(step) * 0.04);
        }
        let before = row_on_screen(&app, unified_row).expect("unified hunk is on screen");

        app.apply_nav_key(NavKey::Tab, 3.0);
        assert!(
            matches!(
                app.session.as_ref().map(|session| session.scroll_motion),
                Some(crate::ui::ScrollMotion::Land { from_top: Some(_) })
            ),
            "the switch records where the hunk sits before the new layout paints"
        );
        paint(&mut app, 3.0);
        assert_eq!(app.diff_mode, DiffMode::Split);
        let after = row_on_screen(&app, split_row).expect("split hunk is on screen immediately");
        assert!(
            (before - after).abs() < 2.0,
            "split opened with the hunk {after}px from the top, unified had it at {before}px"
        );
        let landed = app.code.scroll_offset.expect("split scroll").y;
        assert!(
            landed > 40.0,
            "split must not open at the top of the file, got {landed}"
        );
        for step in 1..=8 {
            paint(&mut app, 3.0 + f64::from(step) * 0.05);
        }
        let later = app.code.scroll_offset.expect("split scroll").y;
        assert!(
            (later - landed).abs() < 1.0,
            "the switch must not ease afterward, {landed} -> {later}"
        );
    }

    fn start_wheel(ctx: &egui::Context, app: &mut ReviewApp) {
        run_sized_frame(ctx, app, 720.0, Vec::new(), 1.984);
        let at = app.code.viewport.map_or(egui::pos2(640.0, 400.0), |rect| {
            rect.left_top() + egui::vec2(90.0, 100.0)
        });
        run_sized_frame(
            ctx,
            app,
            720.0,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -720.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            2.0,
        );
    }

    fn wheel_down(ctx: &egui::Context, app: &mut ReviewApp) {
        start_wheel(ctx, app);
        for step in 0..8 {
            run_sized_frame(ctx, app, 720.0, Vec::new(), 2.1 + f64::from(step) * 0.05);
        }
    }

    #[test]
    fn zen_scroll_resumes_line_navigation_at_the_visible_code() {
        let ctx = egui::Context::default();
        let mut app = line_nav_app();
        wheel_down(&ctx, &mut app);
        let y = app.code.scroll_offset.expect("scroll").y;
        assert!(y > 200.0, "the original line is offscreen");
        let middle = y + app.code.viewport.expect("viewport").height() / 2.0;
        let rows = &app
            .code
            .viewer_layout
            .as_ref()
            .expect("layout")
            .layout
            .strips;
        let line = u32::try_from(rows.partition_point(|row| row.y <= middle)).unwrap();
        assert_eq!(app.nav.line_cursor(), line);
        assert_eq!(app.session.as_ref().unwrap().highlight_line, Some(line));
        app.apply_nav_key(NavKey::J, 3.0);
        assert_eq!(app.session.as_ref().unwrap().scroll_line, Some(line + 1));
    }

    #[test]
    fn changed_files_scroll_tracks_the_visible_hunk_without_moving_the_cursor() {
        let context = " kept\n".repeat(54);
        let diff = format!(
            "@@ -1,111 +1,111 @@\n-old\n+first\n{context}-old\n+middle\n{context}-old\n+last\n"
        );
        for mode in [DiffMode::Unified, DiffMode::Split] {
            let ctx = egui::Context::default();
            let mut app = diff_test_app(&diff);
            app.toggle_zen_without_ctx();
            app.preserve_position_after_mode_button(mode);
            app.code.split_reveal.advance(0.1, 1.0);
            run_sized_frame(&ctx, &mut app, 720., Vec::new(), 1.0);
            let cursor = app.nav.line_cursor();
            let highlight = app.session.as_ref().unwrap().highlight_line;
            wheel_down(&ctx, &mut app);
            assert!(app.code.scroll_offset.unwrap().y > 200.);
            assert_eq!(app.hunk_index, Some(1), "{mode:?}");
            assert_eq!(app.hunk_at, 56);
            assert_eq!(app.nav.line_cursor(), cursor);
            assert_eq!(app.session.as_ref().unwrap().highlight_line, highlight);
            app.step_changed_hunk(NavKey::J);
            assert_eq!(app.hunk_index, Some(2));
        }
    }

    #[test]
    fn zen_scroll_resumes_hunk_navigation_at_the_visible_change() {
        let ctx = egui::Context::default();
        let context = " kept\n".repeat(54);
        let diff = format!(
            "@@ -1,111 +1,111 @@\n-old\n+first\n{context}-old\n+middle\n{context}-old\n+last\n"
        );
        let mut app = diff_test_app(&diff);
        app.apply_nav_key(NavKey::L, 1.0);
        wheel_down(&ctx, &mut app);
        assert_eq!(app.hunk_index, Some(1));
        assert_eq!(app.hunk_at, 56);
        app.apply_nav_key(NavKey::K, 3.0);
        assert_eq!(app.hunk_index, Some(0));
    }

    #[test]
    fn zen_scroll_follows_the_focused_split_pane() {
        let context = " kept\n".repeat(119);
        let diff = format!("@@ -101,120 +1,120 @@\n-old\n+new\n{context}");
        let mut app = diff_test_app(&diff);
        app.apply_nav_key(NavKey::L, 0.1);
        app.apply_nav_key(NavKey::ShiftTab, 0.1);
        app.code.split_reveal.advance(0.1, 1.0);
        app.apply_nav_key(NavKey::L, 1.1);
        wheel_down(&egui::Context::default(), &mut app);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        let line = app.nav.line_cursor();
        assert!(
            (130..180).contains(&line),
            "expected a visible base line, got {line}"
        );
        app.apply_nav_key(NavKey::K, 3.0);
        let session = app.session.as_ref().unwrap();
        assert_eq!(session.highlight_side, Some(0));
        assert_eq!(session.scroll_line, Some(line - 1));
    }

    #[test]
    fn zen_scroll_yields_to_a_key_before_the_wheel_settles() {
        let ctx = egui::Context::default();
        let mut app = line_nav_app();
        start_wheel(&ctx, &mut app);
        let line = app.nav.line_cursor();
        let before = app.code.scroll_offset.unwrap().y;
        assert!(line > 1);
        run_sized_frame(
            &ctx,
            &mut app,
            720.0,
            vec![key_event(egui::Key::J, egui::Modifiers::NONE)],
            2.016,
        );
        for step in 2..30 {
            run_sized_frame(
                &ctx,
                &mut app,
                720.0,
                Vec::new(),
                2.0 + f64::from(step) * 0.016,
            );
        }
        let after = app.code.scroll_offset.unwrap().y;
        assert!(
            (after - before).abs() < 1.0,
            "wheel moved from {before} to {after} after J"
        );
        assert_eq!(app.nav.line_cursor(), line + 1);
    }

    #[test]
    fn zen_scroll_over_an_empty_split_pane_keeps_the_cursor() {
        let additions = "+added\n".repeat(100);
        let mut app = diff_test_app(&format!(
            "@@ -101,3 +1,103 @@\n-old\n+new\n kept\n{additions} tail\n"
        ));
        app.apply_nav_key(NavKey::L, 0.1);
        app.apply_nav_key(NavKey::ShiftTab, 0.1);
        app.code.split_reveal.advance(0.1, 1.0);
        app.apply_nav_key(NavKey::L, 1.1);
        wheel_down(&egui::Context::default(), &mut app);
        assert!((101..=102).contains(&app.nav.line_cursor()));
    }

    #[test]
    fn zen_scroll_resumes_at_a_clicked_minimap_row() {
        let mut app = line_nav_app();
        let ctx = egui::Context::default();
        run_sized_frame(&ctx, &mut app, 720.0, Vec::new(), 1.5);
        app.apply(Cmd::ScrollToRow(80));
        for step in 0..10 {
            run_sized_frame(
                &ctx,
                &mut app,
                720.0,
                Vec::new(),
                2.0 + f64::from(step) * 0.05,
            );
        }
        assert!(app.code.scroll_offset.unwrap().y > 500.0);
        app.apply_nav_key(NavKey::J, 3.0);
        assert_eq!(app.session.as_ref().unwrap().scroll_line, Some(81));
    }

    #[test]
    fn zen_scroll_leaves_visual_selection_intact() {
        let mut app = line_nav_app();
        app.apply_nav_key(NavKey::V, 1.1);
        app.apply_nav_key(NavKey::J, 1.2);
        let selection = app.nav.visual_line_range().expect("visual selection");
        wheel_down(&egui::Context::default(), &mut app);
        assert_eq!(app.nav.visual_line_range(), Some(selection));
    }

    /// Scrolling into a function and clicking Split must not jump to line 1.
    ///
    /// That jump is the flash: the floating scope disappears and the arrival
    /// wash covers the first line of the new pane.
    #[test]
    fn mode_button_keeps_a_scrolled_row_without_flashing_the_top_line() {
        use std::fmt::Write as _;

        let mut diff = String::from("@@ -1,80 +1,80 @@\n");
        for i in 1..=80 {
            let _ = writeln!(diff, " line_{i}");
        }
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.nav_mode = NavMode::Off;
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(&diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        let paint = |app: &mut ReviewApp, time: f64, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };
        paint(&mut app, 0.2, Vec::new());
        let at = app
            .code
            .viewport
            .map_or(egui::pos2(640.0, 400.0), |rect| rect.center());
        paint(
            &mut app,
            0.3,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -2400.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for step in 0..8 {
            paint(&mut app, 0.4 + f64::from(step) * 0.05, Vec::new());
        }
        let before = app.code.scroll_offset.expect("scrolled").y;
        assert!(
            before > 200.0,
            "the file should leave the top, got {before}"
        );
        assert!(
            app.session
                .as_ref()
                .and_then(|s| s.highlight_line)
                .is_none()
        );
        app.frame_time = 1.0;
        app.preserve_position_after_mode_button(DiffMode::Split);
        assert!(
            app.nav_line_pulse.is_none(),
            "no selected line, so the switch must not flash one"
        );
        assert!(
            app.session
                .as_ref()
                .and_then(|s| s.highlight_line)
                .is_none()
        );
        paint(&mut app, 1.0, Vec::new());
        let after = app.code.scroll_offset.expect("split scroll").y;
        assert!(
            (after - before).abs() < 4.0,
            "split must open on the same row, {before} -> {after}"
        );
        for step in 0..6 {
            paint(&mut app, 1.2 + f64::from(step) * 0.08, Vec::new());
        }
        let open = app.code.scroll_offset.expect("open split").y;
        app.frame_time = 2.0;
        app.preserve_position_after_mode_button(DiffMode::Unified);
        assert!(app.nav_line_pulse.is_none());
        for step in 0..12 {
            paint(&mut app, 2.0 + f64::from(step) * 0.05, Vec::new());
        }
        let back = app.code.scroll_offset.expect("unified scroll").y;
        assert!(
            (back - open).abs() < 4.0,
            "unified must return to the same row, {open} -> {back}"
        );
    }

    fn paired_pane_widths(app: &ReviewApp) -> Option<(f32, f32)> {
        let row = app.code.geoms.iter().find_map(|geom| {
            (geom.side == 0
                && app
                    .code
                    .geoms
                    .iter()
                    .any(|peer| peer.row == geom.row && peer.side == 1))
            .then_some(geom.row)
        })?;
        let width = |side: u8| {
            app.code
                .geoms
                .iter()
                .find(|geom| geom.row == row && geom.side == side)
                .map(|geom| geom.rect.width())
        };
        Some((width(0)?, width(1)?))
    }

    /// Unified opens the left pane from nothing and stops at the resting width.
    /// Split closes that pane until it is gone. Switching panes does not play
    /// the same animation.
    #[test]
    fn left_pane_eases_open_and_shut() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };
        let secs = f64::from(crate::ui::text_view::SPLIT_REVEAL_SECS);

        paint(&mut app, 0.4);
        assert!(paired_pane_widths(&app).is_none(), "unified has one column");

        app.apply_nav_key(NavKey::L, 0.9);
        app.apply_nav_key(NavKey::Tab, 1.0);
        assert_eq!(app.diff_mode, DiffMode::Split);
        paint(&mut app, 1.0);
        let (closed, right) = paired_pane_widths(&app).expect("split rows on the first frame");
        assert!(closed < 2.0, "the left pane starts closed, width {closed}");
        assert!(right > 200.0, "the right pane fills the row, width {right}");
        let scroll_y = app.code.scroll_offset.expect("split scroll").y;

        paint(&mut app, 1.0 + secs * 0.2);
        let (early, _) = paired_pane_widths(&app).expect("opening");
        paint(&mut app, 1.0 + secs * 0.62);
        let (peak, _) = paired_pane_widths(&app).expect("near the settle");
        paint(&mut app, 1.0 + secs + 0.05);
        let (rest, _) = paired_pane_widths(&app).expect("resting split");
        assert!(
            early > rest * 0.5,
            "20% of the time should be past halfway, {early} of {rest}"
        );
        assert!(
            peak > early && peak < rest,
            "the left pane should still be opening and must not pass the resting width, early {early}, peak {peak}, rest {rest}"
        );
        let settled_scroll = app.code.scroll_offset.expect("settled scroll").y;
        assert!(
            (settled_scroll - scroll_y).abs() < 2.0,
            "opening the pane moved the file, {scroll_y} -> {settled_scroll}"
        );

        app.apply_nav_key(NavKey::Tab, 2.0);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        paint(&mut app, 2.0);
        paint(&mut app, 2.0 + secs * 0.5);
        let (same, _) = paired_pane_widths(&app).expect("still split");
        assert!(
            (same - rest).abs() < 2.0,
            "switching panes should not resize them, {rest} -> {same}"
        );

        let mid_at = 3.0 + secs * 0.2;
        app.apply_nav_key(NavKey::Tab, 3.0);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        paint(&mut app, 3.0);
        let (full, _) = paired_pane_widths(&app).expect("still split at the start of the close");
        assert!(
            (full - rest).abs() < 2.0,
            "the close starts from the open pane, {full}"
        );
        paint(&mut app, mid_at);
        let (shrinking, _) = paired_pane_widths(&app).expect("closing");
        assert!(
            shrinking < rest * 0.55,
            "the close should be underway, {shrinking} of {rest}"
        );
        app.apply_nav_key(NavKey::ShiftTab, mid_at);
        assert_eq!(app.diff_mode, DiffMode::Split);
        paint(&mut app, mid_at);
        let (reversed, _) = paired_pane_widths(&app).expect("reversed");
        assert!(
            (reversed - shrinking).abs() < 4.0,
            "reversing continues from {shrinking}, got {reversed}"
        );
        paint(&mut app, mid_at + secs + 0.05);
        let (reopened, _) = paired_pane_widths(&app).expect("open again");
        assert!(
            (reopened - rest).abs() < 2.0,
            "the pane should finish open, {reopened} vs {rest}"
        );

        app.apply_nav_key(NavKey::Tab, 5.0);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        paint(&mut app, 5.0);
        paint(&mut app, 5.0 + secs + 0.08);
        assert!(
            paired_pane_widths(&app).is_none(),
            "the left pane is gone once the close finishes"
        );
    }

    /// The rows stay split until the left pane is gone, so a selection survives
    /// and a line step during the close is saved in unified row numbers.
    #[test]
    fn closing_keeps_the_split_selection_and_follows_a_line_step() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };
        let secs = f64::from(crate::ui::text_view::SPLIT_REVEAL_SECS);

        paint(&mut app, 0.4);
        app.apply_nav_key(NavKey::L, 0.5);
        app.apply_nav_key(NavKey::Tab, 0.6);
        app.apply_nav_key(NavKey::L, 0.7);
        assert_eq!(app.diff_mode, DiffMode::Split);
        paint(&mut app, 0.7);
        paint(&mut app, 0.7 + secs + 0.05);
        let line = app
            .session
            .as_ref()
            .and_then(|session| session.highlight_line)
            .expect("a line is current");
        app.code.selection = Some(crate::ui::CodeSelection {
            anchor: crate::ui::TextLoc { row: 1, col: 0 },
            head: crate::ui::TextLoc { row: 1, col: 3 },
            side: 1,
            dragging: false,
        });

        app.apply_nav_key(NavKey::H, 2.0);
        app.apply_nav_key(NavKey::ShiftTab, 2.1);
        app.apply_nav_key(NavKey::L, 2.15);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        app.apply_nav_key(NavKey::J, 2.2);
        let stepped = app
            .session
            .as_ref()
            .and_then(|session| session.highlight_line)
            .expect("J steps a line");
        assert_ne!(
            stepped, line,
            "J should leave the line the switch started on"
        );
        paint(&mut app, 2.2);
        assert!(
            app.code.view_key.ends_with(":split"),
            "the close still paints split rows, key {}",
            app.code.view_key
        );
        assert!(
            app.code.selection.is_some(),
            "closing must not clear a selection on every frame"
        );
        let pending = app
            .deferred_layout_scroll
            .expect("the land follows the stepped line");
        let session = app.session.as_ref().expect("session");
        let Center::Diff { parsed, cache, .. } = &session.center else {
            panic!("expected a diff");
        };
        let unified_row = crate::ui::text_view::diff_row_for_side_line(
            parsed,
            &cache.unified,
            stepped,
            DiffMode::Unified,
            session.highlight_side,
        )
        .expect("the stepped line has a unified row");
        assert_eq!(
            pending.line, unified_row,
            "the saved land is the stepped line, not the row the switch left"
        );
        assert!(pending.motion.instant());
    }

    /// Split panes share one scroller. Switching from an added line to the other
    /// pane must not slide that scroller onto the neighbor line.
    #[test]
    fn split_pane_switch_stays_on_the_shared_row() {
        use std::fmt::Write as _;

        let mut diff = String::from("@@ -1,5 +1,45 @@\n");
        for i in 1..=40 {
            let _ = writeln!(diff, "+new_{i}");
        }
        for i in 1..=5 {
            let _ = writeln!(diff, " keep_{i}");
        }
        let parsed = crate::diff::parse_unified(&diff);
        let unified = crate::diff::unified_model(&parsed.lines);
        let added_row = crate::ui::text_view::diff_row_for_side_line(
            &parsed,
            &unified,
            1,
            DiffMode::Split,
            Some(1),
        )
        .expect("new line 1 has a split row");

        let ctx = egui::Context::default();
        let mut app = diff_test_app(&diff);
        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        paint(&mut app, 0.4);
        app.apply_nav_key(NavKey::L, 0.5);
        app.apply_nav_key(NavKey::Tab, 0.6);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        app.apply_nav_key(NavKey::L, 0.7);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(1));
        for step in 0..=12 {
            paint(&mut app, 0.7 + f64::from(step) * 0.04);
        }
        let before = app.code.scroll_offset.expect("split scroll").y;

        app.nav.sync_diff_layout_for_side(DiffMode::Split, Some(0));
        app.preserve_position_after_view_switch(
            FileView::SplitRight,
            FileView::SplitLeft,
            app.nav.line_cursor(),
            app.hunk_index,
            2.0,
        );
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        let neighbor = app
            .session
            .as_ref()
            .and_then(|session| session.highlight_line)
            .expect("the other pane highlights a neighbor");
        let neighbor_row = crate::ui::text_view::diff_row_for_side_line(
            &parsed,
            &unified,
            neighbor,
            DiffMode::Split,
            Some(0),
        )
        .expect("neighbor has a row");
        assert_ne!(
            added_row, neighbor_row,
            "the neighbor must sit on a different row or this does not catch a jump"
        );
        assert_eq!(
            app.session.as_ref().and_then(|session| session.scroll_row),
            Some((added_row, added_row)),
            "the shared scroller stays on the row already on screen"
        );
        paint(&mut app, 2.0);
        let landed = app.code.scroll_offset.expect("split scroll").y;
        assert!(
            (landed - before).abs() < 2.0,
            "pane switch moved the file from {before} to {landed}"
        );
        for step in 1..=8 {
            paint(&mut app, 2.0 + f64::from(step) * 0.05);
        }
        let later = app.code.scroll_offset.expect("split scroll").y;
        assert!(
            (later - landed).abs() < 1.0,
            "pane switch eased afterward, {landed} -> {later}"
        );
    }

    /// Tabbing to a pane with no lines, while a jump ease is still running,
    /// stops that ease. The offset stays where the frame left it.
    #[test]
    fn empty_side_switch_stops_an_in_progress_ease() {
        use std::fmt::Write as _;

        let mut diff = String::from("@@ -0,0 +1,80 @@\n");
        for i in 1..=80 {
            let _ = writeln!(diff, "+line_{i}");
        }
        let ctx = egui::Context::default();
        let mut app = diff_test_app(&diff);
        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        app.apply_nav_key(NavKey::L, 0.5);
        app.apply_nav_key(NavKey::Tab, 0.6);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        app.apply_nav_key(NavKey::L, 0.7);
        assert_eq!(app.nav.level(), NavLevel::Line);
        for step in 0..=8 {
            paint(&mut app, 0.7 + f64::from(step) * 0.04);
        }
        app.apply_nav_key(NavKey::Bottom, 1.02);
        paint(&mut app, 1.06);
        let mid = app.code.scroll_offset.expect("easing scroll").y;

        app.nav.sync_diff_layout_for_side(DiffMode::Split, Some(0));
        app.preserve_position_after_view_switch(
            FileView::SplitRight,
            FileView::SplitLeft,
            app.nav.line_cursor(),
            app.hunk_index,
            1.08,
        );
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert!(
            app.session
                .as_ref()
                .is_some_and(|session| session.scroll_motion.instant()),
            "an empty pane still cancels the ease"
        );
        paint(&mut app, 1.1);
        let landed = app.code.scroll_offset.expect("landed scroll").y;
        assert!(
            (landed - mid).abs() < 2.0,
            "switching stopped the ease at {landed}, it was at {mid}"
        );
        for step in 1..=8 {
            paint(&mut app, 1.1 + f64::from(step) * 0.05);
        }
        let later = app.code.scroll_offset.expect("later scroll").y;
        assert!(
            (later - landed).abs() < 1.0,
            "the ease kept running, {landed} -> {later}"
        );
        assert!(
            later < 400.0,
            "the switch ran the ease out to the bottom of the file, offset {later}"
        );
    }

    #[test]
    fn visual_line_selection_opens_comment_draft_for_active_side() {
        let mut app = test_app();

        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::ShiftTab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        app.apply_nav_key(NavKey::L, 1.2);
        assert_eq!(app.nav.level(), NavLevel::Line);
        app.apply_nav_key(NavKey::V, 1.3);
        app.apply_nav_key(NavKey::J, 1.4);
        let span = app.nav_visual_span().expect("visual span active");
        assert_eq!(span.0, 0, "Split left highlights left/base pane (side 0)");

        app.apply_nav_key(NavKey::L, 1.5);
        app.apply_nav_key(NavKey::ShiftTab, 1.55);
        app.apply_nav_key(NavKey::Enter, 1.6);
        let draft = app.draft.expect("comment draft opened");
        assert_eq!(draft.side, 0);
        assert_eq!(draft.lines, crate::shell::LineOrigin::Base);
    }

    #[test]
    fn split_focus_border_tracks_split_left_and_split_right_in_zen_mode() {
        let mut app = test_app();
        assert_eq!(app.nav_split_focus(), None, "Unified has no split focus");

        app.apply_nav_key(NavKey::L, 0.9);
        app.apply_nav_key(NavKey::Tab, 1.0);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(app.nav_split_focus(), Some(1), "Split right focuses right");

        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav_split_focus(), Some(0), "Split left focuses left");

        app.nav_mode = NavMode::Off;
        assert_eq!(app.nav_split_focus(), None, "no split focus outside Zen");

        let viewport = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 500.0));
        let left = crate::ui::text_view::split_pane_rect(viewport, 0.5, 0);
        let right = crate::ui::text_view::split_pane_rect(viewport, 0.5, 1);
        assert!(left.right() < right.left(), "left and right panes disjoint");
        assert!((left.left() - viewport.left()).abs() < 0.5);
        assert!((right.right() - viewport.right()).abs() < 0.5);
    }

    #[test]
    fn f_toggles_zen_fullscreen_only_while_zen_mode_is_active() {
        let mut app = test_app();
        app.nav_mode = NavMode::Off;
        let ctx = egui::Context::default();

        // Plain F outside Zen mode is ignored.
        let mut cmds = Vec::new();
        let f_input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(f_input.clone(), |ui| {
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
        });
        output.textures_delta.clear();
        assert!(cmds.is_empty());
        assert!(!app.is_zen_fullscreen());

        // Plain F inside Zen mode emits ToggleZenFullscreen; Ctrl+F emits PageDown (not fullscreen).
        app.nav_mode = NavMode::Zen;
        let ctrl_f_input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(ctrl_f_input, |ui| {
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
        });
        output.textures_delta.clear();
        assert_eq!(cmds.len(), 1);
        assert!(
            matches!(cmds[0], Cmd::NavKey(NavKey::PageDown)),
            "Ctrl+F in Zen list context pages forward instead of toggling fullscreen"
        );
        cmds.clear();

        let mut output = ctx.run_ui(f_input, |ui| {
            app.take_nav_shortcuts(ui.ctx(), &mut cmds);
        });
        output.textures_delta.clear();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(cmds[0], Cmd::ToggleZenFullscreen));

        app.apply(cmds.remove(0));
        assert!(app.is_zen_fullscreen());
        assert_eq!(app.zen_fullscreen, ZenFullscreen::Active);

        // Exiting Zen mode automatically leaves Zen Fullscreen.
        app.toggle_zen_without_ctx();
        assert_eq!(app.nav_mode, NavMode::Off);
        assert_eq!(app.zen_fullscreen, ZenFullscreen::Off);
        assert!(!app.is_zen_fullscreen());
    }

    #[test]
    fn zen_fullscreen_hides_top_bar_and_sidebars_while_preserving_panel_state() {
        let mut app = test_app();
        app.context_ui.open = true;
        app.sidebar_width = Some(290.0);
        app.context_width = 370.0;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));

        // Normal Zen frame paints top bar, left sidebar, and right Context handle.
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(1.0),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input.clone(), |ui| app.paint_ui(ui));
        output.textures_delta.clear();
        assert!(
            app.left_handle_x > 100.0,
            "left sidebar visible before fullscreen"
        );
        assert!(
            app.context_handle_x.is_some(),
            "right Context sidebar visible before fullscreen"
        );

        // Enter Zen Fullscreen: top bar and left sidebar hide. Context stays at its width.
        app.toggle_zen_fullscreen();
        assert!(app.is_zen_fullscreen());
        let mut output = ctx.run_ui(input.clone(), |ui| app.paint_ui(ui));
        let full_text = painted_text(&output);
        output.textures_delta.clear();
        assert!(
            app.left_handle_x <= 1.0,
            "left sidebar hidden in Zen Fullscreen: {}",
            app.left_handle_x
        );
        let context_x = app
            .context_handle_x
            .expect("Context column stays visible in Zen Fullscreen");
        assert!(
            (context_x - (1280.0 - 370.0)).abs() < 2.0,
            "Context keeps its width, divider at {context_x}"
        );
        assert!(
            full_text.iter().any(|text| text == "Context"),
            "Context column is painted in Zen Fullscreen, got {full_text:?}"
        );
        // The exit pill is hidden on its sizing pass. The next frame places it.
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let rects = painted_text_rects(&output);
        output.textures_delta.clear();
        let chip = rects
            .iter()
            .find(|(text, _)| text == "Zen Fullscreen · F")
            .map(|(_, rect)| *rect)
            .expect("Zen Fullscreen exit pill is painted");
        let context_label = rects
            .iter()
            .find(|(text, _)| text == "Context")
            .map(|(_, rect)| *rect)
            .expect("Context title is painted");
        assert_exit_pill_sits_in_the_code_corner(chip, context_label, context_x, screen);
        assert!(app.context_ui.open, "Context open state preserved");
        assert!((app.sidebar_width.unwrap() - 290.0).abs() < f32::EPSILON);
        assert!((app.context_width - 370.0).abs() < f32::EPSILON);

        // Clicking the pill exits. The next frame restores the three columns.
        let mut output = ctx.run_ui(pointer_click(screen, 2.0, chip.center()), |ui| {
            app.paint_ui(ui);
        });
        output.textures_delta.clear();
        assert!(
            !app.is_zen_fullscreen(),
            "clicking the exit pill leaves Zen Fullscreen"
        );
        let restored = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(3.0),
            ..Default::default()
        };
        let mut output = ctx.run_ui(restored, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
        assert!(app.left_handle_x > 100.0);
        assert!(app.context_handle_x.is_some());
    }

    fn assert_exit_pill_sits_in_the_code_corner(
        chip: egui::Rect,
        context_label: egui::Rect,
        context_x: f32,
        screen: egui::Rect,
    ) {
        assert!(
            chip.right() < context_x - 4.0,
            "exit pill {chip:?} covers the context column, which starts at {context_x}"
        );
        assert!(
            chip.left() > context_x * 0.5,
            "exit pill should sit on the right of the code column, got {chip:?}"
        );
        assert!(
            chip.top() > screen.bottom() - 120.0,
            "exit pill should sit at the bottom of the code column, got {chip:?}"
        );
        assert!(
            context_label.left() + 1.0 > context_x,
            "Context title {context_label:?} should stay in the column past {context_x}"
        );
        assert!(
            !chip.intersects(context_label),
            "exit pill {chip:?} overlaps the Context title {context_label:?}"
        );
    }

    fn pointer_click(screen: egui::Rect, time: f64, pos: egui::Pos2) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        }
    }

    fn painted_text_rects(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
        fn visit(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    out.push((text.galley.job.text.clone(), rect));
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        visit(item, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            visit(&clipped.shape, &mut out);
        }
        out
    }

    fn painted_text(output: &egui::FullOutput) -> Vec<String> {
        painted_text_rects(output)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    fn paint_texts(ctx: &egui::Context, app: &mut ReviewApp, time: f64) -> Vec<String> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let texts = painted_text(&output);
        output.drop_without_applying_deltas();
        texts
    }

    #[test]
    fn zen_fullscreen_shows_only_the_code() {
        let mut app = test_app();
        app.diff_mode = DiffMode::Split;
        let ctx = egui::Context::default();
        // First frame syncs the tab label onto the open diff.
        let _ = paint_texts(&ctx, &mut app, 1.0);
        let normal = paint_texts(&ctx, &mut app, 1.1);
        let chrome = ["lib.rs diff", "Unified", "Split"];
        for label in chrome {
            assert!(
                normal.iter().any(|text| text == label),
                "windowed Zen should show {label}, got {normal:?}"
            );
        }
        assert!(
            !normal
                .iter()
                .any(|text| text == "Base on the left. Change on the right."),
            "that caption changes the code height between Unified and Split"
        );
        let normal_top = app
            .code
            .viewport
            .expect("windowed Zen paints the code")
            .top();

        app.toggle_zen_fullscreen();
        let full = paint_texts(&ctx, &mut app, 1.2);
        assert!(app.is_zen_fullscreen());
        for label in chrome {
            assert!(
                !full.iter().any(|text| text == label),
                "Zen Fullscreen should hide {label}, got {full:?}"
            );
        }
        assert!(
            full.iter().any(|text| text == "region 1"),
            "Zen Fullscreen should keep the diff rows, got {full:?}"
        );
        assert!(
            full.iter().any(|text| text == "Context"),
            "Zen Fullscreen should keep the context column, got {full:?}"
        );
        let full_viewport = app.code.viewport.expect("Zen Fullscreen paints the code");
        assert!(
            full_viewport.top() + 24.0 < normal_top,
            "code should start higher without the tabs and diff header: {} vs {normal_top}",
            full_viewport.top()
        );
        assert!(full_viewport.height() > 100.0);
    }

    #[derive(Clone, Copy)]
    enum OsWindow {
        Windowed,
        Fullscreen,
    }

    fn run_viewport_frame(
        ctx: &egui::Context,
        app: &mut ReviewApp,
        window: OsWindow,
        events: Vec<egui::Event>,
        time: f64,
    ) -> Vec<egui::ViewportCommand> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            events,
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .fullscreen = Some(matches!(window, OsWindow::Fullscreen));
        let output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        let commands = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| {
                vp.commands
                    .iter()
                    .filter(|cmd| matches!(cmd, egui::ViewportCommand::Fullscreen(_)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        output.drop_without_applying_deltas();
        commands
    }

    #[test]
    fn zen_fullscreen_requests_and_exits_native_monitor_fullscreen() {
        let mut app = test_app();
        let ctx = egui::Context::default();

        // Warm-up frame in windowed mode emits no fullscreen viewport commands.
        let cmds = run_viewport_frame(&ctx, &mut app, OsWindow::Windowed, Vec::new(), 1.0);
        assert_eq!(cmds, Vec::new(), "idle frame emits no viewport commands");

        // Pressing F enters Zen Fullscreen and requests OS monitor fullscreen once.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.1,
        );
        assert!(app.is_zen_fullscreen());
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(true)]);

        // While the OS transition is still in flight (viewport still reports windowed),
        // Zen Fullscreen stays active and does not spam Fullscreen(true).
        let cmds = run_viewport_frame(&ctx, &mut app, OsWindow::Windowed, Vec::new(), 1.2);
        assert!(app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            Vec::new(),
            "in-flight transition must not resend Fullscreen(true)"
        );

        // Once the OS confirms fullscreen, steady-state frames emit no viewport commands.
        let cmds = run_viewport_frame(&ctx, &mut app, OsWindow::Fullscreen, Vec::new(), 1.3);
        assert!(app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            Vec::new(),
            "steady-state fullscreen must not emit viewport commands"
        );

        // Pressing F exits Zen Fullscreen and requests returning to windowed mode once.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.4,
        );
        assert!(!app.is_zen_fullscreen());
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);

        // Subsequent frames emit no extra viewport commands once back in windowed mode.
        let cmds = run_viewport_frame(&ctx, &mut app, OsWindow::Windowed, Vec::new(), 1.5);
        assert_eq!(
            cmds,
            Vec::new(),
            "steady-state windowed mode must not emit viewport commands"
        );

        // Exiting Zen mode (Alt+Z) or opening Global Search (Ctrl+Shift+F) while in
        // Zen Fullscreen also exits OS monitor fullscreen.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            2.0,
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(true)]);
        let _ = run_viewport_frame(&ctx, &mut app, OsWindow::Fullscreen, Vec::new(), 2.1);

        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::Z, egui::Modifiers::ALT)],
            2.2,
        );
        assert_eq!(app.nav_mode, NavMode::Off);
        assert!(!app.is_zen_fullscreen());
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);
        let _ = run_viewport_frame(&ctx, &mut app, OsWindow::Windowed, Vec::new(), 2.3);

        // Re-enter Zen + Zen Fullscreen, then press Ctrl+Shift+F (Global Search).
        app.nav_mode = NavMode::Zen;
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            3.0,
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(true)]);
        let _ = run_viewport_frame(&ctx, &mut app, OsWindow::Fullscreen, Vec::new(), 3.1);

        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, ctrl_shift)],
            3.2,
        );
        assert!(!app.is_zen_fullscreen());
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);
    }

    #[test]
    fn exiting_os_fullscreen_externally_exits_zen_fullscreen_and_restores_chrome() {
        let mut app = test_app();
        app.context_ui.open = true;
        let ctx = egui::Context::default();

        // Enter Zen Fullscreen and observe OS fullscreen confirmation.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.0,
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(true)]);
        let _ = run_viewport_frame(&ctx, &mut app, OsWindow::Fullscreen, Vec::new(), 1.1);
        assert!(app.is_zen_fullscreen());
        assert!(app.left_handle_x <= 1.0);

        // User leaves OS fullscreen via OS chrome (viewport reports windowed again).
        let cmds = run_viewport_frame(&ctx, &mut app, OsWindow::Windowed, Vec::new(), 1.2);
        assert!(
            !app.is_zen_fullscreen(),
            "leaving OS fullscreen must exit Zen Fullscreen"
        );
        assert_eq!(
            app.nav_mode,
            NavMode::Zen,
            "leaving OS fullscreen keeps Zen navigation active"
        );
        assert!(
            app.left_handle_x > 100.0,
            "sidebars must restore immediately on the frame OS fullscreen exits"
        );
        assert_eq!(
            cmds,
            Vec::new(),
            "external OS fullscreen exit must not send a redundant Fullscreen(false)"
        );
    }

    #[test]
    fn pre_existing_os_fullscreen_is_preserved_when_exiting_zen_fullscreen() {
        let mut app = test_app();
        let ctx = egui::Context::default();

        // Window is already in OS fullscreen before Zen Fullscreen is toggled.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.0,
        );
        assert!(app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            Vec::new(),
            "already-fullscreen window needs no redundant Fullscreen(true)"
        );

        // Exiting Zen Fullscreen keeps the user's pre-existing OS fullscreen intact.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.1,
        );
        assert!(!app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            Vec::new(),
            "exiting Zen Fullscreen must not leave pre-existing OS fullscreen"
        );
    }

    #[test]
    fn rapid_toggle_during_os_fullscreen_transition_still_sends_matching_commands() {
        let mut app = test_app();
        let ctx = egui::Context::default();

        // Press F to enter, then press F again before OS confirms fullscreen.
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.0,
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(true)]);
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            1.1,
        );
        assert!(!app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            vec![egui::ViewportCommand::Fullscreen(false)],
            "toggling off before OS confirms must still cancel fullscreen"
        );

        // Re-enter and reach Confirmed fullscreen, exit, then re-enter while OS is still
        // animating out (viewport still reports Fullscreen).
        let _ = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Windowed,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            2.0,
        );
        let _ = run_viewport_frame(&ctx, &mut app, OsWindow::Fullscreen, Vec::new(), 2.1);
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            2.2,
        );
        assert_eq!(cmds, vec![egui::ViewportCommand::Fullscreen(false)]);
        let cmds = run_viewport_frame(
            &ctx,
            &mut app,
            OsWindow::Fullscreen,
            vec![key_event(egui::Key::F, egui::Modifiers::NONE)],
            2.3,
        );
        assert!(app.is_zen_fullscreen());
        assert_eq!(
            cmds,
            vec![egui::ViewportCommand::Fullscreen(true)],
            "re-entering while exiting OS fullscreen must send Fullscreen(true) instead of assuming PreExisting"
        );
    }

    #[test]
    fn gg_shift_g_home_end_and_page_keys_navigate_non_line_lists() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        // Enter Hunk level (3 hunks from `regions_diff(3)`).
        app.apply_nav_key(NavKey::L, 1.0);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        let first_hunk_line = app.hunk_at;

        // Shift+G jumps to the last hunk in the file.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::G, egui::Modifiers::SHIFT)],
            1.1,
        );
        let last_hunk_line = app.hunk_at;
        assert!(
            last_hunk_line > first_hunk_line,
            "Shift+G moved to last hunk: {first_hunk_line} -> {last_hunk_line}"
        );

        // Two plain `g` presses jump back to the first hunk.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::G, egui::Modifiers::NONE)],
            1.2,
        );
        assert_eq!(app.hunk_at, last_hunk_line, "first g only arms the chord");
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::G, egui::Modifiers::NONE)],
            1.3,
        );
        assert_eq!(app.hunk_at, first_hunk_line, "gg moved back to first hunk");

        // End / Home also jump to bottom / top of the hunk list.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::End, egui::Modifiers::NONE)],
            1.4,
        );
        assert_eq!(app.hunk_at, last_hunk_line);
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::Home, egui::Modifiers::NONE)],
            1.5,
        );
        assert_eq!(app.hunk_at, first_hunk_line);

        // PageDown / PageUp jump down / up in the hunk list.
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::PageDown, egui::Modifiers::NONE)],
            1.6,
        );
        assert_eq!(app.hunk_at, last_hunk_line);
        run_top_bar_frame(
            &ctx,
            &mut app,
            vec![key_event(egui::Key::PageUp, egui::Modifiers::NONE)],
            1.7,
        );
        assert_eq!(app.hunk_at, first_hunk_line);
    }

    fn run_sized_frame(
        ctx: &egui::Context,
        app: &mut ReviewApp,
        height: f32,
        events: Vec<egui::Event>,
        time: f64,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, height),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
    }

    fn line_nav_app() -> ReviewApp {
        let mut app = test_app();
        let lines: Vec<String> = (1..=120).map(|n| format!("let line_{n} = {n};")).collect();
        app.session.as_mut().expect("session").center =
            Center::file("src/lib.rs".to_owned(), lines, crate::ui::FileExtent::Full);
        app.apply_nav_key(NavKey::L, 1.0);
        assert_eq!(app.nav.level(), NavLevel::Line);
        app
    }

    #[test]
    fn hidden_zen_map_keeps_line_keys_and_skips_the_hud() {
        let ctx = egui::Context::default();
        let mut app = line_nav_app();
        app.preferences.settings_mut().zen_hud = crate::settings::ZenHud::Hidden;
        let before = app.nav.line_cursor();
        run_sized_frame(
            &ctx,
            &mut app,
            700.0,
            vec![key_event(egui::Key::J, egui::Modifiers::NONE)],
            2.0,
        );
        assert_eq!(app.zen_map_frames, 0);
        assert_ne!(app.nav.line_cursor(), before);
        assert_eq!(
            app.session.as_ref().expect("session").scroll_policy,
            crate::ui::ScrollPolicy::IfOffscreen
        );
        let mut shown = line_nav_app();
        shown.apply_nav_key(NavKey::J, 2.1);
        assert_eq!(
            shown.session.as_ref().expect("session").scroll_policy,
            crate::ui::ScrollPolicy::AvoidBottom(210.0)
        );
    }

    #[test]
    fn shown_zen_map_paints_and_a_larger_code_size_makes_taller_rows() {
        let ctx = egui::Context::default();
        let mut shown = line_nav_app();
        run_sized_frame(&ctx, &mut shown, 700.0, Vec::new(), 2.0);
        assert!(shown.zen_map_frames >= 1, "the map paints while Zen is on");

        let mut app = line_nav_app();
        app.preferences.settings_mut().code_size = 22.0;
        app.preferences.settings_mut().normalize();
        run_sized_frame(&ctx, &mut app, 700.0, Vec::new(), 2.1);
        run_sized_frame(&ctx, &mut app, 700.0, Vec::new(), 2.2);
        let row = app.code.geoms.first().expect("a code row").rect.height();
        let expected = app.preferences.settings().row_height();
        assert!(
            (row - expected).abs() < 0.5,
            "row {row} should follow the code size"
        );
        assert!(row > crate::ui::text_view::ROW_H);
        app.apply_nav_key(NavKey::Top, 2.3);
        run_sized_frame(&ctx, &mut app, 700.0, Vec::new(), 2.35);
        // Page navigation includes partially visible rows and accounts for wrapping.
        let page =
            crate::ui::text_view::visible_line_count(app.code.viewport, super::placed_rows(&app))
                .expect("measured page");
        let default_page =
            crate::ui::text_view::visible_line_count(app.code.viewport, None).expect("viewport");
        assert!(page < default_page);
        run_sized_frame(
            &ctx,
            &mut app,
            700.0,
            vec![key_event(egui::Key::F, egui::Modifiers::CTRL)],
            2.4,
        );
        let after = app
            .session
            .as_ref()
            .and_then(|session| session.highlight_line)
            .expect("paged line");
        assert_eq!(after, 1 + (page - 2));
    }

    #[test]
    fn ctrl_f_and_ctrl_b_page_lines_by_viewport_height() {
        let ctx = egui::Context::default();
        let mut app = line_nav_app();

        // Start at line 1 and measure the code viewport at 500px window height.
        app.apply_nav_key(NavKey::Top, 1.2);
        run_sized_frame(&ctx, &mut app, 500.0, Vec::new(), 1.3);
        let short_page =
            crate::ui::text_view::visible_line_count(app.code.viewport, super::placed_rows(&app))
                .expect("viewport measured");
        assert!(short_page > 4, "short window fits multiple lines");

        // Ctrl+F in Zen Line view pages forward by (short_page - 2) and does NOT open Find.
        run_sized_frame(
            &ctx,
            &mut app,
            500.0,
            vec![key_event(egui::Key::F, egui::Modifiers::CTRL)],
            1.4,
        );
        assert!(
            !app.search.find.is_open(),
            "Ctrl+F in Zen mode should page, not open Find"
        );
        let after_short_fwd = app
            .session
            .as_ref()
            .and_then(|s| s.highlight_line)
            .expect("line highlighted");
        assert_eq!(after_short_fwd, 1 + (short_page - 2));

        // Ctrl+B in Zen Line view pages back to line 1.
        run_sized_frame(
            &ctx,
            &mut app,
            500.0,
            vec![key_event(egui::Key::B, egui::Modifiers::CTRL)],
            1.5,
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(1));

        // Resize to a taller window (1100px): Ctrl+F now steps further based on the larger viewport.
        run_sized_frame(&ctx, &mut app, 1100.0, Vec::new(), 2.0);
        let tall_page =
            crate::ui::text_view::visible_line_count(app.code.viewport, super::placed_rows(&app))
                .expect("viewport measured");
        assert!(
            tall_page > short_page,
            "taller window fits more lines ({tall_page} > {short_page})"
        );
        run_sized_frame(
            &ctx,
            &mut app,
            1100.0,
            vec![key_event(egui::Key::F, egui::Modifiers::CTRL)],
            2.1,
        );
        let after_tall_fwd = app
            .session
            .as_ref()
            .and_then(|s| s.highlight_line)
            .expect("line highlighted");
        assert_eq!(after_tall_fwd, 1 + (tall_page - 2));
        assert!(
            after_tall_fwd > after_short_fwd,
            "taller window advances further on Ctrl+F ({after_tall_fwd} > {after_short_fwd})"
        );
    }

    #[test]
    fn ctrl_f_opens_find_outside_zen_list_context_and_via_cmd_f() {
        let ctx = egui::Context::default();
        let mut app = line_nav_app();

        // Cmd+F (macOS COMMAND without CTRL) still opens Find even in Zen Line view.
        let mac_cmd = egui::Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        run_sized_frame(
            &ctx,
            &mut app,
            1100.0,
            vec![key_event(egui::Key::F, mac_cmd)],
            1.2,
        );
        assert!(
            app.search.find.is_open(),
            "Cmd+F opens Find even in Zen mode"
        );

        // Close Find, step up to Project level: Ctrl+F falls through to Find there too.
        app.search.find = crate::ui::find::FindState::default();
        assert!(!app.search.find.is_open());
        app.apply_nav_key(NavKey::H, 1.3); // Line -> File (no hunks)
        app.apply_nav_key(NavKey::H, 1.4); // File -> Target
        app.apply_nav_key(NavKey::H, 1.5); // Target -> Project
        assert_eq!(app.nav.level(), NavLevel::Project);
        run_sized_frame(
            &ctx,
            &mut app,
            1100.0,
            vec![key_event(egui::Key::F, egui::Modifiers::CTRL)],
            1.7,
        );
        assert!(
            app.search.find.is_open(),
            "Ctrl+F at Project level falls through to Find"
        );

        // Outside Zen mode, Ctrl+F always opens Find.
        app.search.find = crate::ui::find::FindState::default();
        app.nav_mode = NavMode::Off;
        run_sized_frame(
            &ctx,
            &mut app,
            1100.0,
            vec![key_event(egui::Key::F, egui::Modifiers::CTRL)],
            1.8,
        );
        assert!(
            app.search.find.is_open(),
            "Ctrl+F outside Zen mode opens Find"
        );
    }

    #[test]
    fn branch_list_loads_line_change_stats_in_background_for_zen_nav() {
        let temp = crate::test_support::TempDir::with_files(
            "branch-stats",
            &[("lib.rs", "fn base_a() {}\nfn base_b() {}\n")],
        );
        crate::test_support::git(&temp, &["init", "-q", "-b", "main"]);
        crate::test_support::git(&temp, &["config", "user.email", "test@example.com"]);
        crate::test_support::git(&temp, &["config", "user.name", "Test"]);
        crate::test_support::git(&temp, &["add", "."]);
        crate::test_support::git(&temp, &["commit", "-qm", "base"]);

        // Second branch with +2 / -0 lines relative to main.
        crate::test_support::git(&temp, &["switch", "-qc", "feature-b"]);
        temp.write("extra.rs", "fn b1() {}\nfn b2() {}\n");
        crate::test_support::git(&temp, &["add", "extra.rs"]);
        crate::test_support::git(&temp, &["commit", "-qm", "feature-b"]);

        // Checked-out branch with +3 / -1 lines relative to main.
        crate::test_support::git(&temp, &["switch", "-q", "main"]);
        crate::test_support::git(&temp, &["switch", "-qc", "feature-a"]);
        temp.write(
            "lib.rs",
            "fn base_a() {}\nfn replaced() {}\nfn added_1() {}\nfn added_2() {}\n",
        );
        crate::test_support::git(&temp, &["commit", "-qam", "feature-a"]);

        let mut app = ReviewApp::new(Some(temp.display().to_string()));
        let ctx = egui::Context::default();
        let open_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.open_wait.is_some() && std::time::Instant::now() < open_deadline {
            app.poll_open(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.poll_open(&ctx);

        // Active branch and base branch stats are seeded immediately on open.
        let session = app.session.as_ref().expect("session opened");
        assert_eq!(session.review_branch, "feature-a");
        assert_eq!(
            session.branch_stats.get("feature-a").copied(),
            Some(crate::git::FileStat::Lines {
                added: 3,
                removed: 1,
            })
        );
        assert_eq!(
            session.branch_stats.get("main").copied(),
            Some(crate::git::FileStat::Lines {
                added: 0,
                removed: 0,
            })
        );

        // Background worker populates remaining branches without blocking the UI thread.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.branch_stats_wait.is_some() && std::time::Instant::now() < deadline {
            app.poll_branch_stats(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.poll_branch_stats(&ctx);
        assert!(
            app.branch_stats_wait.is_none(),
            "background worker finished"
        );

        let snap = super::OwnedNavSnapshot::from_app(&app).expect("snapshot");
        let stat_of = |name: &str| {
            snap.branches
                .iter()
                .find(|(b, _)| b == name)
                .map(|(_, stat)| *stat)
        };
        assert_eq!(
            stat_of("feature-a"),
            Some(crate::git::FileStat::Lines {
                added: 3,
                removed: 1,
            })
        );
        assert_eq!(
            stat_of("feature-b"),
            Some(crate::git::FileStat::Lines {
                added: 2,
                removed: 0,
            })
        );
        assert_eq!(
            stat_of("main"),
            Some(crate::git::FileStat::Lines {
                added: 0,
                removed: 0,
            })
        );
    }

    #[test]
    fn j_holds_the_branch_wheel_while_the_compare_is_still_loading() {
        let temp = crate::test_support::TempDir::new("branch-j-preview");
        crate::test_support::git(&temp, &["init", "-q", "-b", "alpha"]);
        crate::test_support::git(&temp, &["config", "user.email", "test@example.com"]);
        crate::test_support::git(&temp, &["config", "user.name", "Test"]);
        temp.write("lib.rs", "fn alpha() {}\n");
        crate::test_support::git(&temp, &["add", "lib.rs"]);
        crate::test_support::git(&temp, &["commit", "-qm", "alpha"]);
        crate::test_support::git(&temp, &["switch", "-qc", "beta"]);
        temp.write("lib.rs", "fn beta() {}\n");
        crate::test_support::git(&temp, &["commit", "-qam", "beta"]);
        crate::test_support::git(&temp, &["switch", "-qc", "gamma"]);
        temp.write("lib.rs", "fn gamma() {}\n");
        crate::test_support::git(&temp, &["commit", "-qam", "gamma"]);
        crate::test_support::git(&temp, &["switch", "-q", "alpha"]);

        let mut app = ReviewApp::open_sync_for_test(temp.display().to_string());
        let ctx = egui::Context::default();
        assert_eq!(
            app.session
                .as_ref()
                .map(|session| session.review_branch.as_str()),
            Some("alpha")
        );

        app.apply_nav_key(NavKey::H, 1.0);
        assert_eq!(app.nav.level(), NavLevel::Target);
        app.apply_nav_key(NavKey::J, 1.1);
        assert!(
            app.view_wait.is_some(),
            "J starts the branch compare without waiting for it"
        );
        assert_eq!(
            app.session
                .as_ref()
                .map(|session| session.review_branch.as_str()),
            Some("alpha"),
            "the loaded branch stays put until the compare finishes"
        );
        assert_eq!(hud_snapshot(&app, 1.15).current.title, "PR beta");

        // Another J before the first compare finishes steps from beta, not alpha.
        // The compare follows gamma; it does not start a second git job in this frame.
        app.apply_nav_key(NavKey::J, 1.2);
        assert_eq!(hud_snapshot(&app, 1.25).current.title, "PR gamma");
        assert!(
            app.view_wait.is_none(),
            "the second J drops the beta compare instead of letting it finish under the cursor"
        );
        assert_eq!(
            app.session
                .as_ref()
                .map(|session| session.review_branch.as_str()),
            Some("alpha")
        );
        app.flush_deferred_nav_load();
        assert!(
            app.view_wait.is_some(),
            "the coalesced load follows the latest branch"
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.view_wait.is_some() && std::time::Instant::now() < deadline {
            app.poll_background(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.view_wait.is_none(), "branch compare finished");
        assert_eq!(
            app.session
                .as_ref()
                .map(|session| session.review_branch.as_str()),
            Some("gamma")
        );
        assert_eq!(hud_snapshot(&app, 2.0).current.title, "PR gamma");

        let commit_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app
            .session
            .as_ref()
            .is_some_and(|session| session.history.tail == crate::ui::commits::HistoryTail::Loading)
            && std::time::Instant::now() < commit_deadline
        {
            app.poll_background(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn collect_active_line_rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Rect(rect)
                if (rect.rect.width() - 4.).abs() < 0.1
                    && (rect.rect.height() - crate::ui::text_view::ROW_H).abs() < 1.5
                    && rect.fill.b() > rect.fill.r() =>
            {
                out.push(rect.rect);
            }
            egui::Shape::Rect(rect)
                if rect.stroke.width >= 1.5
                    && (rect.rect.height() - crate::ui::text_view::ROW_H).abs() < 1.5
                    && rect.stroke.color.r() >= 60
                    && rect.stroke.color.r() <= 160
                    && rect.stroke.color.g() >= 130
                    && rect.stroke.color.g() <= 220
                    && rect.stroke.color.b() >= 210 =>
            {
                out.push(rect.rect);
            }
            egui::Shape::Vec(list) => {
                for item in list {
                    collect_active_line_rects(item, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn sidebar_hunk_clicks_highlight_the_populated_split_pane() {
        for (diff, side, expected) in [
            ("@@ -1,1 +0,0 @@\n-gone\n", 1, 0),
            ("@@ -0,0 +1,1 @@\n+new\n", 0, 1),
        ] {
            let mut app = diff_test_app(diff);
            app.nav_mode = NavMode::Off;
            app.diff_mode = DiffMode::Split;
            app.session.as_mut().unwrap().highlight_side = Some(side);
            app.apply(Cmd::StepHunk(NavKey::J));
            let session = app.session.as_ref().unwrap();
            assert_eq!(session.highlight_line, Some(1));
            assert_eq!(session.highlight_side, Some(expected));
            assert_eq!(app.nav.file_view().pulse_side(), Some(expected));
        }
    }

    #[test]
    fn code_view_omits_local_hunk_controls() {
        for mode in [DiffMode::Unified, DiffMode::Split] {
            let mut app = test_app();
            app.diff_mode = mode;
            let ctx = egui::Context::default();
            let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.paint_center_column(ui, ui.max_rect(), None, 1.0, None, &mut Vec::new());
            });
            let texts = painted_text(&out);
            out.drop_without_applying_deltas();
            assert!(texts.iter().any(|text| text == "region 1"));
            for label in ["Previous hunk", "0 / 3", "Next hunk"] {
                assert!(
                    !texts.iter().any(|text| text == label),
                    "{mode:?}: {texts:?}"
                );
            }
        }
    }

    #[test]
    fn sidebar_hunk_clicks_start_at_first_edit_and_keep_zen_off() {
        let mut app = diff_test_app("@@ -1,3 +1,3 @@\n-one\n+two\n context\n-old\n+new\n");
        app.nav_mode = NavMode::Off;
        app.hunk_at = 0;
        app.hunk_index = None;
        for (key, index) in [(NavKey::J, 0), (NavKey::J, 1), (NavKey::K, 0)] {
            app.apply(Cmd::StepHunk(key));
            assert_eq!(app.hunk_index, Some(index));
            assert_eq!(app.nav_mode, NavMode::Off);
        }
    }

    #[test]
    fn next_hunk_and_zen_j_flash_the_minimap_hunk_then_fade() {
        let mut app = test_app();
        app.frame_time = 4.0;
        app.apply(Cmd::RevealHunk {
            line: 12,
            row: 4,
            end_row: 9,
            nav: Some(12),
            side: None,
            index: None,
        });
        let flash = app
            .code
            .minimap
            .hunk_flash
            .expect("the next-hunk button starts a mini-map flash");
        assert_eq!(flash.line, 12);
        assert_eq!(super::minimap_hunk_flash_intensity(flash, 4.0), 1.0);
        let fading =
            super::minimap_hunk_flash_intensity(flash, 4.0 + super::MINIMAP_HUNK_FLASH_SECS * 0.6);
        assert!(
            fading > 0.0 && fading < 1.0,
            "the hunk highlight should be fading, got {fading}"
        );
        assert_eq!(
            super::minimap_hunk_flash_intensity(flash, 4.0 + super::MINIMAP_HUNK_FLASH_SECS + 0.05,),
            0.0
        );

        let mut zen = test_app();
        zen.apply_nav_key(NavKey::L, 8.0);
        zen.apply_nav_key(NavKey::Tab, 8.1);
        zen.apply_nav_key(NavKey::J, 8.2);
        let flash = zen
            .code
            .minimap
            .hunk_flash
            .expect("zen J starts a mini-map flash");
        assert_eq!(flash.started, 8.2);
        assert_eq!(flash.line, zen.hunk_at);
        assert!(flash.line > 0);
        assert_eq!(super::minimap_hunk_flash_intensity(flash, 8.2), 1.0);
        let arrived = flash.line;
        zen.apply_nav_key(NavKey::K, 8.5);
        let back = zen
            .code
            .minimap
            .hunk_flash
            .expect("zen K starts a mini-map flash");
        assert_eq!(back.started, 8.5);
        assert_ne!(back.line, arrived);
        assert_eq!(back.line, zen.hunk_at);
    }

    #[test]
    fn split_jk_frames_the_whole_hunk_then_only_the_focused_line_when_numbers_diverge() {
        let diff = "\
@@ -1,4 +1,7 @@
 context_1
+added_2
+added_3
+added_4
 context_2
-old_modified
+new_modified
 context_3
";
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );

        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(app.nav_split_focus(), Some(1));
        app.apply_nav_key(NavKey::J, 1.2);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(6),
            "Split right hunk uses right-side line 6 (new_modified), not left-side line 3 (old_modified)"
        );

        let paint_and_find_highlights = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
            let mut rects = Vec::new();
            for clipped in &output.shapes {
                collect_active_line_rects(&clipped.shape, &mut rects);
            }
            rects
        };

        let right_hunk_rects = paint_and_find_highlights(&mut app, 2.5);
        let viewport = app.code.viewport.expect("code viewport measured");
        let left_pane = crate::ui::text_view::split_pane_rect(viewport, app.split_ratio, 0);
        let right_pane = crate::ui::text_view::split_pane_rect(viewport, app.split_ratio, 1);
        let changed_row = app
            .code
            .geoms
            .iter()
            .find(|geom| geom.side == 1 && geom.line_no == Some(6))
            .expect("second hunk on review line 6");
        assert_eq!(
            right_hunk_rects,
            [egui::Rect::from_x_y_ranges(
                viewport.x_range(),
                changed_row.rect.y_range()
            )],
            "J frames the second hunk across both panes"
        );

        // Drilling into Line limits the frame to the focused pane.
        app.apply_nav_key(NavKey::L, 3.0);
        app.apply_nav_key(NavKey::K, 3.1);
        let right_line_rects = paint_and_find_highlights(&mut app, 4.5);
        assert_ne!(
            right_line_rects.len(),
            0,
            "active line highlight painted in Split right line view"
        );
        assert!(
            right_line_rects
                .iter()
                .all(|r| r.center().x >= right_pane.left() && r.center().x <= right_pane.right()),
            "Split right line J/K must highlight only the right pane, got {right_line_rects:?}"
        );

        // Switch to Split left (H then Tab) and step with J/K: highlights only the left pane.
        app.apply_nav_key(NavKey::H, 4.95);
        app.apply_nav_key(NavKey::Tab, 5.0);
        app.apply_nav_key(NavKey::L, 5.01);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav_split_focus(), Some(0));
        app.apply_nav_key(NavKey::K, 5.1);
        let left_line_rects = paint_and_find_highlights(&mut app, 6.5);
        assert_ne!(
            left_line_rects.len(),
            0,
            "active line highlight painted in Split left line view"
        );
        assert!(
            left_line_rects
                .iter()
                .all(|r| r.center().x >= left_pane.left() && r.center().x <= left_pane.right()),
            "Split left line J/K must highlight only the left pane, got {left_line_rects:?}"
        );
    }

    #[test]
    fn zen_hunk_jk_animates_even_visible_bottom_hunk_to_center() {
        use std::fmt::Write as _;

        // Build a diff with two hunks separated by 22 context lines and plenty of trailing context
        // so hunk 2 starts near the bottom of a 560px-tall viewport (where the Zen HUD sits) yet
        // has room below to scroll cleanly to the vertical center of the screen.
        let mut diff = String::from("@@ -1,65 +1,67 @@\n-old_first\n+new_first\n");
        for i in 2..=23 {
            let _ = writeln!(diff, " ctx_{i}");
        }
        diff.push_str("-old_second\n+new_second\n");
        for i in 25..=65 {
            let _ = writeln!(diff, " ctx_{i}");
        }

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(&diff),
            crate::ui::DiffOrigin::Gitoxide,
        );

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 560.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        // Initial paint at scroll_y == 0; hunk 2 (~row 24 * 18 = 432px) is inside the ~500px
        // viewport near the bottom where the floating Zen HUD sits.
        paint(&mut app, 0.5);
        let initial_scroll_y = app.code.scroll_offset.expect("scroll offset").y;
        assert!(
            initial_scroll_y < 1.0,
            "starts at top, got {initial_scroll_y}"
        );

        // Drill into Hunk level and press J to jump to hunk 2.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        assert_eq!(
            app.session.as_ref().map(|s| s.scroll_policy),
            Some(crate::ui::ScrollPolicy::Center),
            "Zen hunk J sets ScrollPolicy::Center"
        );

        // Run animation frames over JUMP_SECS (0.25s) and verify the scroll moved to center hunk 2.
        for step in 0..=10 {
            paint(&mut app, 1.1 + f64::from(step) * 0.04);
        }
        let centered_scroll_y = app.code.scroll_offset.expect("scroll offset").y;
        assert!(
            centered_scroll_y > 100.0,
            "expected visible bottom hunk to animate toward viewport center, got scroll_y={centered_scroll_y}"
        );
    }

    /// A later deletion can reuse an earlier insertion's line number. `J` must
    /// leave that first match, or the wheel springs and snaps back onto it.
    #[test]
    fn zen_j_advances_past_hunks_that_share_a_line_number() {
        let diff = "\
@@ -80,0 +80,1 @@ inserted
+added
@@ -80,1 +81,0 @@ removed
-deleted
@@ -140,1 +140,1 @@ tail
-old_tail
+new_tail
";
        let parsed = crate::diff::parse_unified(diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert_eq!(marks.len(), 3, "three edit regions");
        assert_eq!(
            marks[0].line, marks[1].line,
            "insertion and later deletion share a line number"
        );
        assert_ne!(marks[1].split_row, marks[0].split_row);
        assert_ne!(marks[2].line, marks[0].line);

        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            parsed,
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.diff_mode = DiffMode::Split;
        app.nav.sync_diff_layout(DiffMode::Split);

        // File -> Hunk reveals the first region. Two J presses must reach the third.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        let after_first = app
            .session
            .as_ref()
            .and_then(|session| session.scroll_row)
            .expect("first J scrolls");
        assert_eq!(
            after_first.0,
            crate::diff::hunk_scroll_row(&marks[1], crate::diff::DiffLayout::Split),
            "first J leaves the shared line for the deletion"
        );
        app.apply_nav_key(NavKey::J, 1.2);
        let after_second = app
            .session
            .as_ref()
            .and_then(|session| session.scroll_row)
            .expect("second J scrolls");
        assert_eq!(
            after_second.0,
            crate::diff::hunk_scroll_row(&marks[2], crate::diff::DiffLayout::Split),
            "second J must reach the hunk after the shared line, got row {}",
            after_second.0
        );
    }

    /// Once the view is already scrolled, the next `J` still has to move.
    /// A target computed from the visible strip instead of the document snaps
    /// back a short distance and the hunk never arrives.
    #[test]
    fn zen_j_from_a_scrolled_split_hunk_reaches_the_next_one() {
        use std::fmt::Write as _;

        let mut diff = String::from("@@ -1,90 +1,90 @@\n");
        for n in 1..=3 {
            let _ = writeln!(diff, "-old_{n}\n+new_{n}");
            for line in 0..24 {
                let _ = writeln!(diff, " ctx_{n}_{line}");
            }
        }
        let parsed = crate::diff::parse_unified(&diff);
        let marks = crate::diff::hunk_marks(&parsed.lines);
        assert!(
            marks.len() >= 3,
            "expected three hunks, got {}",
            marks.len()
        );

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.diff_mode = DiffMode::Split;
        app.nav.sync_diff_layout(DiffMode::Split);
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            parsed,
            crate::ui::DiffOrigin::Gitoxide,
        );

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 560.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        paint(&mut app, 0.5);
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        for step in 0..=10 {
            paint(&mut app, 1.1 + f64::from(step) * 0.04);
        }
        let mid = app
            .code
            .scroll_offset
            .expect("scrolled to the second hunk")
            .y;
        assert!(mid > 100.0, "second hunk should leave the top, got {mid}");

        app.apply_nav_key(NavKey::J, 2.0);
        for step in 0..=10 {
            paint(&mut app, 2.0 + f64::from(step) * 0.04);
        }
        let next = app
            .code
            .scroll_offset
            .expect("scrolled to the third hunk")
            .y;
        assert!(
            next > mid + 80.0,
            "J from a scrolled hunk must advance, mid={mid} next={next}"
        );
    }

    fn split_test_app() -> ReviewApp {
        let diff = "\
@@ -1,4 +1,4 @@
 ctx_1
-old_line
+new_line
 ctx_2
";
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.diff_mode = DiffMode::Split;
        app.nav.sync_diff_layout(app.diff_mode);
        assert_eq!(app.diff_mode, DiffMode::Split);
        app
    }

    #[test]
    fn note_addresses_follow_the_pinned_side_of_renames_and_deletions() {
        let mut app = split_test_app();
        let before = "a".repeat(40);
        let current = "b".repeat(40);
        let session = app.session.as_mut().unwrap();
        session.three_dot = true;
        session.branch_merge_base_oid = Some(before.clone());
        session.base_oid = "c".repeat(40);
        session.review_oid.clone_from(&current);
        session.changes = std::sync::Arc::from([crate::git::ChangedFile {
            hunk_count: 0,
            path: "src/lib.rs".to_owned(),
            old_path: Some("src/old.rs".to_owned()),
            status: "R".to_owned(),
            stat: crate::git::FileStat::Renamed,
        }]);

        for (side, oid, path) in [(1, &current, "src/lib.rs"), (0, &before, "src/old.rs")] {
            app.nav
                .sync_diff_layout_for_side(DiffMode::Split, Some(side));
            app.open_nav_comment_draft(2, 3);
            let draft = app.draft.take().unwrap();
            assert_eq!(draft.path, "src/lib.rs");
            assert_eq!(
                draft.address,
                crate::symbols::line_note_address(Some(oid), path, 2, 3)
            );
        }
    }

    fn paint_split_frame(
        ctx: &egui::Context,
        app: &mut ReviewApp,
        time: f64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
        output.textures_delta.clear();
        output
    }

    #[test]
    fn split_line_composer_uses_the_full_viewport_and_owns_the_center() {
        let ctx = egui::Context::default();
        let mut app = split_test_app();
        let _ = paint_split_frame(&ctx, &mut app, 1.0, Vec::new());
        crate::ui::context::deleted(&ctx, 2, 2);
        let _ = paint_split_frame(&ctx, &mut app, 1.1, Vec::new());
        let output = paint_split_frame(&ctx, &mut app, 1.2, Vec::new());
        let track = app.code.split_track.unwrap();
        let submit = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains("Submit") => Some(t.pos),
                _ => None,
            })
            .expect("visible deleted-line composer");
        assert!(
            submit.x > track.right() - 135.,
            "Submit is confined to the original pane"
        );
        let center = egui::pos2(track.center().x, submit.y);
        let out = paint_split_frame(&ctx, &mut app, 1.3, vec![egui::Event::PointerMoved(center)]);
        assert_ne!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal
        );
    }

    #[test]
    fn split_divider_starts_below_the_whole_file_composer() {
        let ctx = egui::Context::default();
        let mut app = split_test_app();
        let _ = paint_split_frame(&ctx, &mut app, 1.0, Vec::new());
        let initial = app.code.split_dividers[0];
        crate::ui::context::whole(&ctx);
        let _ = paint_split_frame(&ctx, &mut app, 1.1, Vec::new());
        let _ = paint_split_frame(&ctx, &mut app, 1.2, Vec::new());
        assert_eq!(app.code.agent_blocks.len(), 1);
        let divider = app.code.split_dividers[0];
        assert!(
            divider.top() > initial.top() + 80.,
            "divider intercepts the file draft"
        );
        assert!((divider.bottom() - initial.bottom()).abs() < 1.);
    }

    #[test]
    fn split_divider_shows_resize_cursor_and_drags_without_selecting_text() {
        let ctx = egui::Context::default();
        let mut app = split_test_app();
        let _ = paint_split_frame(&ctx, &mut app, 1.0, Vec::new());
        let divider = app.code.split_dividers[0];
        let track = app.code.split_track.expect("split track measured");
        assert!(
            divider.width() >= 10.0,
            "divider grab target is comfortable to hit, got {}",
            divider.width()
        );

        let center = divider.center();
        let out = paint_split_frame(&ctx, &mut app, 1.1, vec![egui::Event::PointerMoved(center)]);
        assert_eq!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal,
            "hovering the split divider shows the horizontal resize cursor"
        );

        let drag_to = egui::pos2(track.left() + track.width() * 0.72, center.y);
        let _ = paint_split_frame(
            &ctx,
            &mut app,
            1.2,
            vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let drag_out = paint_split_frame(
            &ctx,
            &mut app,
            1.3,
            vec![egui::Event::PointerMoved(drag_to)],
        );
        assert_eq!(
            drag_out.platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal,
            "dragging the split divider keeps the resize cursor"
        );
        assert!(
            (app.split_ratio - 0.72).abs() < 0.03,
            "dragging moved split_ratio near 0.72, got {}",
            app.split_ratio
        );
        assert!(
            app.code.selection.is_none(),
            "dragging the split divider does not start a text selection"
        );
        let _ = paint_split_frame(
            &ctx,
            &mut app,
            1.4,
            vec![egui::Event::PointerButton {
                pos: drag_to,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!app.code.divider_drag);
    }

    #[test]
    fn split_divider_is_adjustable_by_zen_keys_and_preserves_ratio_across_files() {
        let ctx = egui::Context::default();
        let mut app = split_test_app();
        let _ = paint_split_frame(&ctx, &mut app, 1.0, Vec::new());

        let _ = paint_split_frame(
            &ctx,
            &mut app,
            1.1,
            vec![egui::Event::Key {
                key: egui::Key::CloseBracket,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            (app.split_ratio - 0.55).abs() < 0.001,
            "`]` moves split divider right by 5%, got {}",
            app.split_ratio
        );

        app.note_split_file("src/other.rs");
        assert!(
            (app.split_ratio - 0.55).abs() < 0.001,
            "switching files preserves the user's split ratio, got {}",
            app.split_ratio
        );

        let _ = paint_split_frame(
            &ctx,
            &mut app,
            1.2,
            vec![egui::Event::Key {
                key: egui::Key::OpenBracket,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            (app.split_ratio - 0.5).abs() < 0.001,
            "`[` moves split divider left by 5%, got {}",
            app.split_ratio
        );

        app.split_ratio = 0.7;
        let _ = paint_split_frame(
            &ctx,
            &mut app,
            1.3,
            vec![egui::Event::Key {
                key: egui::Key::Equals,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            (app.split_ratio - 0.5).abs() < 0.001,
            "`=` resets split divider to 50/50, got {}",
            app.split_ratio
        );
    }

    #[test]
    fn zen_hunk_jk_centers_the_whole_hunk_not_only_its_first_line() {
        use std::fmt::Write as _;

        // Build a diff with a 1-line first hunk and a 12-line second hunk, surrounded by enough
        // context lines above and below that centering can move freely without clamping.
        let mut diff = String::from("@@ -1,90 +1,102 @@\n");
        for i in 1..=30 {
            let _ = writeln!(diff, " top_{i}");
        }
        diff.push_str("-old_h1\n+new_h1\n");
        for i in 32..=50 {
            let _ = writeln!(diff, " mid_{i}");
        }
        for i in 1..=12 {
            let _ = writeln!(diff, "+hunk2_line_{i}");
        }
        for i in 51..=90 {
            let _ = writeln!(diff, " bot_{i}");
        }

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(&diff),
            crate::ui::DiffOrigin::Gitoxide,
        );

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 560.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        paint(&mut app, 0.5);

        // Enter Hunk level (hunk 0) then press J to jump to the 12-line hunk 1.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        let (start_row, end_row) = app
            .session
            .as_ref()
            .and_then(|s| s.scroll_row)
            .expect("scroll_row range queued");
        assert_eq!(
            end_row - start_row,
            11,
            "12-line hunk queues full inclusive row span"
        );

        for step in 0..=12 {
            paint(&mut app, 1.1 + f64::from(step) * 0.04);
        }
        let scroll_whole = app.code.scroll_offset.expect("scroll offset").y;

        // Compare against centering only the hunk's first line (`start_row..=start_row`):
        // centering the 12-line hunk must scroll roughly half the hunk's height further down
        // (~5.5 rows * ~18px ≈ 100px) so the midpoint of the whole hunk sits at screen center.
        app.session.as_mut().expect("session").scroll_row = Some((start_row, start_row));
        app.session.as_mut().expect("session").scroll_policy = crate::ui::ScrollPolicy::Center;
        for step in 0..=12 {
            paint(&mut app, 2.0 + f64::from(step) * 0.04);
        }
        let scroll_first_only = app.code.scroll_offset.expect("scroll offset").y;
        let delta = scroll_whole - scroll_first_only;
        assert!(
            delta > 60.0,
            "centering the 12-line hunk should land ~half a hunk lower than centering only its first line (whole={scroll_whole}, first_only={scroll_first_only}, delta={delta})"
        );
    }

    #[test]
    fn zen_hunk_taller_than_viewport_aligns_near_hunk_start() {
        use std::fmt::Write as _;

        // 50-line hunk (~900px) in a 460px viewport is taller than the screen; jumping to it
        // should align near the top of the hunk rather than hiding its first lines above the fold.
        let mut diff = String::from("@@ -1,40 +1,90 @@\n");
        for i in 1..=25 {
            let _ = writeln!(diff, " before_{i}");
        }
        diff.push_str("-old_h1\n+new_h1\n");
        for i in 27..=35 {
            let _ = writeln!(diff, " mid_{i}");
        }
        for i in 1..=50 {
            let _ = writeln!(diff, "+giant_hunk_line_{i}");
        }
        for i in 36..=40 {
            let _ = writeln!(diff, " after_{i}");
        }

        let ctx = egui::Context::default();
        let mut app = test_app();
        app.session.as_mut().expect("session").center = Center::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(&diff),
            crate::ui::DiffOrigin::Gitoxide,
        );

        let paint = |app: &mut ReviewApp, time: f64| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 460.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
            output.textures_delta.clear();
        };

        paint(&mut app, 0.5);
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::J, 1.1);
        let (start_row, end_row) = app
            .session
            .as_ref()
            .and_then(|s| s.scroll_row)
            .expect("giant hunk span");
        assert_eq!(end_row - start_row, 49);

        for step in 0..=12 {
            paint(&mut app, 1.1 + f64::from(step) * 0.04);
        }
        let scroll_giant = app.code.scroll_offset.expect("scroll offset").y;

        // First row of the giant hunk sits around row `start_row` (~37 * ~18px ≈ 666px).
        // Aligning near its top keeps scroll_y <= start_y (never scrolling past the hunk's start).
        let approx_start_y = crate::count_f32(crate::idx(start_row.saturating_sub(1))) * 18.0;
        assert!(
            scroll_giant <= approx_start_y + 20.0,
            "giant hunk must not scroll its start line above the viewport (scroll_y={scroll_giant}, approx_start_y={approx_start_y})"
        );
    }

    fn diff_test_app(diff: &str) -> ReviewApp {
        let mut app = test_app();
        let parsed = crate::diff::parse_unified(diff);
        if let Some(session) = &mut app.session {
            session.center = Center::diff(
                "src/lib.rs".to_owned(),
                parsed,
                crate::ui::DiffOrigin::Gitoxide,
            );
            session.highlight_line = None;
            session.highlight_side = None;
            session.scroll_line = None;
            session.scroll_row = None;
        }
        app.hunk_at = 0;
        app.hunk_index = None;
        app
    }

    #[test]
    fn zen_line_motion_does_not_add_a_caret_after_scrolling() {
        let ctx = egui::Context::default();
        let mut app = diff_test_app("@@ -1,2 +1,3 @@\n same\n+\n tail\n");
        for key in [NavKey::L, NavKey::L, NavKey::J, NavKey::K] {
            app.apply_nav_key(key, 1.);
        }
        assert_eq!(app.nav.line_cursor(), 2);
        for time in [1., 1.5] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                app.prepare_frame_jump(ui.ctx());
            })
            .drop_without_applying_deltas();
        }
        assert!(app.jump.is_none());
        assert!(
            app.code.selection.is_none(),
            "a second caret appeared after the jump"
        );
    }

    #[test]
    fn zen_frame_tracks_the_navigation_unit() {
        let diff = "@@ -1,6 +1,5 @@\n same\n-old\n-older\n-oldest\n+new\n+newer\n tail\n end\n";
        for (mode, rows) in [(DiffMode::Unified, 2.0), (DiffMode::Split, 3.0)] {
            let mut app = diff_test_app(diff);
            app.apply_nav_key(NavKey::L, 0.05);
            if mode == DiffMode::Split {
                app.apply_nav_key(NavKey::Tab, 0.1);
                app.code.split_reveal.advance(0.1, 1.0);
            }
            let ctx = egui::Context::default();
            for (level, height) in [(NavLevel::Hunk, rows), (NavLevel::Line, 1.0)] {
                if level == NavLevel::Line {
                    app.apply_nav_key(NavKey::L, 1.0);
                }
                assert_eq!(app.nav.level(), level);
                let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.paint_center_column(ui, ui.max_rect(), None, 1.0, None, &mut Vec::new());
                });
                let mut frames = Vec::new();
                let mut washes = 0;
                for shape in &out.shapes {
                    if let egui::Shape::Rect(rect) = &shape.shape {
                        if match level {
                            NavLevel::Hunk => {
                                rect.stroke.width >= 2.
                                    && rect.corner_radius.nw == 6
                                    && rect.stroke.color.b() > rect.stroke.color.r()
                            }
                            _ => {
                                (rect.rect.width() - 4.).abs() < 0.1
                                    && rect.fill.b() > rect.fill.r()
                            }
                        } {
                            frames.push(rect.rect.height());
                        }
                        if rect.fill == egui::Color32::from_rgba_unmultiplied(150, 205, 255, 130) {
                            washes += 1;
                        }
                    }
                }
                out.drop_without_applying_deltas();
                assert_eq!(
                    frames,
                    [height * crate::ui::text_view::ROW_H],
                    "{mode:?} {level:?}"
                );
                if level == NavLevel::Hunk {
                    assert_eq!(washes, 0, "hunk arrival pulses only the outline");
                }
            }
        }
    }

    struct HudSummary {
        current: crate::ui::nav::NavNodeLabel,
        child: Option<crate::ui::nav::NavNodeLabel>,
    }

    fn hud_snapshot(app: &ReviewApp, now: f64) -> HudSummary {
        let snap = super::OwnedNavSnapshot::from_app(app).expect("snapshot");
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        snap.with_ctx(|ctx| {
            let model = app.nav.model(ctx, now, anchor, None).expect("hud visible");
            HudSummary {
                current: model.current,
                child: model.child,
            }
        })
    }

    #[test]
    fn split_jk_highlights_active_pane_only_and_hud_adjusts_per_view() {
        // Hunk 0: pure addition (+3 lines) shifting new_no ahead of old_no by +3.
        // Hunk 1: replacement at old line 5 / new line 8.
        // Hunk 2: pure deletion at old line 8 (anchored to new line 11).
        // Hunk 3: pure addition at new line 13 (adjacent old line 10).
        // Left side has 10 lines (1..=10); right side has 13 lines (1..=13).
        let diff = "\
@@ -1,10 +1,13 @@
 line 1
+add 2
+add 3
+add 4
 line 2
 line 3
 line 4
-old 5
+new 8
 line 6
 line 7
-del 8
 line 9
 line 10
+add 13
";
        let mut app = diff_test_app(diff);

        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(2));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        assert_eq!(hud_snapshot(&app, 1.15).current.title, "lib.rs:2");

        // J -> Hunk 1 (replacement old 5 / new 8): SplitRight highlights right line 8, NOT 5.
        app.apply_nav_key(NavKey::J, 1.2);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(8));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        let hud = hud_snapshot(&app, 1.25);
        assert_eq!(hud.current.title, "lib.rs:8");
        assert_eq!(
            hud.child.as_ref().map(|c| c.title.as_str()),
            Some("lib.rs:8")
        );

        // J -> Hunk 2 (pure deletion old 8, anchored to right line 11): right line 11, NOT 8.
        app.apply_nav_key(NavKey::J, 1.3);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(11)
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        assert_eq!(hud_snapshot(&app, 1.35).current.title, "lib.rs:11");

        // J -> Hunk 3 (pure addition new 13): right line 13.
        app.apply_nav_key(NavKey::J, 1.4);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(13)
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        assert_eq!(hud_snapshot(&app, 1.45).current.title, "lib.rs:13");

        // Tab -> SplitLeft: stays on Hunk 3, highlights adjacent left line 10 on left pane.
        app.apply_nav_key(NavKey::Tab, 1.5);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(10)
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        assert_eq!(hud_snapshot(&app, 1.55).current.title, "lib.rs:10");

        // K -> Hunk 2 (pure deletion old 8): SplitLeft highlights left line 8.
        app.apply_nav_key(NavKey::K, 1.6);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(8));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        assert_eq!(hud_snapshot(&app, 1.65).current.title, "lib.rs:8");

        // K -> Hunk 1 (replacement old 5 / new 8): SplitLeft highlights left line 5.
        app.apply_nav_key(NavKey::K, 1.7);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(5));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        let hud_left = hud_snapshot(&app, 1.75);
        assert_eq!(hud_left.current.title, "lib.rs:5");
        assert_eq!(
            hud_left.child.as_ref().map(|c| c.title.as_str()),
            Some("lib.rs:5")
        );

        // Tab -> Unified: stays on Hunk 1, highlights unified line 8 with no split side.
        app.apply_nav_key(NavKey::Tab, 1.8);
        assert_eq!(app.nav.file_view(), FileView::Unified);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(8));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), None);
        assert_eq!(hud_snapshot(&app, 1.85).current.title, "lib.rs:8");
    }

    #[test]
    fn pressing_l_into_lines_mode_lands_on_active_side_line_with_per_side_line_count() {
        let diff = "\
@@ -1,6 +1,9 @@
 line 1
+add 2
+add 3
+add 4
 line 2
-old 3
+new 6
 line 4
 line 5
 line 6
";
        let mut app = diff_test_app(diff);

        // SplitRight -> Hunk 1 (old 3 / new 6) -> L into Lines mode.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        app.apply_nav_key(NavKey::J, 1.2);
        app.apply_nav_key(NavKey::L, 1.3);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(6));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));
        let hud_right = hud_snapshot(&app, 1.35);
        assert_eq!(hud_right.current.title, "lib.rs:6");
        assert_eq!(hud_right.current.detail.as_deref(), Some("of 9 lines"));

        // G jumps to right side's bottom (9), not clamped to left side.
        app.apply_nav_key(NavKey::Bottom, 1.4);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(9));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(1));

        // Re-enter lines on the left and jump to its own bottom.
        app.apply_nav_key(NavKey::H, 1.45);
        app.apply_nav_key(NavKey::Tab, 1.5);
        app.apply_nav_key(NavKey::L, 1.51);
        app.apply_nav_key(NavKey::Bottom, 1.52);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(6));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        let hud_left = hud_snapshot(&app, 1.55);
        assert_eq!(hud_left.current.title, "lib.rs:6");
        assert_eq!(hud_left.current.detail.as_deref(), Some("of 6 lines"));

        // Pressing J at left bottom stays at 6 (never walks into nonexistent left lines 7..9).
        app.apply_nav_key(NavKey::J, 1.6);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(6));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));

        // Bouncing H -> L inside the same hunk preserves line 6 on the left side.
        app.apply_nav_key(NavKey::H, 1.7);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        app.apply_nav_key(NavKey::L, 1.75);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(6));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));

        // Stepping to Hunk 0 and back to Hunk 1 in SplitLeft, then pressing L, lands on left line 3.
        app.apply_nav_key(NavKey::H, 1.8);
        app.apply_nav_key(NavKey::K, 1.82);
        app.apply_nav_key(NavKey::J, 1.84);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(3));
        app.apply_nav_key(NavKey::L, 1.86);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(3));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        assert_eq!(hud_snapshot(&app, 1.9).current.title, "lib.rs:3");
    }

    #[test]
    fn empty_side_new_file_split_left_never_highlights_right_pane() {
        let diff = "\
@@ -0,0 +1,4 @@
+alpha
+beta
+gamma
+delta
";
        let mut app = diff_test_app(diff);

        // SplitRight -> Hunk 0 -> L into Lines mode at line 1.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        app.apply_nav_key(NavKey::L, 1.2);
        assert_eq!(app.nav.level(), NavLevel::Line);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(1));

        // H then Tab -> SplitLeft (empty side): clears the highlight and blocks entry into lines.
        app.apply_nav_key(NavKey::H, 1.25);
        app.apply_nav_key(NavKey::Tab, 1.3);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), None);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        assert!(
            app.nav_line_pulse.is_none(),
            "empty target side must not start a line pulse"
        );

        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(hud_snapshot(&app, 1.45).current.title, "hunk 1");
        app.apply_nav_key(NavKey::L, 1.5);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), None);
    }

    #[test]
    fn line_mode_snaps_across_hunk_gaps_in_partial_diff() {
        let diff = "\
@@ -1,3 +1,3 @@
 a
-b
+B
 c
@@ -30,3 +35,3 @@
 x
-y
+Y
 z
";
        let mut app = diff_test_app(diff);

        // SplitRight -> Hunk 0 (line 2) -> L into Lines mode -> J to 3 -> J snaps over gap to 35.
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        app.apply_nav_key(NavKey::L, 1.2);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(2));
        app.apply_nav_key(NavKey::J, 1.3);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(3));
        app.apply_nav_key(NavKey::J, 1.4);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(35)
        );
        assert_eq!(app.nav.line_cursor(), 35);
        assert_eq!(hud_snapshot(&app, 1.45).current.title, "lib.rs:35");

        // K snaps back across the gap to 3.
        app.apply_nav_key(NavKey::K, 1.5);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(3));
        assert_eq!(app.nav.line_cursor(), 3);

        // On the left, step to line 3 before crossing the gap.
        app.apply_nav_key(NavKey::H, 1.55);
        app.apply_nav_key(NavKey::Tab, 1.6);
        app.apply_nav_key(NavKey::L, 1.61);
        app.apply_nav_key(NavKey::J, 1.62);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(3));
        app.apply_nav_key(NavKey::J, 1.7);
        assert_eq!(
            app.session.as_ref().and_then(|s| s.highlight_line),
            Some(30)
        );
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), Some(0));
        assert_eq!(hud_snapshot(&app, 1.75).current.title, "lib.rs:30");

        // Verify HUD neighbors skip the @@ gap rather than showing nonexistent gap lines.
        let snap = super::OwnedNavSnapshot::from_app(&app).expect("snapshot");
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        snap.with_ctx(|ctx| {
            let model = app.nav.model(ctx, 1.76, anchor, None).expect("hud visible");
            assert_eq!(model.list_progress, Some(4.0 / 6.0));
            let above_titles: Vec<&str> = model
                .siblings_above
                .iter()
                .map(|node| node.title.as_str())
                .collect();
            assert_eq!(above_titles, vec!["lib.rs:1", "lib.rs:2", "lib.rs:3"]);
            let below_titles: Vec<&str> = model
                .siblings_below
                .iter()
                .map(|node| node.title.as_str())
                .collect();
            assert_eq!(below_titles, vec!["lib.rs:31", "lib.rs:32"]);
        });
    }

    #[test]
    fn non_zen_hunk_click_and_mode_button_keep_split_side_in_sync() {
        let diff = "\
@@ -1,6 +1,9 @@
 line 1
+add 2
+add 3
+add 4
 line 2
-old 3
+new 6
 line 4
 line 5
 line 6
";
        let mut app = diff_test_app(diff);
        // Enter SplitLeft, then exit Zen mode.
        app.apply_nav_key(NavKey::L, 0.9);
        app.apply_nav_key(NavKey::Tab, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        app.toggle_zen_without_ctx();
        assert_eq!(app.nav_mode, NavMode::Off);

        // Non-Zen hunk click highlights right side (line 6, side Some(1)).
        app.apply(Cmd::RevealHunk {
            line: 6,
            row: 6,
            end_row: 6,
            nav: Some(6),
            side: Some(1),
            index: Some(1),
        });
        assert_eq!(app.nav.file_view(), FileView::SplitRight);

        // Re-entering Zen mode preserves alignment with the highlighted right pane.
        app.toggle_zen_without_ctx();
        assert_eq!(app.nav.file_view(), FileView::SplitRight);
        assert_eq!(app.nav_split_focus(), Some(1));

        // Clicking Unified header button from SplitRight line 6 preserves line 6.
        app.preserve_position_after_mode_button(DiffMode::Unified);
        assert_eq!(app.diff_mode, DiffMode::Unified);
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_line), Some(6));
        assert_eq!(app.session.as_ref().and_then(|s| s.highlight_side), None);
    }

    #[test]
    fn empty_side_omits_select_lines_hint_and_duplicate_hunk_line_preserves_hl_bounce() {
        let added = "\
@@ -0,0 +1,3 @@
+one
+two
+three
";
        let mut app = diff_test_app(added);
        app.apply_nav_key(NavKey::L, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        app.apply_nav_key(NavKey::L, 1.2);
        // A restored side can leave a stale line cursor on an empty pane.
        app.nav.sync_diff_layout_for_side(DiffMode::Split, Some(0));
        let snap = super::OwnedNavSnapshot::from_app(&app).expect("snapshot");
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        snap.with_ctx(|ctx| {
            let model = app.nav.model(ctx, 1.35, anchor, None).expect("hud visible");
            assert_eq!(model.extra_hint, None);
        });

        // Two deletion hunks sharing right-side anchor line 2: H -> L bounce stays at line 3.
        let shared = "\
@@ -1,6 +1,3 @@
 ctx 1
-del 2
 ctx 3
-del 4
-del 5
 ctx 6
";
        let mut app2 = diff_test_app(shared);
        app2.apply_nav_key(NavKey::L, 2.0);
        app2.apply_nav_key(NavKey::Tab, 2.1);
        app2.apply_nav_key(NavKey::J, 2.2);
        app2.apply_nav_key(NavKey::L, 2.3);
        app2.apply_nav_key(NavKey::J, 2.4);
        assert_eq!(
            app2.session.as_ref().and_then(|s| s.highlight_line),
            Some(3)
        );
        app2.apply_nav_key(NavKey::H, 2.5);
        app2.apply_nav_key(NavKey::L, 2.6);
        assert_eq!(
            app2.session.as_ref().and_then(|s| s.highlight_line),
            Some(3)
        );
    }

    #[test]
    fn hunk_j_across_a_file_keeps_split_left() {
        let diff = "\
@@ -1,1 +1,2 @@
 kept
+added
";
        let mut app = diff_test_app(diff);
        if let Some(session) = &mut app.session {
            session.changes = std::sync::Arc::from([
                crate::git::ChangedFile {
                    hunk_count: 0,
                    status: "M".to_owned(),
                    path: "src/lib.rs".to_owned(),
                    old_path: None,
                    stat: crate::git::FileStat::Lines {
                        added: 1,
                        removed: 0,
                    },
                },
                crate::git::ChangedFile {
                    hunk_count: 0,
                    status: "M".to_owned(),
                    path: "src/next.rs".to_owned(),
                    old_path: None,
                    stat: crate::git::FileStat::Lines {
                        added: 1,
                        removed: 0,
                    },
                },
            ]);
        }
        app.apply_nav_key(NavKey::L, 0.9);
        app.apply_nav_key(NavKey::Tab, 1.0);
        app.apply_nav_key(NavKey::Tab, 1.1);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav.level(), NavLevel::Hunk);
        app.apply_nav_key(NavKey::J, 1.3);
        assert_eq!(app.nav.file_view(), FileView::SplitLeft);
        assert_eq!(app.nav_split_focus(), Some(0));
        assert_eq!(
            app.session
                .as_ref()
                .and_then(|session| session.highlight_side),
            Some(0)
        );
    }
}
