//! Command panel: open a worktree file, that file's git diff, or a window command.
//!
//! The panel floats over the window. It does not read the review session. The host
//! passes the file list it already has in memory. Nothing here walks the disk.

use std::collections::HashSet;

use crate::git::FileListMark;
use crate::git::FileStat;

use super::file_icons::EntryKind;
use super::file_icons::file_icon;
use super::file_icons::icon_label;
use super::shortcut::CommandKey;
use super::sidebar::added_count_color;
use super::sidebar::removed_count_color;

/// How many rows the list will show before the rest scroll into reach.
const VISIBLE_ROWS: usize = 8;
/// Ranked matches kept after a query. The rest stay out of the list.
pub(super) const LIST_CAP: usize = 40;

/// Which list the panel is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(in crate::ui) enum PanelMode {
    #[default]
    Files,
    Diffs,
    Commands,
    Zen(ZenList),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ZenList {
    Pulls,
    Branches,
    Hunks,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ZenTarget {
    Pull(u64),
    Branch(String),
    Hunk { id: u64, index: usize },
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct ZenRow {
    pub(super) label: String,
    pub(super) target: ZenTarget,
}

impl PanelMode {
    fn for_query(self, query: &str) -> Self {
        if matches!(self, Self::Zen(_)) {
            self
        } else {
            forced_mode(query).unwrap_or(self)
        }
    }
}

/// Where a chosen file or diff opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TabPlacement {
    Current,
    NewTab,
}

/// A command the panel can run. Availability depends on [`CommandGates`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CommandId {
    ToggleAgentConsole,
    OpenWorkspace,
    Refresh,
    Pull,
    Fetch,
    EnterZen,
    ExitZen,
    EnterZenFullscreen,
    ExitZenFullscreen,
    FindInFile,
    SearchProject,

    WrapLines,
    ScrollLines,
    CloseTab,
    CloseOtherTabs,
    CloseTabsToTheRight,
    About,
    Page(crate::shell::InternalPage),
    Exit,
}

/// One command row: the words the query matches, plus the shortcut hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct CommandSpec {
    pub(in crate::ui) id: CommandId,
    pub(in crate::ui) title: &'static str,
    pub(in crate::ui) detail: &'static str,
    pub(in crate::ui) shortcut: &'static str,
}

/// Whether a repository is open. Gates commands that need one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SessionGate {
    Closed,
    Open,
}

/// Zen keyboard navigation, including the fullscreen layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ZenGate {
    Off,
    On,
    Fullscreen,
}

/// Whether source lines wrap inside the code pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum WrapGate {
    Scroll,
    Wrap,
}

/// Which close-tab commands the open strip can run. The last tab stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TabGate {
    /// One tab is open.
    Lone,
    /// The active tab is the last of several.
    Last,
    /// A tab sits to the right of the active one.
    Right,
}

/// Facts the command list needs. The panel does not read the review window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct CommandGates {
    pub(in crate::ui) session: SessionGate,
    pub(in crate::ui) zen: ZenGate,
    pub(in crate::ui) wrap: WrapGate,
    pub(in crate::ui) tabs: TabGate,
}

/// Gate for a strip of `open` tabs with `active` selected.
pub(in crate::ui) fn tab_gate(open: usize, active: usize) -> TabGate {
    if open <= 1 {
        TabGate::Lone
    } else if active.saturating_add(1) >= open {
        TabGate::Last
    } else {
        TabGate::Right
    }
}

/// A worktree file the panel can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct PanelFile<'a> {
    pub(in crate::ui) path: &'a str,
    pub(in crate::ui) mark: FileMark,
}

/// Whether that file is also in the current git diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum FileMark {
    Plain,
    Changed,
}

/// One changed file from the git diff already loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct PanelDiff<'a> {
    pub(in crate::ui) path: &'a str,
    pub(in crate::ui) status: &'a str,
    pub(in crate::ui) stat: FileStat,
}

/// The file tree was cut at its node budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TreeCap {
    Full,
    Truncated,
}

/// Ask the query field to take focus on this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(in crate::ui) enum FocusRequest {
    #[default]
    Keep,
    Grab,
}

/// Borrowed rows and the query for one frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct CommandPanelProps<'a> {
    pub(in crate::ui) mode: PanelMode,
    pub(in crate::ui) query: &'a str,
    pub(in crate::ui) selected: usize,
    pub(in crate::ui) focus: FocusRequest,
    pub(super) pending: Option<std::time::Instant>,
    pub(super) queued: Option<TabPlacement>,
    pub(super) zen: &'a [ZenRow],
    pub(super) ranked_total: Option<usize>,
    pub(in crate::ui) files: &'a [PanelFile<'a>],
    pub(in crate::ui) diffs: &'a [PanelDiff<'a>],
    pub(in crate::ui) commands: &'a [CommandSpec],
    /// Open tabs, current tab first. Empty paths are ignored.
    pub(in crate::ui) recent: &'a [&'a str],
    pub(in crate::ui) session: SessionGate,
    pub(in crate::ui) tree: TreeCap,
}

/// What the user did. The host applies it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub(in crate::ui) enum CommandPanelEvent {
    Query(String),
    Mode(PanelMode),
    Select(usize),
    Accept(PanelChoice),
    Close,
}

/// A row the user accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub(in crate::ui) enum PanelChoice {
    File {
        path: String,
        placement: TabPlacement,
    },
    Diff {
        path: String,
        placement: TabPlacement,
    },
    Command(CommandId, TabPlacement),
    Zen(ZenTarget),
}

/// Events from one frame, plus whether the field took the focus it was offered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct CommandPanelReport {
    pub(super) queued: Option<TabPlacement>,
    pub(in crate::ui) events: Vec<CommandPanelEvent>,
    pub(in crate::ui) took_focus: bool,
    pub(in crate::ui) edit_id: Option<egui::Id>,
}

/// Open flag, query, selection, and the field id from the last paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct CommandPanelState {
    pub(super) queued: Option<TabPlacement>,
    presence: PanelPresence,
    mode: PanelMode,
    query: String,
    selected: usize,
    focus: FocusRequest,
    edit_id: Option<egui::Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum PanelPresence {
    #[default]
    Closed,
    Open,
}

impl Default for CommandPanelState {
    fn default() -> Self {
        Self {
            queued: None,
            presence: PanelPresence::Closed,
            mode: PanelMode::Files,
            query: String::new(),
            selected: 0,
            focus: FocusRequest::Keep,
            edit_id: None,
        }
    }
}

impl CommandPanelState {
    pub(in crate::ui) fn is_open(&self) -> bool {
        self.presence == PanelPresence::Open
    }

    pub(in crate::ui) fn mode(&self) -> PanelMode {
        self.mode
    }

    pub(in crate::ui) fn query(&self) -> &str {
        &self.query
    }

    pub(in crate::ui) fn selected(&self) -> usize {
        self.selected
    }

    pub(in crate::ui) fn focus_request(&self) -> FocusRequest {
        self.focus
    }

    /// Mode after a leading `>` or `#`, otherwise the mode last chosen.
    pub(in crate::ui) fn effective_mode(&self) -> PanelMode {
        self.mode.for_query(&self.query)
    }

    /// True when the same shortcut should dismiss the panel instead of switching lists.
    pub(in crate::ui) fn should_close(&self, mode: PanelMode) -> bool {
        self.is_open() && self.effective_mode() == mode
    }

    pub(in crate::ui) fn open(&mut self, mode: PanelMode) {
        self.presence = PanelPresence::Open;
        self.mode = mode;
        self.queued = None;
        self.query.clear();
        self.selected = 0;
        self.focus = FocusRequest::Grab;
    }

    pub(in crate::ui) fn close(&mut self) {
        self.presence = PanelPresence::Closed;
        self.queued = None;
        self.query.clear();
        self.selected = 0;
        self.focus = FocusRequest::Keep;
    }

    pub(in crate::ui) fn take_edit_id(&mut self) -> Option<egui::Id> {
        self.edit_id.take()
    }

    pub(in crate::ui) fn on_report(&mut self, report: &CommandPanelReport) {
        self.queued = report.queued;
        if let Some(id) = report.edit_id {
            self.edit_id = Some(id);
        }
        for event in &report.events {
            self.on_event(event);
        }
        if report.took_focus {
            self.focus = FocusRequest::Keep;
        }
    }

    fn on_event(&mut self, event: &CommandPanelEvent) {
        match event {
            CommandPanelEvent::Query(query) => {
                if query != &self.query {
                    self.selected = 0;
                }
                self.query.clone_from(query);
            }
            CommandPanelEvent::Mode(mode) => {
                self.mode = *mode;
                self.query = strip_mode_prefix(&self.query);
                self.selected = 0;
                self.focus = FocusRequest::Grab;
            }
            CommandPanelEvent::Select(index) => self.selected = *index,
            CommandPanelEvent::Accept(_) | CommandPanelEvent::Close => self.close(),
        }
    }
}

fn push_wrap_command(commands: &mut Vec<CommandSpec>, wrap: WrapGate) {
    match wrap {
        WrapGate::Scroll => commands.push(spec(
            CommandId::WrapLines,
            "Wrap long lines",
            "Fold a line onto the next row when it is wider than the pane",
            "",
        )),
        WrapGate::Wrap => commands.push(spec(
            CommandId::ScrollLines,
            "Scroll long lines",
            "Keep each source line on one row",
            "",
        )),
    }
}

/// Commands the gates allow, in the order an empty query shows them.
pub(in crate::ui) fn commands_for(gates: CommandGates, key: CommandKey) -> Vec<CommandSpec> {
    let mut commands = Vec::with_capacity(18);
    commands.push(spec(
        CommandId::OpenWorkspace,
        "Open workspace",
        "Choose a repository folder",
        key.open_project(),
    ));
    if gates.session == SessionGate::Open {
        push_repository_commands(&mut commands, gates, key);
    }
    push_close_commands(&mut commands, gates.tabs);
    commands.push(spec(
        CommandId::About,
        "About Reviewable",
        "Version and license",
        "",
    ));
    commands.push(spec(
        CommandId::ToggleAgentConsole,
        "Agent console",
        "Toggle the bottom panel to inspect Ask AI or send raw requests",
        "",
    ));
    commands.push(spec(
        CommandId::Page(crate::shell::InternalPage::Ai),
        "AI models",
        "Configure Ask AI providers and API keys",
        "",
    ));
    commands.push(spec(
        CommandId::Page(crate::shell::InternalPage::Settings),
        "User Settings",
        "Theme, fonts and Zen navigation",
        key.settings(),
    ));
    commands.push(spec(
        CommandId::Page(crate::shell::InternalPage::GitHub),
        "Connect GitHub",
        "Manage your account and repository access",
        "",
    ));
    commands.push(spec(
        CommandId::Page(crate::shell::InternalPage::Cli),
        "Manage revw CLI",
        "Install or remove the revw command",
        "",
    ));
    commands.push(spec(
        CommandId::Exit,
        "Exit",
        "Quit and close the window",
        "",
    ));
    commands
}

fn push_repository_commands(commands: &mut Vec<CommandSpec>, gates: CommandGates, key: CommandKey) {
    commands.push(spec(
        CommandId::Refresh,
        "Refresh repository",
        "Reload branches, files, and the diff",
        key.reload_project(),
    ));
    commands.push(spec(
        CommandId::Pull,
        "Pull",
        "Fast-forward the checked-out branch from its upstream.",
        "",
    ));
    commands.push(spec(
        CommandId::Fetch,
        "Fetch",
        "Download remote branch tips. Does not change local branches or files.",
        "",
    ));
    match gates.zen {
        ZenGate::Off => commands.push(spec(
            CommandId::EnterZen,
            "Enter Zen mode",
            "Keyboard navigation with H J K L",
            "Alt+Z",
        )),
        ZenGate::On => {
            commands.push(spec(
                CommandId::ExitZen,
                "Exit Zen mode",
                "Return to mouse navigation",
                "Alt+Z",
            ));
            commands.push(spec(
                CommandId::EnterZenFullscreen,
                "Enter Zen fullscreen",
                "Hide the sidebar and cover the screen",
                "F",
            ));
        }
        ZenGate::Fullscreen => {
            commands.push(spec(
                CommandId::ExitZen,
                "Exit Zen mode",
                "Return to mouse navigation",
                "Alt+Z",
            ));
            commands.push(spec(
                CommandId::ExitZenFullscreen,
                "Exit Zen fullscreen",
                "Show the sidebar again",
                "F",
            ));
        }
    }
    commands.push(spec(
        CommandId::FindInFile,
        "Find in file",
        "Search the open file or diff",
        key.find(),
    ));
    commands.push(spec(
        CommandId::SearchProject,
        "Search in project",
        "Search across repository files",
        key.project_search(),
    ));

    push_wrap_command(commands, gates.wrap);
}

fn push_close_commands(commands: &mut Vec<CommandSpec>, tabs: TabGate) {
    match tabs {
        TabGate::Lone => {}
        TabGate::Last => push_close_several(commands),
        TabGate::Right => {
            push_close_several(commands);
            commands.push(spec(
                CommandId::CloseTabsToTheRight,
                "Close tabs to the right",
                "Close tabs after this one",
                "",
            ));
        }
    }
}

fn push_close_several(commands: &mut Vec<CommandSpec>) {
    commands.push(spec(
        CommandId::CloseTab,
        "Close tab",
        "Close the current tab",
        "",
    ));
    commands.push(spec(
        CommandId::CloseOtherTabs,
        "Close other tabs",
        "Close every tab except this one",
        "",
    ));
}

fn spec(
    id: CommandId,
    title: &'static str,
    detail: &'static str,
    shortcut: &'static str,
) -> CommandSpec {
    CommandSpec {
        id,
        title,
        detail,
        shortcut,
    }
}

/// Leading `>` selects commands. Leading `#` selects diffs.
pub(in crate::ui) fn forced_mode(query: &str) -> Option<PanelMode> {
    let trimmed = query.trim_start();
    if trimmed.starts_with('>') {
        Some(PanelMode::Commands)
    } else if trimmed.starts_with('#') {
        Some(PanelMode::Diffs)
    } else {
        None
    }
}

fn strip_mode_prefix(query: &str) -> String {
    let trimmed = query.trim_start();
    let Some(rest) = trimmed
        .strip_prefix('>')
        .or_else(|| trimmed.strip_prefix('#'))
    else {
        return query.to_owned();
    };
    rest.trim_start().to_owned()
}

pub(super) fn filter_text(query: &str) -> &str {
    let trimmed = query.trim_start();
    let rest = trimmed
        .strip_prefix('>')
        .or_else(|| trimmed.strip_prefix('#'))
        .unwrap_or(trimmed);
    rest.trim()
}

fn has_tokens(filter: &str) -> bool {
    filter.split_whitespace().next().is_some()
}

struct Listed<T> {
    rows: Vec<T>,
    total: usize,
}

fn list_files<'a>(
    files: &'a [PanelFile<'a>],
    recent: &[&'a str],
    query: &str,
) -> Listed<PanelFile<'a>> {
    let merged = merged_files(files, recent);
    let filter = filter_text(query);
    if !has_tokens(filter) {
        let total = merged.len();
        let mut rows = merged;
        rows.truncate(LIST_CAP);
        return Listed { rows, total };
    }
    rank_rows(&merged, filter, |file| file.path)
}

fn list_diffs<'a>(diffs: &'a [PanelDiff<'a>], query: &str) -> Listed<PanelDiff<'a>> {
    let filter = filter_text(query);
    if !has_tokens(filter) {
        let total = diffs.len();
        let rows = diffs.iter().take(LIST_CAP).copied().collect();
        return Listed { rows, total };
    }
    rank_rows(diffs, filter, |diff| diff.path)
}

fn list_commands(commands: &[CommandSpec], query: &str) -> Listed<CommandSpec> {
    let filter = filter_text(query);
    if !has_tokens(filter) {
        let total = commands.len();
        let rows = commands.iter().take(LIST_CAP).copied().collect();
        return Listed { rows, total };
    }
    let mut scored = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        if let Some(score) = rank_command(command, filter) {
            scored.push((score, index, *command));
        }
    }
    sort_scored(&mut scored);
    let total = scored.len();
    let rows = scored
        .into_iter()
        .take(LIST_CAP)
        .map(|(_, _, command)| command)
        .collect();
    Listed { rows, total }
}

fn merged_files<'a>(files: &'a [PanelFile<'a>], recent: &[&'a str]) -> Vec<PanelFile<'a>> {
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    for path in recent {
        if path.is_empty() || !seen.insert(*path) {
            continue;
        }
        let mark = files
            .iter()
            .find(|file| file.path == *path)
            .map_or(FileMark::Plain, |file| file.mark);
        ordered.push(PanelFile { path, mark });
    }
    for file in files {
        if seen.insert(file.path) {
            ordered.push(*file);
        }
    }
    ordered
}

fn rank_rows<T: Copy>(rows: &[T], filter: &str, label: impl Fn(&T) -> &str) -> Listed<T> {
    let mut scored = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(score) = rank_label(label(row), filter) {
            scored.push((score, index, *row));
        }
    }
    sort_scored(&mut scored);
    let total = scored.len();
    let rows = scored
        .into_iter()
        .take(LIST_CAP)
        .map(|(_, _, row)| row)
        .collect();
    Listed { rows, total }
}

fn sort_scored<T>(scored: &mut [(i32, usize, T)]) {
    scored.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
}

fn rank_command(command: &CommandSpec, filter: &str) -> Option<i32> {
    let title = rank_label(command.title, filter);
    let detail = rank_label(command.detail, filter).map(|score| score.saturating_add(30));
    let shortcut = rank_label(command.shortcut, filter).map(|score| score.saturating_add(40));
    [title, detail, shortcut].into_iter().flatten().min()
}

/// Lower scores sort first. `None` when `query` is not a subsequence of `label`.
///
/// Every whitespace-separated token must match. A token that starts a file name
/// ranks ahead of the same letters later in a path.
pub(super) fn rank_label(label: &str, query: &str) -> Option<i32> {
    let mut total: i32 = 0;
    let mut any = false;
    for token in query.split_whitespace() {
        any = true;
        total = total.saturating_add(rank_token(label.as_bytes(), token.as_bytes())?);
    }
    if any { Some(total) } else { None }
}

fn rank_token(haystack: &[u8], token: &[u8]) -> Option<i32> {
    if token.is_empty() {
        return Some(0);
    }
    let mut score: i32 = 0;
    let mut from = 0;
    let mut prev: Option<usize> = None;
    let filename_at = haystack
        .iter()
        .rposition(|byte| *byte == b'/' || *byte == b'\\')
        .map_or(0, |index| index.saturating_add(1));
    for (nth, &wanted) in token.iter().enumerate() {
        let wanted = wanted.to_ascii_lowercase();
        let found = haystack
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, byte)| byte.to_ascii_lowercase() == wanted)
            .map(|(index, _)| index)?;
        if nth == 0 {
            score = score.saturating_add(i32::try_from(found).unwrap_or(i32::MAX));
        } else if let Some(prev_at) = prev {
            let gap = found.saturating_sub(prev_at).saturating_sub(1);
            let gap = i32::try_from(gap).unwrap_or(i32::MAX);
            score = score.saturating_add(gap.saturating_mul(2));
        }
        if prev.is_some_and(|prev_at| prev_at.saturating_add(1) == found) {
            score = score.saturating_sub(5);
        }
        let boundary = found == 0
            || matches!(
                haystack[found - 1],
                b'/' | b'\\' | b'_' | b'-' | b'.' | b' '
            );
        if boundary {
            score = score.saturating_sub(8);
        }
        if found >= filename_at {
            score = score.saturating_sub(3);
        }
        from = found.saturating_add(1);
        prev = Some(found);
    }
    let filename = &haystack[filename_at..];
    let stem_end = filename
        .iter()
        .rposition(|byte| *byte == b'.')
        .unwrap_or(filename.len());
    let stem = &filename[..stem_end];
    if eq_ascii_ignore_case(stem, token) {
        score = score.saturating_sub(50);
    } else if starts_with_ascii_ignore_case(stem, token) {
        score = score.saturating_sub(25);
    }
    Some(score)
}

fn eq_ascii_ignore_case(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn starts_with_ascii_ignore_case(haystack: &[u8], prefix: &[u8]) -> bool {
    haystack.len() >= prefix.len() && eq_ascii_ignore_case(&haystack[..prefix.len()], prefix)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MoveDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CycleDirection {
    Backward,
    Forward,
}

struct KeyPress {
    close: bool,
    accept: Option<TabPlacement>,
    movement: Option<MoveDirection>,
    cycle: Option<CycleDirection>,
}

fn take_keys(ui: &mut egui::Ui) -> KeyPress {
    let mut press = KeyPress {
        close: false,
        accept: None,
        movement: None,
        cycle: None,
    };
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if modifiers.alt {
                return true;
            }
            match key {
                egui::Key::Escape if plain_key(*modifiers) => {
                    press.close = true;
                    false
                }
                egui::Key::Enter => {
                    press.accept = Some(placement_from_modifiers(*modifiers));
                    false
                }
                egui::Key::ArrowDown if plain_key(*modifiers) => {
                    press.movement = Some(MoveDirection::Down);
                    false
                }
                egui::Key::ArrowUp if plain_key(*modifiers) => {
                    press.movement = Some(MoveDirection::Up);
                    false
                }
                egui::Key::Tab if !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd => {
                    press.cycle = Some(if modifiers.shift {
                        CycleDirection::Backward
                    } else {
                        CycleDirection::Forward
                    });
                    false
                }
                _ => true,
            }
        });
    });
    press
}

fn plain_key(modifiers: egui::Modifiers) -> bool {
    !modifiers.shift
        && !modifiers.ctrl
        && !modifiers.command
        && !modifiers.alt
        && !modifiers.mac_cmd
}

fn placement_from_modifiers(modifiers: egui::Modifiers) -> TabPlacement {
    if modifiers.command || modifiers.ctrl || modifiers.mac_cmd {
        TabPlacement::NewTab
    } else {
        TabPlacement::Current
    }
}

pub(in crate::ui) fn pointer_placement(ui: &egui::Ui) -> TabPlacement {
    placement_from_modifiers(ui.input(|input| input.modifiers))
}

fn step_index(selected: usize, len: usize, direction: MoveDirection) -> usize {
    if len == 0 {
        return 0;
    }
    let last = len - 1;
    match direction {
        MoveDirection::Down => {
            if selected >= last {
                0
            } else {
                selected.saturating_add(1)
            }
        }
        MoveDirection::Up => {
            if selected == 0 {
                last
            } else {
                selected.saturating_sub(1)
            }
        }
    }
}

fn cycle_mode(mode: PanelMode, direction: CycleDirection) -> PanelMode {
    let modes = [PanelMode::Files, PanelMode::Diffs, PanelMode::Commands];
    let index = modes.iter().position(|item| *item == mode).unwrap_or(0);
    let next = match direction {
        CycleDirection::Forward => index.saturating_add(1) % modes.len(),
        CycleDirection::Backward => {
            if index == 0 {
                modes.len().saturating_sub(1)
            } else {
                index.saturating_sub(1)
            }
        }
    };
    modes[next]
}

enum RowKind<'a> {
    File(PanelFile<'a>),
    Diff(PanelDiff<'a>),
    Command(CommandSpec),
    Zen(&'a ZenRow),
}

#[derive(Default)]
struct Rows<'a> {
    stale: bool,
    kind: Vec<RowKind<'a>>,
    total: usize,
}

fn build_rows<'a>(props: &CommandPanelProps<'a>, query: &str, mode: PanelMode) -> Rows<'a> {
    if let Some(total) = props.ranked_total
        && matches!(mode, PanelMode::Files | PanelMode::Diffs)
    {
        let kind = if mode != props.mode.for_query(props.query) {
            return Rows {
                stale: true,
                kind: Vec::new(),
                total: 0,
            };
        } else if mode == PanelMode::Files {
            props.files.iter().copied().map(RowKind::File).collect()
        } else {
            props.diffs.iter().copied().map(RowKind::Diff).collect()
        };
        return Rows {
            kind,
            total,
            stale: query != props.query || props.pending.is_some(),
        };
    }
    match mode {
        PanelMode::Files => {
            let listed = list_files(props.files, props.recent, query);
            Rows {
                stale: false,
                kind: listed.rows.into_iter().map(RowKind::File).collect(),
                total: listed.total,
            }
        }
        PanelMode::Diffs => {
            let listed = list_diffs(props.diffs, query);
            Rows {
                stale: false,
                kind: listed.rows.into_iter().map(RowKind::Diff).collect(),
                total: listed.total,
            }
        }
        PanelMode::Zen(_) => Rows {
            kind: props.zen.iter().map(RowKind::Zen).collect(),
            total: props.ranked_total.unwrap_or(props.zen.len()),
            stale: query != props.query || props.pending.is_some(),
        },
        PanelMode::Commands => {
            let listed = list_commands(props.commands, query);
            Rows {
                stale: false,
                kind: listed.rows.into_iter().map(RowKind::Command).collect(),
                total: listed.total,
            }
        }
    }
}

fn choice_for(row: &RowKind<'_>, placement: TabPlacement) -> PanelChoice {
    match row {
        RowKind::File(file) => PanelChoice::File {
            path: file.path.to_owned(),
            placement,
        },
        RowKind::Diff(diff) => PanelChoice::Diff {
            path: diff.path.to_owned(),
            placement,
        },
        RowKind::Zen(row) => PanelChoice::Zen(row.target.clone()),
        RowKind::Command(command) => PanelChoice::Command(command.id, placement),
    }
}

fn alternate_choice(row: &RowKind<'_>, placement: TabPlacement) -> Option<PanelChoice> {
    match row {
        RowKind::File(file) => match file.mark {
            FileMark::Changed => Some(PanelChoice::Diff {
                path: file.path.to_owned(),
                placement,
            }),
            FileMark::Plain => None,
        },
        RowKind::Diff(diff) => {
            if diff.status == "D" {
                None
            } else {
                Some(PanelChoice::File {
                    path: diff.path.to_owned(),
                    placement,
                })
            }
        }
        RowKind::Command(_) | RowKind::Zen(_) => None,
    }
}

/// Paints the floating panel. A click outside is a [`CommandPanelEvent::Close`].
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &CommandPanelProps<'_>) -> CommandPanelReport {
    show_in(ui, props, ui.ctx().viewport_rect())
}

/// Limit both the panel and its outside-click target to the supplied host.
pub(in crate::ui) fn show_in(
    ui: &mut egui::Ui,
    props: &CommandPanelProps<'_>,
    screen: egui::Rect,
) -> CommandPanelReport {
    let edit_id = ui.make_persistent_id("command-panel-query");
    let mut report = CommandPanelReport {
        edit_id: Some(edit_id),
        ..CommandPanelReport::default()
    };
    let keys = take_keys(ui);
    if keys.close {
        surrender(ui, edit_id);
        report.events.push(CommandPanelEvent::Close);
        return report;
    }
    // The opening click lands on the button that showed the panel. Ignore it.
    let outside = backdrop_clicked(ui, screen) && props.focus != FocusRequest::Grab;
    if outside {
        surrender(ui, edit_id);
        report.events.push(CommandPanelEvent::Close);
        return report;
    }

    let mut query = props.query.to_owned();
    let mut mode = props.mode.for_query(&query);
    let mut selected = props.selected;
    let mut focus = props.focus;
    if let Some(direction) = keys.cycle
        && !matches!(mode, PanelMode::Zen(_))
    {
        query = strip_mode_prefix(&query);
        mode = cycle_mode(mode, direction);
        selected = 0;
        focus = FocusRequest::Grab;
    }

    let width = (screen.width() * 0.55).clamp(320.0, 640.0);
    let origin = egui::pos2(screen.center().x, screen.top() + 52.0);
    let panel_id = ui.make_persistent_id("command-panel");
    let mut clicked: Option<PanelChoice> = None;
    let mut rows = Rows::default();
    let mut reveal = if keys.movement.is_some() || focus == FocusRequest::Grab {
        RowReveal::Scroll
    } else {
        RowReveal::Hold
    };

    egui::Area::new(panel_id)
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .pivot(egui::Align2::CENTER_TOP)
        .movable(false)
        .interactable(true)
        .constrain_to(screen)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(width);
                    ui.set_max_width(width);
                    if let Some(picked) = paint_modes(ui, mode, props.pending) {
                        query = strip_mode_prefix(&query);
                        mode = picked;
                        selected = 0;
                        focus = FocusRequest::Grab;
                        reveal = RowReveal::Scroll;
                    }
                    let before_edit = query.clone();
                    paint_query(ui, edit_id, &mut query, mode, focus);
                    if query != before_edit {
                        mode = mode.for_query(&query);
                        selected = 0;
                        reveal = RowReveal::Scroll;
                    }
                    ui.add_space(4.0);
                    rows = build_rows(props, &query, mode);
                    if !rows.stale
                        && let Some(direction) = keys.movement
                    {
                        selected = step_index(selected, rows.kind.len(), direction);
                    }
                    selected = clamp_index(selected, rows.kind.len());
                    let marked = RowMark::Current(selected);
                    let mut hover = None;
                    clicked = paint_list(ui, &rows, marked, &mut hover, reveal, mode, width);
                    // A key press this frame wins over a pointer that is sitting on a row.
                    if !rows.stale
                        && keys.movement.is_none()
                        && keys.accept.is_none()
                        && props.queued.is_none()
                        && let Some(index) = hover
                    {
                        selected = index;
                    }
                    paint_footer(ui, props, &rows, mode);
                });
        });

    let seal = ReportSeal {
        query: &query,
        mode,
        selected,
        focus,
        accept: keys.accept,
        clicked,
        rows: &rows,
    };
    seal_report_with(ui, props, &mut report, edit_id, &seal);
    report
}

struct ReportSeal<'a> {
    query: &'a str,
    mode: PanelMode,
    selected: usize,
    focus: FocusRequest,
    accept: Option<TabPlacement>,
    clicked: Option<PanelChoice>,
    rows: &'a Rows<'a>,
}

fn seal_report_with(
    ui: &mut egui::Ui,
    props: &CommandPanelProps<'_>,
    report: &mut CommandPanelReport,
    edit_id: egui::Id,
    seal: &ReportSeal<'_>,
) {
    let changed = seal.query != props.query || seal.mode != props.mode.for_query(props.query);
    if changed {
        ui.ctx().request_repaint();
    }
    let accept = seal.accept.or(if changed { None } else { props.queued });
    if seal.query != props.query {
        report
            .events
            .push(CommandPanelEvent::Query(seal.query.to_owned()));
    }
    if forced_mode(seal.query).is_none() && seal.mode != props.mode {
        report.events.push(CommandPanelEvent::Mode(seal.mode));
    }
    if seal.selected != props.selected {
        report.events.push(CommandPanelEvent::Select(seal.selected));
    }
    if seal.rows.stale {
        report.queued = accept;
        report.took_focus = seal.focus == FocusRequest::Grab;
        return;
    }
    if let Some(choice) = seal.clicked.clone() {
        surrender(ui, edit_id);
        report.events.push(CommandPanelEvent::Accept(choice));
        return;
    }
    if let Some(placement) = accept
        && let Some(row) = seal.rows.kind.get(seal.selected)
    {
        surrender(ui, edit_id);
        report
            .events
            .push(CommandPanelEvent::Accept(choice_for(row, placement)));
    }
    if seal.focus == FocusRequest::Grab {
        report.took_focus = true;
    }
}

fn clamp_index(selected: usize, len: usize) -> usize {
    if len == 0 { 0 } else { selected.min(len - 1) }
}

fn backdrop_clicked(ui: &mut egui::Ui, screen: egui::Rect) -> bool {
    let id = ui.make_persistent_id("command-panel-backdrop");
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .movable(false)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            // Hit the whole viewport. `allocate_rect` only covers the area's
            // cursor, so a click beside the panel would fall through to the editor.
            let response = ui.interact(screen, id.with("hit"), egui::Sense::click());
            if ui.is_rect_visible(screen) {
                ui.painter()
                    .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(80));
            }
            response.clicked()
        });
    shown.inner
}

fn surrender(ui: &egui::Ui, id: egui::Id) {
    ui.memory_mut(|mem| mem.surrender_focus(id));
}

fn paint_modes(
    ui: &mut egui::Ui,
    mode: PanelMode,
    pending: Option<std::time::Instant>,
) -> Option<PanelMode> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let PanelMode::Zen(list) = mode {
            ui.strong(match list {
                ZenList::Pulls => "Pull requests",
                ZenList::Branches => "Branches",
                ZenList::Hunks => "Hunks in this file",
            });
        } else {
            for (label, candidate) in [
                ("Files", PanelMode::Files),
                ("Diffs", PanelMode::Diffs),
                ("Commands", PanelMode::Commands),
            ] {
                let response = ui
                    .selectable_label(mode == candidate, label)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    picked = Some(candidate);
                }
            }
        }
        if mode != PanelMode::Commands
            && let Some(started) = pending
        {
            let delay = super::app::PROGRESS_SHOW_DELAY.saturating_sub(started.elapsed());
            if delay.is_zero() {
                super::progress::paint_spinner(ui, 11.0);
                ui.label(egui::RichText::new("Updating…").small().weak());
            } else {
                ui.ctx().request_repaint_after(delay);
            }
        }
    });
    picked
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowMark {
    None,
    Current(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowReveal {
    Hold,
    Scroll,
}

fn paint_query(
    ui: &mut egui::Ui,
    edit_id: egui::Id,
    query: &mut String,
    mode: PanelMode,
    focus: FocusRequest,
) {
    let grab = focus == FocusRequest::Grab;
    if grab {
        ui.memory_mut(|mem| mem.request_focus(edit_id));
    }
    let hint = match mode {
        PanelMode::Files => "File name, # for diffs, > for commands",
        PanelMode::Diffs => "Changed file, > for commands",
        PanelMode::Zen(ZenList::Pulls) => "Search by title, #number, @author or branch",
        PanelMode::Zen(ZenList::Branches) => "Search branch names",
        PanelMode::Zen(ZenList::Hunks) => "Search changed text or hunk headers",
        PanelMode::Commands => "Command",
    };
    let response = ui.add(
        egui::TextEdit::singleline(query)
            .id(edit_id)
            .desired_width(f32::INFINITY)
            .hint_text(hint)
            .return_key(None),
    );
    if grab {
        response.request_focus();
        if !response.changed()
            && let Some(mut edit_state) = egui::TextEdit::load_state(ui.ctx(), edit_id)
        {
            edit_state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all_str(query)));
            edit_state.store(ui.ctx(), edit_id);
        }
    }
}

fn paint_list(
    ui: &mut egui::Ui,
    rows: &Rows<'_>,
    marked: RowMark,
    hover: &mut Option<usize>,
    reveal: RowReveal,
    mode: PanelMode,
    width: f32,
) -> Option<PanelChoice> {
    let row_h = ui.spacing().interact_size.y;
    let list_h = row_h * count_rows(VISIBLE_ROWS) + 4.0;
    let mut clicked = None;
    ui.allocate_ui(egui::vec2(width, list_h), |ui| {
        egui::ScrollArea::vertical()
            .max_height(list_h)
            .auto_shrink([false, false])
            .id_salt(("command-panel-rows", mode_salt(mode)))
            .show(ui, |ui| {
                if rows.kind.is_empty() {
                    return;
                }
                if rows.stale {
                    // Disable both row actions without dimming the list on each keystroke.
                    let opacity = ui.opacity();
                    ui.disable();
                    ui.set_opacity(opacity);
                }
                for (index, row) in rows.kind.iter().enumerate() {
                    let mark = match marked {
                        RowMark::Current(current) if current == index => RowMark::Current(index),
                        RowMark::Current(_) | RowMark::None => RowMark::None,
                    };
                    if let Some(choice) = paint_row(ui, row, index, mark, reveal, hover) {
                        clicked = Some(choice);
                    }
                }
            });
    });
    clicked
}

fn mode_salt(mode: PanelMode) -> &'static str {
    match mode {
        PanelMode::Files => "files",
        PanelMode::Diffs => "diffs",
        PanelMode::Zen(_) => "zen",
        PanelMode::Commands => "commands",
    }
}

fn count_rows(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

fn paint_row(
    ui: &mut egui::Ui,
    row: &RowKind<'_>,
    index: usize,
    mark: RowMark,
    reveal: RowReveal,
    hover: &mut Option<usize>,
) -> Option<PanelChoice> {
    let marked = matches!(mark, RowMark::Current(_));
    let reveal = reveal == RowReveal::Scroll;
    let mut clicked = None;
    let placement = pointer_placement(ui);
    let alternate = alternate_choice(row, placement);
    ui.push_id(index, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let side = if alternate.is_some() { 56.0 } else { 0.0 };
            let button_w = (ui.available_width() - side).max(40.0);
            let label = row_label(ui, row);
            // `add_sized` forces a centered layout, so a stretched button
            // paints its label in the middle of the row.
            let response = paint_selectable_row(ui, button_w, mark, label);
            if reveal && marked {
                response.scroll_to_me(Some(egui::Align::Center));
            }
            if response.hovered() {
                *hover = Some(index);
            }
            if response.clicked() {
                clicked = Some(choice_for(row, placement));
            }
            if let Some(choice) = alternate.clone() {
                let (alt_label, tip) = match row {
                    RowKind::File(_) => ("Diff", "Open the git diff"),
                    RowKind::Diff(_) => ("File", "Open the file"),
                    RowKind::Command(_) | RowKind::Zen(_) => ("", ""),
                };
                let alt = ui
                    .button(alt_label)
                    .on_hover_text(tip)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if alt.clicked() {
                    clicked = Some(choice);
                }
            }
        });
    });
    clicked
}

/// Full-width row with the label on the left. A selected or hovered row paints the same fill as a selectable.
fn paint_selectable_row(
    ui: &mut egui::Ui,
    width: f32,
    mark: RowMark,
    label: egui::WidgetText,
) -> egui::Response {
    let selected = matches!(mark, RowMark::Current(_));
    let padding = ui.spacing().button_padding;
    let height = ui.spacing().interact_size.y;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let text_width = (width - 2.0 * padding.x).max(0.0);
        let galley = label.into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_width,
            egui::TextStyle::Button,
        );
        let pos = egui::pos2(
            rect.left() + padding.x,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(pos, galley, visuals.text_color());
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn row_label(ui: &egui::Ui, row: &RowKind<'_>) -> egui::WidgetText {
    match row {
        RowKind::File(file) => left_job(icon_label(
            ui,
            file_icon(file.path, EntryKind::File),
            file.path,
        ))
        .into(),
        RowKind::Diff(diff) => left_job(diff_label(ui, diff)).into(),
        RowKind::Zen(row) => row.label.as_str().into(),
        RowKind::Command(command) => left_job(command_label(ui, command)).into(),
    }
}

fn diff_label(ui: &egui::Ui, diff: &PanelDiff<'_>) -> egui::text::LayoutJob {
    let mut job = icon_label(ui, file_icon(diff.path, EntryKind::File), diff.path);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let weak = ui.visuals().weak_text_color();
    append_text(&mut job, &format!("  {}", diff.status), &font, weak);
    match diff.stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => {
            append_text(
                &mut job,
                &format!("  {added}"),
                &font,
                added_count_color(ui),
            );
            append_text(
                &mut job,
                &format!(" {removed}"),
                &font,
                removed_count_color(ui),
            );
        }
        Some(FileListMark::Marker(marker)) => {
            append_text(&mut job, &format!("  {marker}"), &font, weak);
        }
        None => {}
    }
    job
}

fn command_label(ui: &egui::Ui, command: &CommandSpec) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = if let CommandId::Page(page) = command.id
        && let Some(icon) = super::page_icon::PageIcon::internal(page)
    {
        icon.label(ui, command.title)
    } else {
        let mut label = egui::text::LayoutJob::default();
        append_text(&mut label, command.title, &font, ui.visuals().text_color());
        label
    };
    if !command.detail.is_empty() {
        append_text(
            &mut job,
            &format!("  {}", command.detail),
            &font,
            ui.visuals().weak_text_color(),
        );
    }
    if !command.shortcut.is_empty() {
        append_text(
            &mut job,
            &format!("  {}", command.shortcut),
            &font,
            ui.visuals().weak_text_color(),
        );
    }
    job
}

fn left_job(mut job: egui::text::LayoutJob) -> egui::text::LayoutJob {
    job.halign = egui::Align::LEFT;
    job
}

fn append_text(
    job: &mut egui::text::LayoutJob,
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
) {
    job.append(
        text,
        0.0,
        egui::TextFormat {
            font_id: font.clone(),
            color,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
}

fn paint_footer(
    ui: &mut egui::Ui,
    props: &CommandPanelProps<'_>,
    rows: &Rows<'_>,
    mode: PanelMode,
) {
    ui.add_space(4.0);
    let message = footer_message(props, rows, mode, CommandKey::current(ui.ctx()));
    ui.add(egui::Label::new(egui::RichText::new(message).small().weak()).truncate());
}

fn footer_message(
    props: &CommandPanelProps<'_>,
    rows: &Rows<'_>,
    mode: PanelMode,
    key: CommandKey,
) -> String {
    let hint = match mode {
        PanelMode::Commands => {
            "Up and down to select. Enter runs the command. Tab switches list. Esc closes."
                .to_owned()
        }
        PanelMode::Zen(_) => "↑ ↓ to select. Enter to jump. Esc to cancel.".to_owned(),
        PanelMode::Files | PanelMode::Diffs => format!(
            "Up and down to select. Enter opens. {} opens a new tab. Tab switches list. Esc closes.",
            key.new_tab()
        ),
    };
    let status = if rows.stale {
        String::new()
    } else if rows.kind.is_empty() {
        empty_message(props, mode).to_owned()
    } else if rows.total > rows.kind.len() {
        format!(
            "{} of {}. Keep typing to narrow the list.",
            rows.kind.len(),
            rows.total
        )
    } else if mode == PanelMode::Files && props.tree == TreeCap::Truncated {
        "File list was cut short.".to_owned()
    } else {
        String::new()
    };
    if status.is_empty() {
        hint
    } else {
        format!("{status} {hint}")
    }
}

fn empty_message(props: &CommandPanelProps<'_>, mode: PanelMode) -> &'static str {
    if props.session == SessionGate::Closed && mode != PanelMode::Commands {
        return "Open a workspace to list files.";
    }
    match mode {
        PanelMode::Files => "No matching files.",
        PanelMode::Diffs => {
            if props.diffs.is_empty() && !has_tokens(filter_text(props.query)) {
                "No files in this diff."
            } else {
                "No matching diffs."
            }
        }
        PanelMode::Zen(_) => "No matches.",
        PanelMode::Commands => "No matching commands.",
    }
}

#[cfg(test)]
mod tests {
    use super::super::shortcut::CommandKey;
    use super::CommandGates;
    use super::CommandId;
    use super::CommandPanelEvent;
    use super::CommandPanelState;
    use super::FileMark;
    use super::FocusRequest;
    use super::PanelFile;
    use super::PanelMode;
    use super::SessionGate;
    use super::TabGate;
    use super::WrapGate;
    use super::ZenGate;
    use super::commands_for;
    use super::forced_mode;
    use super::list_commands;
    use super::list_files;
    use super::rank_label;
    use super::tab_gate;

    fn file(path: &str, mark: FileMark) -> PanelFile<'_> {
        PanelFile { path, mark }
    }

    #[test]
    fn previous_rows_stay_visible_but_enter_waits_for_fresh_results() {
        let ctx = egui::Context::default();
        let mut props = super::CommandPanelProps {
            mode: PanelMode::Files,
            query: "",
            selected: 0,
            focus: FocusRequest::Grab,
            pending: None,
            queued: None,
            zen: &[],
            ranked_total: Some(1),
            files: &[file("old.rs", FileMark::Plain)],
            diffs: &[],
            commands: &[],
            recent: &[],
            session: SessionGate::Open,
            tree: super::TreeCap::Full,
        };
        let frame = |props: &super::CommandPanelProps<'_>, events| {
            let mut report = super::CommandPanelReport::default();
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| report = super::show(ui, props));
            output.textures_delta.clear();
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                    _ => None,
                })
                .collect();
            (report, text)
        };
        frame(&props, vec![]);
        props.focus = FocusRequest::Keep;
        let (_, before) = frame(&props, vec![]);
        let row = before
            .iter()
            .find(|(text, _)| text.contains("old.rs"))
            .unwrap();
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        let (edit, painted) = frame(&props, vec![egui::Event::Text("n".into()), enter]);
        assert!(painted.contains(row));
        assert_eq!(edit.events, [CommandPanelEvent::Query("n".into())]);
        assert_eq!(edit.queued, Some(super::TabPlacement::NewTab));
        props.query = "n";
        props.queued = edit.queued;
        props.pending = std::time::Instant::now().checked_sub(crate::ui::app::PROGRESS_SHOW_DELAY);
        let (waiting, painted) = frame(&props, vec![]);
        assert!(painted.contains(row));
        assert!(painted.iter().any(|(text, _)| text == "Updating…"));
        assert_eq!(waiting.events, []);
        assert_eq!(waiting.queued, edit.queued);
        props.pending = None;
        let files = [file("new.rs", FileMark::Plain)];
        props.files = &files;
        let (ready, _) = frame(&props, vec![]);
        assert_eq!(
            ready.events,
            [CommandPanelEvent::Accept(super::PanelChoice::File {
                path: "new.rs".into(),
                placement: super::TabPlacement::NewTab
            })]
        );
        assert_eq!(ready.queued, None);
    }

    #[test]
    fn filename_prefix_ranks_ahead_of_a_later_subsequence() {
        let main = rank_label("src/main.rs", "main").expect("main.rs matches");
        let remainder = rank_label("src/domain/remainder.rs", "main").expect("remainder matches");
        assert!(
            main < remainder,
            "src/main.rs ({main}) should rank ahead of remainder.rs ({remainder})"
        );
        assert!(
            rank_label("src/main.rs", "zzz").is_none(),
            "zzz is not a subsequence of src/main.rs"
        );
    }

    #[test]
    fn every_token_must_match() {
        assert!(rank_label("src/ui/app/mod.rs", "ui mod").is_some());
        assert!(
            rank_label("src/main.rs", "ui mod").is_none(),
            "main.rs does not contain both tokens"
        );
    }

    #[test]
    fn equal_scores_keep_input_order() {
        let files = [file("a.rs", FileMark::Plain), file("b.rs", FileMark::Plain)];
        let listed = list_files(&files, &[], "rs");
        assert_eq!(listed.rows[0].path, "a.rs");
        assert_eq!(listed.rows[1].path, "b.rs");
    }

    #[test]
    fn empty_query_puts_open_tabs_first_and_caps_the_list() {
        let files: Vec<PanelFile<'_>> = (0..45)
            .map(|index| file(leaked_path(index), FileMark::Plain))
            .collect();
        let recent = ["p-10", "p-2"];
        let listed = list_files(&files, &recent, "");
        assert_eq!(listed.total, 45);
        assert_eq!(listed.rows.len(), 40);
        assert_eq!(listed.rows[0].path, "p-10");
        assert_eq!(listed.rows[1].path, "p-2");
        assert_eq!(listed.rows[2].path, "p-0");
    }

    fn leaked_path(index: usize) -> &'static str {
        // Tests only. The string lives until process exit.
        Box::leak(format!("p-{index}").into_boxed_str())
    }

    #[test]
    fn hash_prefix_selects_diffs_and_angle_selects_commands() {
        assert_eq!(forced_mode("  #main"), Some(PanelMode::Diffs));
        assert_eq!(forced_mode(">exit"), Some(PanelMode::Commands));
        assert_eq!(forced_mode("main.rs"), None);
        let listed = list_commands(
            &commands_for(
                CommandGates {
                    session: SessionGate::Closed,
                    zen: ZenGate::Off,
                    wrap: WrapGate::Scroll,
                    tabs: TabGate::Lone,
                },
                CommandKey::Ctrl,
            ),
            "> exit",
        );
        assert_eq!(listed.rows[0].id, CommandId::Exit);
    }

    #[test]
    fn commands_follow_the_open_repository_and_zen_state() {
        let closed = commands_for(
            CommandGates {
                session: SessionGate::Closed,
                zen: ZenGate::Off,
                wrap: WrapGate::Scroll,
                tabs: TabGate::Lone,
            },
            CommandKey::Ctrl,
        );
        assert!(
            closed
                .iter()
                .any(|command| command.id == CommandId::OpenWorkspace)
        );
        assert!(closed.iter().any(|command| command.id == CommandId::Exit));
        assert!(
            closed
                .iter()
                .all(|command| command.id != CommandId::EnterZen)
        );
        assert!(closed.iter().all(|command| command.id != CommandId::Fetch));
        assert!(closed.iter().all(|command| command.id != CommandId::Pull));

        let zen = commands_for(
            CommandGates {
                session: SessionGate::Open,
                zen: ZenGate::On,
                wrap: WrapGate::Scroll,
                tabs: TabGate::Lone,
            },
            CommandKey::Ctrl,
        );
        assert!(zen.iter().any(|command| command.id == CommandId::Fetch));
        assert!(zen.iter().any(|command| command.id == CommandId::Pull));
        assert!(zen.iter().any(|command| command.id == CommandId::ExitZen));
        assert!(
            zen.iter()
                .any(|command| command.id == CommandId::EnterZenFullscreen)
        );
        assert!(zen.iter().all(|command| command.id != CommandId::EnterZen));

        let full = commands_for(
            CommandGates {
                session: SessionGate::Open,
                zen: ZenGate::Fullscreen,
                wrap: WrapGate::Scroll,
                tabs: TabGate::Lone,
            },
            CommandKey::Cmd,
        );
        assert!(
            full.iter()
                .any(|command| command.id == CommandId::ExitZenFullscreen)
        );

        assert!(
            full.iter().all(|command| command.id != CommandId::CloseTab),
            "one tab has nothing to close"
        );
        assert!(
            full.iter()
                .any(|command| command.id == CommandId::WrapLines)
        );
    }

    #[test]
    fn wrap_command_follows_the_line_mode() {
        let scroll = commands_for(
            CommandGates {
                session: SessionGate::Open,
                zen: ZenGate::Off,
                wrap: WrapGate::Scroll,
                tabs: TabGate::Lone,
            },
            CommandKey::Ctrl,
        );
        assert!(
            scroll
                .iter()
                .any(|command| command.id == CommandId::WrapLines)
        );
        assert!(
            scroll
                .iter()
                .all(|command| command.id != CommandId::ScrollLines)
        );
        let wrapped = commands_for(
            CommandGates {
                session: SessionGate::Open,
                zen: ZenGate::Off,
                wrap: WrapGate::Wrap,
                tabs: TabGate::Lone,
            },
            CommandKey::Ctrl,
        );
        assert!(
            wrapped
                .iter()
                .any(|command| command.id == CommandId::ScrollLines)
        );
        let closed = commands_for(gates(TabGate::Lone), CommandKey::Ctrl);
        assert!(closed.iter().all(|command| {
            command.id != CommandId::WrapLines && command.id != CommandId::ScrollLines
        }));
    }

    #[test]
    fn close_tab_commands_follow_the_strip() {
        assert_eq!(tab_gate(1, 0), TabGate::Lone);
        assert_eq!(tab_gate(3, 2), TabGate::Last);
        assert_eq!(tab_gate(3, 0), TabGate::Right);
        assert_eq!(tab_gate(3, 1), TabGate::Right);

        let last = close_ids(TabGate::Last);
        assert_eq!(last, vec![CommandId::CloseTab, CommandId::CloseOtherTabs]);
        let right = close_ids(TabGate::Right);
        assert_eq!(
            right,
            vec![
                CommandId::CloseTab,
                CommandId::CloseOtherTabs,
                CommandId::CloseTabsToTheRight,
            ]
        );
        let listed = list_commands(
            &commands_for(gates(TabGate::Right), CommandKey::Ctrl),
            "close tab",
        );
        assert_eq!(listed.rows.len(), 3);
        assert!(listed.rows.iter().all(|command| matches!(
            command.id,
            CommandId::CloseTab | CommandId::CloseOtherTabs | CommandId::CloseTabsToTheRight
        )));
    }

    fn gates(tabs: TabGate) -> CommandGates {
        CommandGates {
            session: SessionGate::Closed,
            zen: ZenGate::Off,
            wrap: WrapGate::Scroll,
            tabs,
        }
    }

    fn close_ids(tabs: TabGate) -> Vec<CommandId> {
        commands_for(gates(tabs), CommandKey::Ctrl)
            .into_iter()
            .map(|command| command.id)
            .filter(|id| {
                matches!(
                    id,
                    CommandId::CloseTab
                        | CommandId::CloseOtherTabs
                        | CommandId::CloseTabsToTheRight
                )
            })
            .collect()
    }

    #[test]
    fn typing_a_prefix_switches_mode_and_a_chip_clears_it() {
        let mut state = CommandPanelState::default();
        state.open(PanelMode::Files);
        state.on_event(&CommandPanelEvent::Query(">exit".to_owned()));
        assert_eq!(state.effective_mode(), PanelMode::Commands);
        assert_eq!(state.mode(), PanelMode::Files);
        assert_eq!(state.selected(), 0);
        state.on_event(&CommandPanelEvent::Query("exit".to_owned()));
        assert_eq!(
            state.effective_mode(),
            PanelMode::Files,
            "deleting the > prefix returns to the list the chip had selected"
        );
        state.on_event(&CommandPanelEvent::Query(">exit".to_owned()));
        state.on_event(&CommandPanelEvent::Mode(PanelMode::Files));
        assert_eq!(state.mode(), PanelMode::Files);
        assert_eq!(state.query(), "exit");
        assert_eq!(state.focus_request(), FocusRequest::Grab);
    }

    #[test]
    fn the_same_shortcut_closes_and_a_different_one_switches() {
        let mut state = CommandPanelState::default();
        state.open(PanelMode::Files);
        assert!(state.should_close(PanelMode::Files));
        assert!(!state.should_close(PanelMode::Commands));
        state.on_event(&CommandPanelEvent::Query("#lib".to_owned()));
        assert!(state.should_close(PanelMode::Diffs));
        assert!(!state.should_close(PanelMode::Files));
    }
}
