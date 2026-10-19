//! Three-pane review shell: changes, diff, and a local explanation.

use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::fonts;
use iconflow::try_icon;

use crate::diff::DiffLine;
use crate::diff::LineKind;
use crate::diff::ParsedDiff;
use crate::diff::SplitRow;
use crate::git::ChangedFile;
use crate::git::FileListMark;
use crate::git::FileStat;
use crate::git::TreeNode;
use crate::graph::Diagram;
use crate::graph::PathTone;
use crate::graph::PlacedNode;
use crate::highlight::Highlighted;
use crate::highlight::TokenKind;
use crate::highlight::TokenSpan;
use crate::shell::SymbolActivation;
use crate::shell::file_click_opens_new_tab;
use crate::shell::symbol_activation;
use crate::symbols::CallPath;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;

const ROW_H: f32 = 18.0;
const GUTTER_W: f32 = 68.0;
const CODE_SIZE: f32 = 13.0;
/// Ease a definition into view. egui's scroll animation uses this fixed duration.
const JUMP_SECS: f32 = 0.25;
const PATH_ICON_NAMES: &[&str] = &["path", "git-branch", "flow-arrow", "signpost"];
const LEFT_MIN: f32 = 180.0;
const LEFT_MAX: f32 = 520.0;
const CENTER_MIN: f32 = 360.0;
const EXPLAIN_MIN: f32 = 240.0;
const EXPLAIN_COLLAPSED: f32 = 36.0;
/// A jump keeps the whole file, same as selecting the file from the change list.
const JUMP_DIFF_CONTEXT: u32 = crate::git::FULL_FILE_CONTEXT;
const SPLIT_GAP: f32 = 6.0;

pub struct ReviewApp {
    path_input: String,
    session: Option<Session>,
    error: Option<String>,
    side_tab: SideTab,
    diff_mode: DiffMode,
    explain_open: bool,
    /// Kept for the life of the window. Collapse returns to the side column.
    explain_expanded: bool,
    path_edit_id: Option<egui::Id>,
    jump: Option<JumpMotion>,
    picker: Option<PathBuf>,
    hover: Option<Hover>,
    code: CodeState,
    index_wait: Option<IndexWait>,
    highlight_wait: Option<HighlightWait>,
    generation: u64,
    highlight_generation: u64,
    styled: bool,
    sidebar_width: f32,
    explain_width: f32,
    split_ratio: f32,
    split_path: String,
    split_divider: Option<egui::Rect>,
    split_track: Option<egui::Rect>,
    divider_drag: bool,
    left_handle_x: f32,
    explain_handle_x: Option<f32>,
    /// Character columns of a call expression the next jump should select.
    jump_span: Option<(usize, usize)>,
    edge_cursor: Option<EdgeCursor>,
    tabs: crate::shell::TabStrip,
    /// Selection for each tab, in the same order as `tabs`.
    selections: Vec<Option<CodeSelection>>,
    restoring: bool,
    hunk_at: u32,
    notes: Vec<crate::shell::Note>,
    draft: Option<crate::shell::NoteDraft>,
    notes_open: bool,
    gutter: Option<GutterDrag>,
    /// Name of a graph block hovered on the previous frame.
    occurrence: Option<String>,
    note_edit_id: Option<egui::Id>,
}

struct IndexWait {
    generation: u64,
    rx: mpsc::Receiver<(u64, SymbolIndex)>,
}

struct HighlightWait {
    rx: mpsc::Receiver<HighlightDone>,
}

struct HighlightJob {
    generation: u64,
    root: PathBuf,
    path: String,
    base: String,
    review: String,
    three_dot: bool,
    file_text: Option<String>,
}

struct HighlightDone {
    generation: u64,
    path: String,
    base: String,
    review: String,
    file_hash: Option<u64>,
    new_side: Option<Highlighted>,
    old_side: Option<Highlighted>,
}

struct FileHighlights {
    path: String,
    new_side: Option<Highlighted>,
    old_side: Option<Highlighted>,
}

struct Session {
    root: PathBuf,
    branches: Vec<String>,
    default_branch: String,
    review_branch: String,
    base_branch: String,
    three_dot: bool,
    compare_note: String,
    changes: Vec<ChangedFile>,
    tree: TreeNode,
    tree_truncated: bool,
    index: SymbolIndex,
    index_ready: bool,
    center: Center,
    cursor: Option<CursorInfo>,
    call_path: Option<CallPath>,
    highlights: Option<FileHighlights>,
    highlight_line: Option<u32>,
    scroll_line: Option<u32>,
    scroll_name: String,
    /// Name to land on after a jump. `scroll_name` is taken when the motion starts.
    land_name: String,
}

enum Center {
    None,
    Diff {
        path: String,
        parsed: ParsedDiff,
        /// The system git binary produced this diff after gitoxide failed.
        fallback: bool,
    },
    File {
        path: String,
        lines: Vec<String>,
        truncated: bool,
    },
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
    name: String,
    token: egui::Rect,
    /// Toolbar rect from the previous frame. A press inside it is a button click.
    bar: Option<egui::Rect>,
}

struct IdentHit {
    name: String,
    file: String,
    line: Option<u32>,
    token: egui::Rect,
    jump: bool,
    new_tab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextLoc {
    row: usize,
    col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CodeSelection {
    anchor: TextLoc,
    head: TextLoc,
    /// 0 is the unified view, the file view, or the left side of a split diff.
    side: u8,
    dragging: bool,
}

#[derive(Clone, Copy)]
struct LocHit {
    loc: TextLoc,
    side: u8,
}

struct RowGeom {
    row: usize,
    side: u8,
    origin: egui::Pos2,
    rect: egui::Rect,
    galley: std::sync::Arc<egui::Galley>,
    line_no: Option<u32>,
}

struct GutterDrag {
    anchor: u32,
    head: u32,
    side: u8,
}

#[derive(Clone)]
struct MenuIdent {
    name: String,
    file: String,
    line: Option<u32>,
}

enum MenuPick {
    CallPath(String),
    Open {
        name: String,
        file: String,
        line: Option<u32>,
        new_tab: bool,
    },
}

#[derive(Default)]
struct CodeState {
    selection: Option<CodeSelection>,
    focused: bool,
    geoms: Vec<RowGeom>,
    view_key: String,
    pressed_inside: bool,
    /// Pointer is over the hover toolbar, so this press must not start a selection.
    suppress_press: bool,
    /// Set by the right-click Copy item. Handled after the menu closes.
    copy_menu: bool,
    menu_ident: Option<MenuIdent>,
    menu_pick: Option<MenuPick>,
}

struct JumpMotion {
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

#[derive(Clone, Copy)]
struct PointerFrame {
    pos: Option<egui::Pos2>,
    pressed: bool,
    released: bool,
    down: bool,
    shift: bool,
    jump: bool,
    double: bool,
    alt: bool,
}

struct PaintEnv<'a> {
    code: &'a mut CodeState,
    pointer: PointerFrame,
    line: Option<u32>,
    index: Option<&'a SymbolIndex>,
    tab_id: u64,
    occurrence: Option<&'a str>,
    gutter_span: Option<(u8, u32, u32)>,
    /// 0..1 brightness added to the jump target while the scroll eases in.
    pulse: f32,
    scroll_line: Option<u32>,
    split_ratio: f32,
    divider: &'a mut Option<egui::Rect>,
    track: &'a mut Option<egui::Rect>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideTab {
    Changes,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffMode {
    Unified,
    Split,
}

enum Cmd {
    OpenPath,
    Browse,
    Refresh,
    Review(String),
    Base(String),
    Focus {
        name: String,
        file: String,
        line: Option<u32>,
    },
    Goto {
        name: String,
        file: String,
        line: Option<u32>,
        from_diff: bool,
        new_tab: bool,
    },
    CallPath(String),
    OpenSymbol {
        path: String,
        line: u32,
        name: String,
    },
    PickerUp,
    PickerEnter(PathBuf),
    PickerChoose,
    CycleEdge {
        from: String,
        to: String,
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
    SelectTab(usize),
    CloseTab(usize),
    RevealLine(u32),
    FileNote,
    ToggleNotes,
}

impl ReviewApp {
    pub fn new(path: Option<String>) -> Self {
        let path_input = path.unwrap_or_default();
        let mut app = Self {
            path_input,
            session: None,
            error: None,
            side_tab: SideTab::Changes,
            diff_mode: DiffMode::Unified,
            explain_open: true,
            explain_expanded: false,
            path_edit_id: None,
            jump: None,
            picker: None,
            hover: None,
            code: CodeState::default(),
            index_wait: None,
            highlight_wait: None,
            generation: 0,
            highlight_generation: 0,
            styled: false,
            sidebar_width: 280.0,
            explain_width: 360.0,
            split_ratio: 0.5,
            split_path: String::new(),
            split_divider: None,
            split_track: None,
            divider_drag: false,
            left_handle_x: f32::NAN,
            explain_handle_x: None,
            jump_span: None,
            edge_cursor: None,
            tabs: crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank()),
            selections: vec![None],
            restoring: false,
            hunk_at: 0,
            notes: Vec::new(),
            draft: None,
            notes_open: false,
            gutter: None,
            occurrence: None,
            note_edit_id: None,
        };
        if !app.path_input.is_empty() {
            app.open_input();
        }
        app
    }

    fn poll_index(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.index_wait else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok((ticket, index))) => {
                self.index_wait = None;
                if ticket == generation
                    && let Some(session) = &mut self.session
                {
                    session.index = index;
                    session.index_ready = true;
                }
            }
            (_, Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            (_, Err(mpsc::TryRecvError::Disconnected)) => {
                self.index_wait = None;
            }
        }
    }

    fn poll_highlight(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.highlight_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.highlight_wait = None;
                self.store_highlight(done);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.highlight_wait = None;
            }
        }
    }

    fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let path_matches = match &session.center {
            Center::Diff { path, .. } | Center::File { path, .. } => path == &done.path,
            Center::None => false,
        };
        if !path_matches || session.base_branch != done.base || session.review_branch != done.review
        {
            return;
        }
        if let Some(expected) = done.file_hash
            && let Center::File { lines, .. } = &session.center
            && content_hash(&join_lines(lines)) != expected
        {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                new_side: done.new_side,
                old_side: done.old_side,
            });
        }
    }

    fn start_highlight(&mut self) {
        let prepared = self.prepare_highlight();
        let Some(mut job) = prepared else {
            if let Some(session) = &mut self.session {
                session.highlights = None;
            }
            self.highlight_wait = None;
            return;
        };
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        self.highlight_generation = self.highlight_generation.saturating_add(1);
        job.generation = self.highlight_generation;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-highlight".to_owned())
            .spawn(move || {
                let _ = tx.send(run_highlight(job));
            }) {
            Ok(_) => {
                self.highlight_wait = Some(HighlightWait { rx });
            }
            Err(err) => {
                self.highlight_wait = None;
                self.error = Some(format!("Could not start highlighting: {err}"));
            }
        }
    }

    fn prepare_highlight(&self) -> Option<HighlightJob> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::None => None,
            Center::Diff { path, .. } if crate::highlight::can_highlight(path) => {
                Some(HighlightJob {
                    generation: 0,
                    root: session.root.clone(),
                    path: path.clone(),
                    base: session.base_branch.clone(),
                    review: session.review_branch.clone(),
                    three_dot: session.three_dot,
                    file_text: None,
                })
            }
            Center::File {
                path,
                lines,
                truncated,
            } if !truncated && crate::highlight::can_highlight(path) => Some(HighlightJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.base_branch.clone(),
                review: session.review_branch.clone(),
                three_dot: session.three_dot,
                file_text: Some(join_lines(lines)),
            }),
            Center::Diff { .. } | Center::File { .. } => None,
        }
    }

    fn open_input(&mut self) {
        let text = self.path_input.trim();
        if text.is_empty() {
            self.error = Some("Enter a path to a Git working tree.".to_owned());
            return;
        }
        match crate::git::open_repo(Path::new(text)) {
            Ok(repo) => self.install_repo(repo),
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn install_repo(&mut self, repo: crate::git::Repo) {
        let root = repo.root.clone();
        let review = repo.review_branch.clone();
        let base = repo.default_branch.clone();
        self.path_input = root.display().to_string();
        self.picker = None;
        self.generation = self.generation.saturating_add(1);
        let generation = self.generation;
        let (tx, rx) = mpsc::channel();
        let index_root = root.clone();
        match std::thread::Builder::new()
            .name("reviewable-index".to_owned())
            .spawn(move || {
                let index = crate::symbols::index_repo(&index_root);
                let _ = tx.send((generation, index));
            }) {
            Ok(_) => self.index_wait = Some(IndexWait { generation, rx }),
            Err(err) => {
                self.index_wait = None;
                self.error = Some(format!("Could not start the indexer: {err}"));
            }
        }
        let (changes, three_dot, note, compare_error) =
            match crate::git::compare(&root, &base, &review) {
                Ok(compared) => (compared.files, compared.three_dot, compared.note, None),
                Err(err) => (Vec::new(), false, String::new(), Some(err.to_string())),
            };
        let first_change = changes.first().map(|file| file.path.clone());
        let same_root = self
            .session
            .as_ref()
            .is_some_and(|session| session.root == root);
        if !same_root {
            self.notes.clear();
            self.notes_open = false;
        }
        self.session = Some(Session {
            root,
            branches: repo.branches,
            default_branch: repo.default_branch,
            review_branch: review,
            base_branch: base,
            three_dot,
            compare_note: note,
            changes,
            tree: repo.tree,
            tree_truncated: repo.tree_truncated,
            index: SymbolIndex::default(),
            index_ready: false,
            center: Center::None,
            cursor: None,
            call_path: None,
            highlights: None,
            highlight_line: None,
            scroll_line: None,
            scroll_name: String::new(),
            land_name: String::new(),
        });
        self.tabs = crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank());
        self.selections = vec![None];
        self.gutter = None;
        self.occurrence = None;
        self.hunk_at = 0;
        self.draft = None;
        self.error = compare_error;
        if let Some(path) = first_change {
            self.show_diff(&path);
        }
    }

    fn set_review(&mut self, branch: String) {
        let changed = self
            .session
            .as_ref()
            .is_some_and(|session| session.review_branch != branch);
        if !changed {
            return;
        }
        if let Some(session) = &mut self.session {
            session.review_branch = branch;
        }
        self.reload_compare();
    }

    fn set_base(&mut self, branch: String) {
        let changed = self
            .session
            .as_ref()
            .is_some_and(|session| session.base_branch != branch);
        if !changed {
            return;
        }
        if let Some(session) = &mut self.session {
            session.base_branch = branch;
        }
        self.reload_compare();
    }

    fn reload_compare(&mut self) {
        let (root, base, review, previous) = {
            let Some(session) = &self.session else {
                return;
            };
            let previous = match &session.center {
                Center::Diff { path, .. } => Some(path.clone()),
                _ => None,
            };
            (
                session.root.clone(),
                session.base_branch.clone(),
                session.review_branch.clone(),
                previous,
            )
        };
        match crate::git::compare(&root, &base, &review) {
            Ok(compared) => {
                let keep = previous
                    .as_ref()
                    .filter(|path| compared.files.iter().any(|file| &file.path == *path))
                    .cloned();
                let first = compared.files.first().map(|file| file.path.clone());
                if let Some(session) = &mut self.session {
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
                }
                self.error = None;
                if previous.is_some() {
                    if let Some(path) = keep.or(first) {
                        self.show_diff(&path);
                    } else if let Some(session) = &mut self.session {
                        session.center = Center::None;
                    }
                }
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    session.changes.clear();
                }
            }
        }
    }

    fn show_diff(&mut self, path: &str) {
        self.open_diff(path, None, "", crate::git::FULL_FILE_CONTEXT);
    }

    fn show_diff_at(&mut self, path: &str, line: u32, name: &str, context: u32) {
        self.open_diff(path, Some(line), name, context);
    }

    fn open_diff(&mut self, path: &str, scroll_to: Option<u32>, name: &str, context: u32) {
        let Some(session) = &self.session else {
            return;
        };
        let root = session.root.clone();
        let base = session.base_branch.clone();
        let review = session.review_branch.clone();
        let three_dot = session.three_dot;
        let loaded = if context == crate::git::FULL_FILE_CONTEXT {
            crate::git::file_diff(&root, &base, &review, path, three_dot)
        } else {
            crate::git::file_diff_with_context(&root, &base, &review, path, three_dot, context)
        };
        match loaded {
            Ok(loaded) => {
                let raw = if scroll_to.is_some() {
                    ensure_jump_diff(&root, &review, path, &loaded.text)
                } else {
                    loaded.text
                };
                let parsed = crate::diff::parse_unified(&raw);
                self.note_split_file(path);
                if let Some(session) = &mut self.session {
                    session.center = Center::Diff {
                        path: path.to_owned(),
                        parsed,
                        fallback: loaded.used_binary,
                    };
                    session.highlight_line = scroll_to;
                    session.scroll_line = scroll_to;
                    let landed = if scroll_to.is_some() {
                        name.to_owned()
                    } else {
                        String::new()
                    };
                    session.land_name.clone_from(&landed);
                    session.scroll_name = landed;
                }
                self.jump = None;
                if scroll_to.is_none() {
                    self.jump_span = None;
                    if !self.restoring {
                        self.hunk_at = 0;
                    }
                }
                self.start_highlight();
            }
            Err(err) => {
                self.jump_span = None;
                self.error = Some(err.to_string());
            }
        }
    }

    fn note_split_file(&mut self, path: &str) {
        if self.split_path != path {
            self.split_path = path.to_owned();
            if !self.restoring {
                self.split_ratio = 0.5;
                self.divider_drag = false;
                self.split_divider = None;
                self.split_track = None;
            }
        }
    }

    fn show_file(&mut self, rel: &str, scroll_to: Option<u32>, name: &str) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        match crate::git::read_worktree_file(&root, rel) {
            Ok(loaded) => {
                self.note_split_file(rel);
                if let Some(session) = &mut self.session {
                    session.center = Center::File {
                        path: rel.to_owned(),
                        lines: loaded.lines,
                        truncated: loaded.truncated,
                    };
                    session.highlight_line = scroll_to;
                    session.scroll_line = scroll_to;
                    let landed = if scroll_to.is_some() {
                        name.to_owned()
                    } else {
                        String::new()
                    };
                    session.land_name.clone_from(&landed);
                    session.scroll_name = landed;
                }
                self.jump = None;
                if scroll_to.is_none() {
                    self.jump_span = None;
                }
                self.error = None;
                self.start_highlight();
            }
            Err(err) => {
                self.jump_span = None;
                self.error = Some(err.to_string());
            }
        }
    }

    fn cursor_from(&self, name: &str, file: &str, line: Option<u32>) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, file, false);
        };
        if !session.index_ready {
            return empty_cursor(name, file, true);
        }
        let resolved = session.index.resolve_at(name, file, line);
        let best = resolved.as_ref().map(|item| item.best.clone());
        let alternatives = resolved
            .map(|item| item.alternatives.into_iter().cloned().collect())
            .unwrap_or_default();
        let enclosing = line.and_then(|line| session.index.enclosing_function(file, line).cloned());
        CursorInfo {
            query: name.to_owned(),
            best,
            alternatives,
            enclosing,
            from_file: file.to_owned(),
            pending_index: false,
        }
    }

    fn capture(&self) -> crate::shell::ViewSnapshot {
        let Some(session) = &self.session else {
            return self.tabs.active().view.clone();
        };
        let (path, kind) = match &session.center {
            Center::None => (String::new(), crate::shell::ViewKind::None),
            Center::Diff { path, .. } => (path.clone(), crate::shell::ViewKind::Diff),
            Center::File { path, .. } => (path.clone(), crate::shell::ViewKind::File),
        };
        crate::shell::ViewSnapshot {
            path,
            kind,
            line: session.highlight_line.unwrap_or(0),
            name: session.land_name.clone(),
            review: session.review_branch.clone(),
            base: session.base_branch.clone(),
            split: self.diff_mode == DiffMode::Split,
            split_ratio: self.split_ratio,
            hunk_at: self.hunk_at,
        }
    }

    fn sync_tab(&mut self) {
        if self.restoring {
            return;
        }
        let view = self.capture();
        let index = self.tabs.active_index();
        self.tabs.active_mut().view = view;
        if let Some(slot) = self.selections.get_mut(index) {
            *slot = self.code.selection;
        }
    }

    fn jumped_view(
        &self,
        path: &str,
        line: u32,
        name: &str,
        from_diff: bool,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.capture();
        if view.path != path {
            view.split_ratio = 0.5;
        }
        view.path = path.to_owned();
        view.kind = if from_diff {
            crate::shell::ViewKind::Diff
        } else {
            crate::shell::ViewKind::File
        };
        view.line = line;
        view.name = name.to_owned();
        view.hunk_at = 0;
        view
    }

    fn navigate(&mut self, dest: crate::shell::ViewSnapshot, new_tab: bool) {
        self.sync_tab();
        if new_tab {
            self.tabs.open_new(dest.clone());
            self.selections.push(None);
            self.restore(&dest, None, true);
        } else {
            self.tabs.record_jump(dest.clone());
            self.restore(&dest, None, true);
        }
    }

    fn restore(
        &mut self,
        view: &crate::shell::ViewSnapshot,
        selection: Option<CodeSelection>,
        force_scroll: bool,
    ) {
        self.restoring = true;
        self.diff_mode = if view.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        self.split_ratio = view.split_ratio;
        self.split_path = view.path.clone();
        self.hunk_at = view.hunk_at;
        self.jump_span = None;
        if self.session.is_some() {
            self.assign_branches(&view.base, &view.review);
            let scroll = (force_scroll && view.line > 0).then_some(view.line);
            match view.kind {
                crate::shell::ViewKind::None => {
                    if let Some(session) = &mut self.session {
                        session.center = Center::None;
                        session.highlight_line = None;
                        session.scroll_line = None;
                        session.land_name.clear();
                    }
                }
                crate::shell::ViewKind::Diff => {
                    if let Some(line) = scroll {
                        match jump_load(true, &view.path, line, &view.name) {
                            JumpLoad::Diff {
                                path,
                                line,
                                name,
                                context,
                            } => self.show_diff_at(&path, line, &name, context),
                            JumpLoad::File { path, line, name } => {
                                self.show_file(&path, Some(line), &name);
                            }
                        }
                    } else {
                        self.show_diff(&view.path);
                        if view.line > 0
                            && let Some(session) = &mut self.session
                        {
                            session.highlight_line = Some(view.line);
                            session.land_name.clone_from(&view.name);
                        }
                    }
                }
                crate::shell::ViewKind::File => {
                    self.show_file(&view.path, scroll, &view.name);
                    if scroll.is_none()
                        && view.line > 0
                        && let Some(session) = &mut self.session
                    {
                        session.highlight_line = Some(view.line);
                        session.land_name.clone_from(&view.name);
                    }
                }
            }
        }
        self.code.selection = selection;
        self.code.focused = selection.is_some();
        if let Some(session) = &self.session {
            self.code.view_key = view_key(session, self.diff_mode);
        }
        self.restoring = false;
    }

    fn assign_branches(&mut self, base: &str, review: &str) {
        let same = self
            .session
            .as_ref()
            .is_some_and(|session| session.base_branch == base && session.review_branch == review);
        if same {
            return;
        }
        if let Some(session) = &mut self.session {
            session.base_branch = base.to_owned();
            session.review_branch = review.to_owned();
        }
        let (root, base, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (
                session.root.clone(),
                session.base_branch.clone(),
                session.review_branch.clone(),
            )
        };
        match crate::git::compare(&root, &base, &review) {
            Ok(compared) => {
                if let Some(session) = &mut self.session {
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
                }
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err.to_string());
                if let Some(session) = &mut self.session {
                    session.changes.clear();
                }
            }
        }
    }

    fn go_back_tab(&mut self) {
        self.sync_tab();
        let Some(previous) = self.tabs.go_back() else {
            return;
        };
        self.restore(&previous, None, true);
    }

    fn go_forward_tab(&mut self) {
        self.sync_tab();
        let Some(next) = self.tabs.go_forward() else {
            return;
        };
        self.restore(&next, None, true);
    }

    fn select_tab(&mut self, index: usize) {
        if index == self.tabs.active_index() {
            return;
        }
        self.sync_tab();
        let Some(view) = self.tabs.select(index) else {
            return;
        };
        let selection = self.selections.get(index).cloned().flatten();
        self.restore(&view, selection, false);
    }

    fn close_tab(&mut self, index: usize) {
        self.sync_tab();
        let current_id = self.tabs.active().id;
        let Some(view) = self.tabs.close(index) else {
            return;
        };
        self.selections.remove(index);
        if self.tabs.active().id == current_id {
            return;
        }
        let selection = self
            .selections
            .get(self.tabs.active_index())
            .cloned()
            .flatten();
        self.restore(&view, selection, false);
    }

    fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenPath => self.open_input(),
            Cmd::Browse => {
                self.picker = Some(browse_start(&self.path_input));
            }
            Cmd::Refresh => {
                if self.session.is_some() {
                    self.open_input();
                }
            }
            Cmd::Review(branch) => self.set_review(branch),
            Cmd::Base(branch) => self.set_base(branch),
            Cmd::Change { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", true);
                self.navigate(dest, new_tab);
            }
            Cmd::File { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", false);
                self.navigate(dest, new_tab);
            }
            Cmd::Focus { name, file, line } => {
                let info = self.cursor_from(&name, &file, line);
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
            }
            Cmd::Goto {
                name,
                file,
                line,
                from_diff,
                new_tab,
            } => {
                self.jump_span = None;
                let info = self.cursor_from(&name, &file, line);
                let found = info
                    .best
                    .as_ref()
                    .map(|symbol| (symbol.path.clone(), symbol.start_line, symbol.name.clone()));
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
                if let Some((path, line, landed)) = found {
                    let dest = self.jumped_view(&path, line, &landed, from_diff);
                    self.navigate(dest, new_tab);
                }
            }
            Cmd::CallPath(name) => self.store_call_path(&name),
            Cmd::OpenSymbol { path, line, name } => {
                self.jump_span = None;
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                let dest = self.jumped_view(&path, line, &name, from_diff);
                self.navigate(dest, false);
                let info = self.cursor_from(&name, &path, Some(line));
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
            }
            Cmd::CycleEdge { from, to } => self.cycle_edge(&from, &to),
            Cmd::PickerUp => {
                if let Some(path) = &mut self.picker {
                    path.pop();
                }
            }
            Cmd::PickerEnter(path) => self.picker = Some(path),
            Cmd::PickerChoose => {
                if let Some(path) = self.picker.clone() {
                    self.path_input = path.display().to_string();
                    self.open_input();
                }
            }
            Cmd::Back => self.go_back_tab(),
            Cmd::Forward => self.go_forward_tab(),
            Cmd::SelectTab(index) => self.select_tab(index),
            Cmd::CloseTab(index) => self.close_tab(index),
            Cmd::RevealLine(line) => {
                self.hunk_at = line;
                self.jump_span = None;
                if let Some(session) = &mut self.session {
                    session.highlight_line = Some(line);
                    session.scroll_line = Some(line);
                    session.scroll_name.clear();
                    session.land_name.clear();
                }
            }
            Cmd::FileNote => {
                if let Some(path) = self.session.as_ref().and_then(selected_path) {
                    self.draft = Some(crate::shell::NoteDraft::on_file(path));
                }
            }
            Cmd::ToggleNotes => self.notes_open = !self.notes_open,
        }
    }

    fn cycle_edge(&mut self, from: &str, to: &str) {
        let sites = self
            .session
            .as_ref()
            .filter(|session| session.index_ready)
            .map(|session| crate::symbols::sites_for_edge(&session.index, from, to))
            .unwrap_or_default();
        let Some(site) = advance_edge(&mut self.edge_cursor, from, to, &sites) else {
            return;
        };
        let site = site.clone();
        let from_diff = self
            .session
            .as_ref()
            .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
        let span = (site.start_col, site.end_col);
        let dest = self.jumped_view(&site.path, site.line, &site.callee, from_diff);
        self.navigate(dest, false);
        self.jump_span = Some(span);
    }

    fn store_call_path(&mut self, name: &str) {
        let outcome = self.session.as_ref().map(|session| {
            if session.index_ready {
                Ok(session.index.textual_call_path(name))
            } else {
                Err("The index is still running.".to_owned())
            }
        });
        match outcome {
            Some(Ok(path)) => {
                if let Some(session) = &mut self.session {
                    session.call_path = Some(path);
                }
                self.explain_open = true;
                self.error = None;
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Reviewable").strong());
            let edit = egui::TextEdit::singleline(&mut self.path_input)
                .desired_width(280.0)
                .hint_text("Path to a Git working tree");
            let response = ui.add(edit);
            self.path_edit_id = Some(response.id);
            if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                cmds.push(Cmd::OpenPath);
            }
            if ui.button("Open").clicked() {
                cmds.push(Cmd::OpenPath);
            }
            if ui.button("Browse").clicked() {
                cmds.push(Cmd::Browse);
            }
            if self.session.is_some() && ui.button("Refresh").clicked() {
                cmds.push(Cmd::Refresh);
            }
            if let Some(session) = &self.session {
                let mut review = session.review_branch.clone();
                let mut base = session.base_branch.clone();
                ui.label("Review");
                egui::ComboBox::from_id_salt("review-branch")
                    .selected_text(review.as_str())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for branch in &session.branches {
                            ui.selectable_value(&mut review, branch.clone(), branch);
                        }
                    });
                ui.label("Base")
                    .on_hover_text(format!("Repository default is {}", session.default_branch));
                egui::ComboBox::from_id_salt("base-branch")
                    .selected_text(base.as_str())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for branch in &session.branches {
                            ui.selectable_value(&mut base, branch.clone(), branch);
                        }
                    });
                if review != session.review_branch {
                    cmds.push(Cmd::Review(review));
                }
                if base != session.base_branch {
                    cmds.push(Cmd::Base(base));
                }
            }
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(error) = &self.error {
                ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(255, 170, 170)));
            } else if let Some(session) = &self.session {
                ui.label(&session.compare_note);
                if session.tree_truncated {
                    ui.label("File tree truncated.");
                }
            } else {
                ui.label("No repository open.");
            }
        });
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let changes_label = self
            .session
            .as_ref()
            .map(|session| format!("Changes ({})", session.changes.len()))
            .unwrap_or_else(|| "Changes".to_owned());
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.side_tab, SideTab::Changes, changes_label);
            ui.selectable_value(&mut self.side_tab, SideTab::Files, "Files");
        });
        let tab = self.side_tab;
        egui::ScrollArea::both()
            .id_salt("sidebar")
            .auto_shrink([false, false])
            .show(ui, |ui| match tab {
                SideTab::Changes => self.show_changes(ui, cmds),
                SideTab::Files => self.show_files(ui, cmds),
            });
    }

    fn show_changes(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let Some(session) = &self.session else {
            ui.label("Open a repository to list changed files.");
            return;
        };
        ui.label(
            egui::RichText::new(format!(
                "{} vs {}",
                session.review_branch, session.base_branch
            ))
            .small()
            .weak(),
        );
        if session.changes.is_empty() {
            ui.label("No changed files.");
            return;
        }
        let selected = selected_path(session);
        for file in &session.changes {
            let on = selected == Some(file.path.as_str());
            let label = change_label(file);
            let job = change_job(ui, &label, file.stat);
            if ui.selectable_label(on, job).clicked() {
                cmds.push(Cmd::Change {
                    path: file.path.clone(),
                    new_tab: file_click_opens_new_tab(ctrl_or_cmd(ui)),
                });
            }
        }
    }

    fn show_files(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let Some(session) = &self.session else {
            ui.label("Open a repository to browse files.");
            return;
        };
        ui.label(egui::RichText::new("Working tree").small().weak());
        let selected = selected_path(session);
        show_tree(ui, &session.tree, 0, selected, cmds);
    }

    fn explain(
        &mut self,
        ui: &mut egui::Ui,
        cmds: &mut Vec<Cmd>,
        editor_symbol: Option<&str>,
    ) -> Option<String> {
        let show_path = self
            .session
            .as_ref()
            .is_some_and(|session| session.call_path.is_some());
        let mut node_hover = None;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Explain").strong());
            if self.explain_expanded {
                if icon_button(ui, "corners-in", "Restore the three columns").clicked() {
                    self.explain_expanded = false;
                }
            } else if icon_button(ui, "corners-out", "Cover the window with Explain").clicked() {
                self.explain_expanded = true;
            }
            if ui.button("Hide").clicked() {
                self.explain_open = false;
                self.explain_expanded = false;
            }
        });
        ui.label("Local structure from Tree-sitter. Not an LLM.");
        if show_path {
            // The diagram is outside the symbol scroll, so a long file cannot push it off screen.
            if let Some(session) = &self.session
                && let Some(path) = &session.call_path
            {
                node_hover = show_call_path(ui, path, &session.index, cmds, editor_symbol);
                match &session.cursor {
                    Some(cursor) => show_cursor_line(ui, cursor),
                    None => {
                        ui.label(egui::RichText::new("Under cursor").small().weak());
                    }
                }
            }
        }
        if show_path {
            ui.separator();
        }
        egui::ScrollArea::vertical()
            .id_salt("explain-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(session) = &self.session else {
                    ui.label("Open a repository to see structure.");
                    return;
                };
                if !show_path {
                    if session.index_ready {
                        let mut status = format!(
                            "Indexed {} files, {} symbols.",
                            session.index.files_indexed,
                            session.index.symbols.len()
                        );
                        if session.index.truncated {
                            status
                                .push_str(" Scan stopped early so a large tree stays responsive.");
                        }
                        if session.index.files_skipped > 0 {
                            status.push_str(&format!(
                                " Skipped {} files.",
                                session.index.files_skipped
                            ));
                        }
                        ui.label(status);
                    } else {
                        ui.label("Indexing the working tree…");
                    }
                    ui.separator();
                }
                for title in explain_section_titles(show_path) {
                    ui.label(egui::RichText::new(*title).strong());
                    if *title == "Under cursor" {
                        match &session.cursor {
                            None => {
                                ui.label(
                                    "Hover an identifier. Hold Ctrl or Cmd to underline the symbol under the pointer, then click to jump.",
                                );
                            }
                            Some(cursor) if cursor.pending_index => {
                                ui.label("Indexing the working tree…");
                            }
                            Some(cursor) => show_cursor(ui, cursor, cmds),
                        }
                    }
                }
            });
        node_hover
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.tabs.can_back(), egui::Button::new("←"))
                .on_hover_text("Back in this tab")
                .clicked()
            {
                cmds.push(Cmd::Back);
            }
            if ui
                .add_enabled(self.tabs.can_forward(), egui::Button::new("→"))
                .on_hover_text("Forward in this tab")
                .clicked()
            {
                cmds.push(Cmd::Forward);
            }
            let active = self.tabs.active_index();
            let count = self.tabs.len();
            let labels: Vec<String> = self
                .tabs
                .tabs()
                .iter()
                .map(|tab| crate::shell::tab_label(&tab.view))
                .collect();
            for (index, label) in labels.into_iter().enumerate() {
                ui.push_id(index, |ui| {
                    if ui.selectable_label(index == active, label).clicked() {
                        cmds.push(Cmd::SelectTab(index));
                    }
                    if count > 1 && ui.small_button("×").on_hover_text("Close tab").clicked() {
                        cmds.push(Cmd::CloseTab(index));
                    }
                });
            }
        });
    }

    fn notes_window(&mut self, ctx: &egui::Context) {
        let mut save = false;
        let mut cancel = false;
        let mut edit_id = None;
        if let Some(draft) = &mut self.draft {
            let place = if draft.file_level {
                "whole file".to_owned()
            } else if draft.start_line == draft.end_line {
                format!("line {}", draft.start_line)
            } else {
                format!("lines {}-{}", draft.start_line, draft.end_line)
            };
            egui::Window::new("Comment on this machine")
                .collapsible(false)
                .resizable(true)
                .default_width(380.0)
                .show(ctx, |ui| {
                    ui.label(format!("{} · {place}", draft.path));
                    ui.checkbox(&mut draft.question, "Question")
                        .on_hover_text("Stored on this machine. Not sent to a language model.");
                    let edit = ui.add(
                        egui::TextEdit::multiline(&mut draft.body)
                            .desired_width(340.0)
                            .desired_rows(4)
                            .hint_text("Stays on this machine"),
                    );
                    edit_id = Some(edit.id);
                    ui.label("This note is not uploaded.");
                    if ui.button("Save on this machine").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
        }
        self.note_edit_id = edit_id;
        if save {
            if let Some(draft) = self.draft.take() {
                crate::shell::store_range_note(
                    &mut self.notes,
                    &draft.path,
                    draft.start_line,
                    draft.end_line,
                    &draft.body,
                    draft.question,
                    draft.file_level,
                );
                self.notes_open = true;
            }
        } else if cancel {
            self.draft = None;
        }
        if !self.notes_open {
            return;
        }
        let mut open = true;
        let mut submitted = Vec::new();
        egui::Window::new("Notes on this machine")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label("Nothing in this list is uploaded.");
                if self.notes.is_empty() {
                    ui.label("No notes yet.");
                    return;
                }
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (index, note) in self.notes.iter().enumerate() {
                            ui.separator();
                            let place = if note.file_level {
                                format!("{} · whole file", note.path)
                            } else if note.start_line == note.end_line {
                                format!("{} · line {}", note.path, note.start_line)
                            } else {
                                format!(
                                    "{} · lines {}-{}",
                                    note.path, note.start_line, note.end_line
                                )
                            };
                            ui.label(place);
                            if note.question {
                                ui.label("Question");
                            }
                            if !note.body.is_empty() {
                                ui.label(&note.body);
                            }
                            ui.push_id(index, |ui| {
                                if note.submitted {
                                    ui.label("Submitted on this machine");
                                } else if ui.button("Mark submitted on this machine").clicked() {
                                    submitted.push(index);
                                }
                            });
                        }
                    });
            });
        for index in submitted {
            if let Some(note) = self.notes.get_mut(index) {
                crate::shell::mark_submitted_on_this_machine(note);
            }
        }
        if !open {
            self.notes_open = false;
        }
    }

    fn picker_window(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        let Some(current) = self.picker.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new("Open folder")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(current.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        cmds.push(Cmd::PickerUp);
                    }
                    if ui.button("Open this folder").clicked() {
                        cmds.push(Cmd::PickerChoose);
                    }
                });
                ui.separator();
                match child_dirs(&current) {
                    Ok(dirs) => {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for dir in dirs {
                                    let name = dir
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| dir.display().to_string());
                                    if ui.button(name).clicked() {
                                        cmds.push(Cmd::PickerEnter(dir));
                                    }
                                }
                            });
                    }
                    Err(err) => {
                        ui.label(err);
                    }
                }
            });
        if !open {
            self.picker = None;
        }
    }

    fn begin_frame_selection(&mut self, ctx: &egui::Context) {
        let key = match &self.session {
            Some(session) => view_key(session, self.diff_mode),
            None => "none".to_owned(),
        };
        if self.code.view_key != key {
            self.code.view_key = key;
            self.code.selection = None;
            self.code.geoms.clear();
            self.code.focused = false;
        }
        self.code.pressed_inside = false;
        let input = pointer_frame(ctx);
        // The bar sits on top of a code row. That press is the toolbar button, not a drag.
        self.code.suppress_press = pointer_over_toolbar(&self.hover, input.pos);
        if let Some(pos) = input.pos {
            let near_left =
                self.left_handle_x.is_finite() && (pos.x - self.left_handle_x).abs() <= 4.0;
            let near_explain = self
                .explain_handle_x
                .is_some_and(|handle| (pos.x - handle).abs() <= 4.0);
            let on_divider = self
                .split_divider
                .is_some_and(|divider| divider.contains(pos));
            if near_left || near_explain || on_divider {
                self.code.suppress_press = true;
            }
            if input.pressed && on_divider {
                self.divider_drag = true;
            }
        }
        if self.divider_drag {
            self.code.suppress_press = true;
            if let Some(pos) = input.pos
                && let Some(track) = self.split_track
            {
                self.split_ratio = dragged_split_ratio(track.left(), track.width(), pos.x);
            }
        }
        if !input.down {
            self.divider_drag = false;
        }
        if self.jump.is_some()
            && input.pressed
            && let Some(jump) = &mut self.jump
        {
            jump.place_caret = false;
        }
        let plain_gutter = input.pressed
            && !input.double
            && !input.jump
            && !input.alt
            && !self.code.suppress_press;
        if plain_gutter
            && let Some(pos) = input.pos
            && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
        {
            self.gutter = Some(GutterDrag {
                anchor: line,
                head: line,
                side,
            });
            self.code.suppress_press = true;
        }
        if let Some(pos) = input.pos
            && let Some(drag) = &mut self.gutter
            && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
            && side == drag.side
        {
            drag.head = line;
        }
        if !input.down
            && let Some(drag) = self.gutter.take()
            && let Some(path) = self.session.as_ref().and_then(selected_path)
        {
            self.draft = Some(crate::shell::NoteDraft::from_lines(
                path,
                drag.anchor,
                drag.head,
            ));
        }
        if input.pressed && !input.jump && !input.alt && !input.double && !self.code.suppress_press
        {
            if let Some(pos) = input.pos
                && let Some(hit) = loc_at(&self.code.geoms, pos)
            {
                apply_press(&mut self.code.selection, hit, input.shift);
                self.code.focused = true;
                self.code.pressed_inside = true;
                ctx.memory_mut(|mem| mem.stop_text_input());
            }
        } else if let Some(pos) = input.pos
            && (input.down || input.released)
            && self
                .code
                .selection
                .as_ref()
                .is_some_and(|selection| selection.dragging)
        {
            let side = self.code.selection.map(|selection| selection.side);
            if let Some(side) = side
                && let Some(loc) = loc_on_side(&self.code.geoms, pos, side)
                && let Some(selection) = &mut self.code.selection
            {
                selection.head = loc;
            }
        }
        // A missed release must not leave the toolbar hidden.
        if !input.down
            && let Some(selection) = &mut self.code.selection
        {
            selection.dragging = false;
        }
    }

    fn finish_frame_selection(&mut self, ctx: &egui::Context) {
        let input = pointer_frame(ctx);
        if input.pressed && !input.jump && !self.code.pressed_inside {
            self.code.focused = false;
        }
        if self.code.pressed_inside {
            ctx.memory_mut(|mem| mem.stop_text_input());
        }
    }

    fn settle_jump(&mut self, ctx: &egui::Context) {
        let Some(jump) = &self.jump else {
            return;
        };
        let now = ctx.input(|input| input.time);
        if now < jump.started + f64::from(jump.duration) {
            ctx.request_repaint();
            return;
        }
        let jump = self.jump.take().expect("jump");
        if !jump.place_caret {
            return;
        }
        if self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging)
        {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if view_key(session, self.diff_mode) != jump.view_key {
            return;
        }
        let mode = self.diff_mode;
        let placed = match &session.center {
            Center::File { lines, .. } => {
                let row = jump.line.saturating_sub(1) as usize;
                lines.get(row).map(|text| match jump.span {
                    Some((start, end)) => span_selection(text, start, end, row, 0),
                    None => caret_on(text, &jump.name, row, 0),
                })
            }
            Center::Diff { parsed, .. } => {
                let row = jump.line.saturating_sub(1) as usize;
                Some(jump_caret(parsed, mode, row, &jump.name, jump.span))
            }
            Center::None => None,
        };
        let Some(selection) = placed else {
            return;
        };
        self.code.selection = Some(selection);
        self.code.focused = true;
    }

    fn copy_selection(&mut self, ctx: &egui::Context) {
        let from_menu = self.code.copy_menu;
        self.code.copy_menu = false;
        // eframe turns Ctrl+C and Cmd+C into Event::Copy before a Key event exists.
        // The path field keeps that event when it is focused. A code selection copies
        // otherwise, including when some other widget still holds focus.
        let copy_keys = ctx.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Copy))
        });
        let path_focused = self
            .path_edit_id
            .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)));
        if !from_menu && (!copy_keys || path_focused) {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let Some(selection) = self.code.selection else {
            return;
        };
        let text = selected_text(session, self.diff_mode, selection);
        if text.is_empty() {
            return;
        }
        ctx.copy_text(text);
    }

    fn toolbar(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) -> Option<egui::Rect> {
        let hover = self.hover.clone()?;
        let screen = ctx.viewport_rect();
        let above = hover.token.top() > screen.top() + 52.0;
        let (pos, pivot) = if above {
            (
                hover.token.left_top() + egui::vec2(0.0, -2.0),
                egui::Align2::LEFT_BOTTOM,
            )
        } else {
            (
                hover.token.left_bottom() + egui::vec2(0.0, 2.0),
                egui::Align2::LEFT_TOP,
            )
        };
        let shown = egui::Area::new(egui::Id::unique("ident-toolbar"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .pivot(pivot)
            .movable(false)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button("Call path to here")
                            .on_hover_text("Textual name match, not typechecked")
                            .clicked()
                        {
                            cmds.push(Cmd::CallPath(hover.name));
                        }
                        ui.add_enabled(false, egui::Button::new("Explain"))
                            .on_disabled_hover_text("Not in this prototype");
                        ui.add_enabled(false, egui::Button::new("References"))
                            .on_disabled_hover_text("Not in this prototype");
                    });
                });
            });
        Some(shown.response.rect)
    }
}

impl eframe::App for ReviewApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.styled {
            ui.ctx().set_visuals(egui::Visuals::dark());
            install_icon_fonts(ui.ctx());
            self.styled = true;
        }
        let mode_now = self.diff_mode;
        let jump_request = self.session.as_mut().and_then(|session| {
            let line = session.scroll_line.take()?;
            let name = std::mem::take(&mut session.scroll_name);
            let row = match &session.center {
                Center::Diff { parsed, .. } => {
                    diff_row_for_line(parsed, line, mode_now).unwrap_or(1)
                }
                _ => line,
            };
            Some((row, name))
        });
        let jump_key = self
            .session
            .as_ref()
            .map(|session| view_key(session, self.diff_mode));
        self.begin_frame_selection(ui.ctx());
        if let Some((line, name)) = jump_request.clone() {
            let now = ui.ctx().input(|input| input.time);
            self.jump = Some(JumpMotion {
                view_key: jump_key.unwrap_or_default(),
                line,
                name,
                started: now,
                duration: JUMP_SECS,
                place_caret: true,
                span: self.jump_span.take(),
            });
        }
        self.settle_jump(ui.ctx());
        let scroll_line = jump_request.map(|(line, _)| line);
        let now = ui.ctx().input(|input| input.time);
        let pulse = jump_pulse(self.jump.as_ref(), now);
        let mut cmds = Vec::new();
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &mut cmds));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        let area = ui.available_rect_before_wrap();
        let widths = column_widths(
            area.width(),
            self.sidebar_width,
            self.explain_width,
            self.explain_expanded,
            self.explain_open,
        );
        let rects = column_rects(area, widths);
        self.left_handle_x = rects.left.right();
        self.explain_handle_x = if self.explain_open && !self.explain_expanded {
            Some(rects.right.left())
        } else {
            None
        };
        column_ui(ui, rects.left, "col-files", |ui| {
            self.sidebar(ui, &mut cmds);
        });
        let mut mode = self.diff_mode;
        let mut hit = None;
        let mut divider = None;
        let mut track = None;
        let ratio = self.split_ratio;
        let occurrence = self.occurrence.clone();
        let gutter_span = self.gutter.as_ref().map(|drag| {
            let (start, end) = crate::shell::ordered_lines(drag.anchor, drag.head);
            (drag.side, start, end)
        });
        let tab_id = self.tabs.active().id;
        let hunk_at = self.hunk_at;
        let note_count = self.notes.len();
        let mut editor_symbol = None;
        column_ui(ui, rects.center, "col-center", |ui| {
            self.tab_bar(ui, &mut cmds);
            hit = paint_center(
                ui,
                CenterPaint {
                    session: self.session.as_ref(),
                    mode: &mut mode,
                    scroll_line,
                    pulse,
                    code: &mut self.code,
                    split_ratio: ratio,
                    divider: &mut divider,
                    track: &mut track,
                    cmds: &mut cmds,
                    tab_id,
                    occurrence: occurrence.as_deref(),
                    gutter_span,
                    hunk_at,
                    note_count,
                },
            );
            editor_symbol = hit.as_ref().map(|hit| hit.name.clone());
        });
        let mut node_hover = None;
        column_ui(ui, rects.right, "col-explain", |ui| {
            if self.explain_open {
                node_hover = self.explain(ui, &mut cmds, editor_symbol.as_deref());
            } else if ui.button("›").on_hover_text("Show explain").clicked() {
                self.explain_open = true;
            }
        });
        self.occurrence = node_hover
            .as_deref()
            .map(crate::shell::symbol_name_from_node)
            .map(str::to_owned);
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        if !self.explain_expanded {
            ui.painter()
                .vline(rects.left.right(), area.y_range(), stroke);
            ui.painter()
                .vline(rects.right.left(), area.y_range(), stroke);
        }
        if !self.explain_expanded
            && let Some(x) = column_drag(ui, "handle-left", handle_rect(rects.left.right(), area))
        {
            self.sidebar_width = (x - area.left()).clamp(LEFT_MIN, LEFT_MAX);
        }
        if self.explain_open
            && !self.explain_expanded
            && let Some(x) =
                column_drag(ui, "handle-explain", handle_rect(rects.right.left(), area))
        {
            let max_explain = (area.width() - LEFT_MIN - CENTER_MIN).max(EXPLAIN_MIN);
            self.explain_width = clamp_width(area.right() - x, EXPLAIN_MIN, max_explain);
        }
        ui.advance_cursor_after_rect(area);
        self.diff_mode = mode;
        if mode == DiffMode::Split {
            self.split_divider = divider;
            self.split_track = track;
        } else {
            self.split_divider = None;
            self.split_track = None;
        }
        self.finish_frame_selection(ui.ctx());
        let dragging = self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging);
        let mut anchored = false;
        if dragging {
            self.hover = None;
        } else if let Some(hit) = hit {
            if hit.jump || hit.new_tab {
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                cmds.push(Cmd::Goto {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                    from_diff,
                    new_tab: hit.new_tab,
                });
            } else {
                cmds.push(Cmd::Focus {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                });
            }
            let toolbar_ok = self.session.as_ref().is_some_and(|session| {
                session.index_ready && session.index.toolbar_target(&hit.name, &hit.file, hit.line)
            });
            if toolbar_ok {
                anchored = true;
                let bar = self
                    .hover
                    .as_ref()
                    .filter(|hover| hover.name == hit.name)
                    .and_then(|hover| hover.bar);
                self.hover = Some(Hover {
                    name: hit.name,
                    token: hit.token,
                    bar,
                });
            } else {
                self.hover = None;
            }
        }
        if !dragging {
            let toolbar = self.toolbar(ui.ctx(), &mut cmds);
            if let Some(hover) = &mut self.hover {
                hover.bar = toolbar;
            }
            let in_region = self.hover.as_ref().is_some_and(|hover| {
                toolbar
                    .is_some_and(|rect| pointer_inside(ui.ctx(), hover_region(hover.token, rect)))
            });
            if !anchored && !in_region {
                self.hover = None;
            }
        }
        self.picker_window(ui.ctx(), &mut cmds);
        self.notes_window(ui.ctx());
        if let Some(pick) = self.code.menu_pick.take() {
            match pick {
                MenuPick::CallPath(name) => cmds.push(Cmd::CallPath(name)),
                MenuPick::Open {
                    name,
                    file,
                    line,
                    new_tab,
                } => {
                    let from_diff = self
                        .session
                        .as_ref()
                        .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                    cmds.push(Cmd::Goto {
                        name,
                        file,
                        line,
                        from_diff,
                        new_tab,
                    });
                }
            }
        }
        let typing = ui.ctx().memory(|mem| {
            self.path_edit_id.is_some_and(|id| mem.has_focus(id))
                || self.note_edit_id.is_some_and(|id| mem.has_focus(id))
        });
        let (mouse_back, mouse_forward, alt_left, alt_right) = ui.ctx().input(|input| {
            (
                input.pointer.button_pressed(egui::PointerButton::Extra1),
                input.pointer.button_pressed(egui::PointerButton::Extra2),
                input.modifiers.alt && input.key_pressed(egui::Key::ArrowLeft),
                input.modifiers.alt && input.key_pressed(egui::Key::ArrowRight),
            )
        });
        if mouse_back || (alt_left && !typing) {
            cmds.push(Cmd::Back);
        }
        if mouse_forward || (alt_right && !typing) {
            cmds.push(Cmd::Forward);
        }
        if let Some(hover) = &self.hover
            && toolbar_underline_name(Some(&hover.name), true).is_some()
        {
            let segment = anchored_underline(hover.token);
            ui.painter().line_segment(
                segment,
                egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
            );
        }
        self.copy_selection(ui.ctx());
        if dragging
            || self.jump.is_some()
            || self.highlight_wait.is_some()
            || self.index_wait.is_some()
        {
            ui.ctx().request_repaint();
        }
        for cmd in cmds {
            self.apply(cmd);
        }
        self.sync_tab();
    }
}

struct CenterPaint<'a> {
    session: Option<&'a Session>,
    mode: &'a mut DiffMode,
    scroll_line: Option<u32>,
    pulse: f32,
    code: &'a mut CodeState,
    split_ratio: f32,
    divider: &'a mut Option<egui::Rect>,
    track: &'a mut Option<egui::Rect>,
    cmds: &'a mut Vec<Cmd>,
    tab_id: u64,
    occurrence: Option<&'a str>,
    gutter_span: Option<(u8, u32, u32)>,
    hunk_at: u32,
    note_count: usize,
}

fn paint_center(ui: &mut egui::Ui, view: CenterPaint<'_>) -> Option<IdentHit> {
    let CenterPaint {
        session,
        mode,
        scroll_line,
        pulse,
        code,
        split_ratio,
        divider,
        track,
        cmds,
        tab_id,
        occurrence,
        gutter_span,
        hunk_at,
        note_count,
    } = view;
    let Some(session) = session else {
        code.geoms.clear();
        empty_state(ui);
        return None;
    };
    code.geoms.clear();
    let mode = &mut *mode;
    ui.horizontal_wrapped(|ui| match &session.center {
        Center::Diff { path, fallback, .. } => {
            ui.monospace(path);
            ui.label("diff");
            if *fallback {
                ui.label("gitoxide could not read this diff, so the git binary loaded it.");
            }
            ui.selectable_value(mode, DiffMode::Unified, "Unified");
            ui.selectable_value(mode, DiffMode::Split, "Split");
            if ui.button("Note on this file").clicked() {
                cmds.push(Cmd::FileNote);
            }
        }
        Center::File {
            path, truncated, ..
        } => {
            ui.monospace(path);
            ui.label("working tree, read only");
            if *truncated {
                ui.label("first 1 MB");
            }
            if ui.button("Note on this file").clicked() {
                cmds.push(Cmd::FileNote);
            }
        }
        Center::None => {
            ui.label("No file selected");
        }
    });
    if ui
        .button(format!("Notes ({note_count})"))
        .on_hover_text("Notes stored on this machine")
        .clicked()
    {
        cmds.push(Cmd::ToggleNotes);
    }
    let drawn = view_key(session, *mode);
    if code.view_key != drawn {
        code.view_key = drawn;
        code.selection = None;
        code.focused = false;
    }
    match &session.center {
        Center::None => {
            ui.label("Pick a changed file, or open one from the file list.");
            None
        }
        Center::Diff { path, parsed, .. } => {
            if let Some(message) = crate::diff::empty_diff_message(parsed) {
                ui.label(message);
                return None;
            }
            if let Some(note) = &parsed.note {
                ui.label(note);
            }
            let split = *mode == DiffMode::Split;
            if split {
                ui.label("Base on the left. Change on the right.");
            }
            hunk_bar(ui, &parsed.lines, hunk_at, cmds);
            let mut env = PaintEnv {
                code,
                pointer: pointer_frame(ui.ctx()),
                line: session.highlight_line,
                index: session.index_ready.then_some(&session.index),
                pulse,
                scroll_line,
                split_ratio,
                divider,
                track,
                tab_id,
                occurrence,
                gutter_span,
            };
            show_diff(
                ui,
                path,
                parsed,
                split,
                side(&session.highlights, path, true),
                side(&session.highlights, path, false),
                &mut env,
            )
        }
        Center::File { path, lines, .. } => {
            let mut ignored_divider = None;
            let mut ignored_track = None;
            let mut env = PaintEnv {
                code,
                pointer: pointer_frame(ui.ctx()),
                line: session.highlight_line,
                index: session.index_ready.then_some(&session.index),
                pulse,
                scroll_line,
                split_ratio,
                divider: &mut ignored_divider,
                track: &mut ignored_track,
                tab_id,
                occurrence,
                gutter_span,
            };
            show_file(
                ui,
                path,
                lines,
                side(&session.highlights, path, true),
                &mut env,
            )
        }
    }
}

fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

fn content_hash(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hash;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn run_highlight(job: HighlightJob) -> HighlightDone {
    if let Some(text) = &job.file_text {
        let file_hash = content_hash(text);
        let new_side = crate::highlight::highlight_source(&job.path, text);
        return HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_hash: Some(file_hash),
            new_side,
            old_side: None,
        };
    }
    let new_side = crate::git::show_blob(&job.root, &job.review, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    let old_side = crate::git::show_blob(&job.root, &old_rev, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_hash: None,
        new_side,
        old_side,
    }
}

fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a Git working tree.");
    ui.label("Pass a path to cargo run, type one above, or use Browse.");
    ui.monospace("cargo run -- path/to/repo");
}

fn hunk_bar(ui: &mut egui::Ui, lines: &[DiffLine], current: u32, cmds: &mut Vec<Cmd>) {
    let marks = crate::diff::hunk_marks(lines);
    if marks.is_empty() {
        return;
    }
    let previous = crate::diff::prev_hunk_line(lines, current);
    let next = crate::diff::next_hunk_line(lines, current);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(previous.is_some(), egui::Button::new("Previous hunk"))
            .clicked()
            && let Some(line) = previous
        {
            cmds.push(Cmd::RevealLine(line));
        }
        for (index, mark) in marks.iter().enumerate() {
            let label = hunk_button_label(index, &mark.label, mark.line);
            if ui
                .push_id(index, |ui| ui.selectable_label(mark.line == current, label))
                .inner
                .clicked()
            {
                cmds.push(Cmd::RevealLine(mark.line));
            }
        }
        if ui
            .add_enabled(next.is_some(), egui::Button::new("Next hunk"))
            .clicked()
            && let Some(line) = next
        {
            cmds.push(Cmd::RevealLine(line));
        }
    });
}

fn hunk_button_label(index: usize, label: &str, line: u32) -> String {
    let label = label.trim();
    if label.is_empty() {
        return format!("Hunk {} · line {line}", index + 1);
    }
    let mut short: String = label.chars().take(42).collect();
    if label.chars().count() > 42 {
        short.push('…');
    }
    format!("{short} · {line}")
}

fn show_diff(
    ui: &mut egui::Ui,
    path: &str,
    parsed: &ParsedDiff,
    split: bool,
    new_side: Option<&Highlighted>,
    old_side: Option<&Highlighted>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let rows = if split {
        parsed.rows.len()
    } else {
        parsed.lines.len()
    };
    let salt = format!("diff:{}:{path}:{split}", env.tab_id);
    let scroll_line = env.scroll_line;
    let (hit, viewport) = scroll_code(ui, &salt, rows, scroll_line, |ui, index| {
        if split {
            let row = &parsed.rows[index];
            if matches!(row.left_kind, Some(LineKind::Hunk)) {
                paint_row(ui, path, index, &hunk_span(row), env)
            } else {
                paint_row(ui, path, index, &split_spans(row, new_side, old_side), env)
            }
        } else {
            let line = &parsed.lines[index];
            paint_row(
                ui,
                path,
                index,
                &unified_spans(line, new_side, old_side),
                env,
            )
        }
    });
    if split && let Some(viewport) = viewport {
        let inner = (viewport.width() - SPLIT_GAP).max(1.0);
        let left_w = split_left_width(inner, env.split_ratio);
        let x = viewport.left() + left_w + SPLIT_GAP * 0.5;
        *env.track = Some(viewport);
        *env.divider = Some(egui::Rect::from_min_max(
            egui::pos2(x - 3.0, viewport.top()),
            egui::pos2(x + 3.0, viewport.bottom()),
        ));
        ui.painter().vline(
            x,
            viewport.y_range(),
            egui::Stroke::new(1.0, egui::Color32::from_gray(96)),
        );
    } else {
        *env.track = None;
        *env.divider = None;
    }
    hit
}

fn show_file(
    ui: &mut egui::Ui,
    path: &str,
    lines: &[String],
    colored: Option<&Highlighted>,
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let salt = format!("file:{}:{path}", env.tab_id);
    let scroll_line = env.scroll_line;
    scroll_code(ui, &salt, lines.len(), scroll_line, |ui, index| {
        let line_no = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
        let span = Span {
            kind: None,
            no: Some(line_no),
            text: lines[index].as_str(),
            nav_line: Some(line_no),
            tokens: line_tokens(colored, Some(line_no)),
        };
        paint_row(ui, path, index, &[span], env)
    })
    .0
}

fn scroll_code(
    ui: &mut egui::Ui,
    salt: &str,
    rows: usize,
    scroll_line: Option<u32>,
    mut draw: impl FnMut(&mut egui::Ui, usize) -> Option<IdentHit>,
) -> (Option<IdentHit>, Option<egui::Rect>) {
    if rows == 0 {
        return (None, None);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let area = egui::ScrollArea::both()
        .id_salt(salt)
        .auto_shrink([false, false]);
    let mut hit = None;
    let output = area.show_rows(ui, ROW_H, rows, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(line) = scroll_line {
            ease_to_line(ui, line, range.start, rows);
        }
        for index in range {
            if let Some(next) = draw(ui, index) {
                hit = Some(next);
            }
        }
    });
    (hit, Some(output.inner_rect))
}

/// Scroll toward `line` over [`JUMP_SECS`] when it is outside the viewport.
/// A line already on screen is left where it is so the pulse can mark it.
fn ease_to_line(ui: &mut egui::Ui, line: u32, first_row: usize, rows: usize) {
    if rows == 0 {
        return;
    }
    let row = (line.saturating_sub(1) as usize).min(rows - 1);
    let content_top = ui.max_rect().top() - first_row as f32 * ROW_H;
    let y = content_top + row as f32 * ROW_H;
    let clip = ui.clip_rect();
    let rect = egui::Rect::from_min_max(
        egui::pos2(clip.left(), y),
        egui::pos2(clip.right(), y + ROW_H),
    );
    let in_view = rect.top() >= clip.top() - 1.0 && rect.bottom() <= clip.bottom() + 1.0;
    if in_view {
        return;
    }
    ui.scroll_to_rect_animation(
        rect,
        Some(egui::Align::Center),
        egui::style::ScrollAnimation::duration(JUMP_SECS),
    );
}

struct Span<'a> {
    kind: Option<LineKind>,
    no: Option<u32>,
    text: &'a str,
    nav_line: Option<u32>,
    tokens: &'a [TokenSpan],
}

fn unified_spans<'a>(
    line: &'a DiffLine,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> [Span<'a>; 1] {
    let (no, tokens) = match line.kind {
        LineKind::Removed => (line.old_no, line_tokens(old_side, line.old_no)),
        LineKind::Added | LineKind::Context => (line.new_no, line_tokens(new_side, line.new_no)),
        LineKind::Hunk => (None, &[][..]),
    };
    [Span {
        kind: Some(line.kind),
        no,
        text: &line.text,
        nav_line: match line.kind {
            LineKind::Removed | LineKind::Hunk => None,
            LineKind::Added | LineKind::Context => line.new_no,
        },
        tokens,
    }]
}

fn split_spans<'a>(
    row: &'a SplitRow,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> [Span<'a>; 2] {
    [
        Span {
            kind: row.left_kind,
            no: row.left_no,
            text: row.left_text.as_deref().unwrap_or(""),
            nav_line: match row.left_kind {
                Some(LineKind::Removed | LineKind::Context) => row.left_no,
                Some(LineKind::Added | LineKind::Hunk) | None => None,
            },
            tokens: side_tokens(row.left_kind, row.left_no, new_side, old_side),
        },
        Span {
            kind: row.right_kind,
            no: row.right_no,
            text: row.right_text.as_deref().unwrap_or(""),
            nav_line: match row.right_kind {
                Some(LineKind::Removed | LineKind::Hunk) | None => None,
                Some(LineKind::Added | LineKind::Context) => row.right_no,
            },
            tokens: side_tokens(row.right_kind, row.right_no, new_side, old_side),
        },
    ]
}

fn side_tokens<'a>(
    kind: Option<LineKind>,
    no: Option<u32>,
    new_side: Option<&'a Highlighted>,
    old_side: Option<&'a Highlighted>,
) -> &'a [TokenSpan] {
    match kind {
        Some(LineKind::Removed) => line_tokens(old_side, no),
        Some(LineKind::Added | LineKind::Context) => line_tokens(new_side, no),
        _ => &[],
    }
}

fn line_tokens(hl: Option<&Highlighted>, line_no: Option<u32>) -> &[TokenSpan] {
    let Some(hl) = hl else {
        return &[];
    };
    let Some(no) = line_no else {
        return &[];
    };
    hl.lines
        .get(no.saturating_sub(1) as usize)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn side<'a>(
    highlights: &'a Option<FileHighlights>,
    path: &str,
    new_side: bool,
) -> Option<&'a Highlighted> {
    let highlights = highlights.as_ref()?;
    if highlights.path != path {
        return None;
    }
    if new_side {
        highlights.new_side.as_ref()
    } else {
        highlights.old_side.as_ref()
    }
}

fn paint_row(
    ui: &mut egui::Ui,
    file: &str,
    row: usize,
    spans: &[Span<'_>],
    env: &mut PaintEnv<'_>,
) -> Option<IdentHit> {
    let available = ui.available_width().max(1.0);
    let split = spans.len() > 1;
    let galleys: Vec<_> = spans
        .iter()
        .map(|span| {
            let (_bg, fg) = line_colors(span.kind, false, 0.0);
            ui.painter()
                .layout_job(code_job(span.text, span.tokens, fg))
        })
        .collect();
    let widths: Vec<f32> = if split {
        let inner = (available - SPLIT_GAP).max(1.0);
        let left = split_left_width(inner, env.split_ratio);
        vec![left, (inner - left).max(1.0)]
    } else {
        galleys
            .iter()
            .map(|galley| (GUTTER_W + galley.rect.width() + 16.0).max(available))
            .collect()
    };
    let total = if split {
        available
    } else {
        widths.iter().copied().sum::<f32>().max(available)
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(total, ROW_H), egui::Sense::click());
    let font = egui::FontId::monospace(CODE_SIZE);
    let pointer = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos());
    let mut x = rect.left();
    let mut hit = None;
    let mut saw_secondary_ident = false;
    for (index, ((span, width), galley)) in spans.iter().zip(widths).zip(galleys).enumerate() {
        let side = u8::try_from(index).unwrap_or(u8::MAX);
        let span_rect =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(width, ROW_H));
        let painter = ui
            .painter()
            .with_clip_rect(span_rect.intersect(ui.clip_rect()));
        let text_pos = egui::pos2(span_rect.left() + GUTTER_W, span_rect.top() + 1.0);
        if let Some(pos) = env.pointer.pos
            && env.pointer.double
            && !env.code.suppress_press
            && span_rect.contains(pos)
            && pos.x >= text_pos.x
        {
            let col = char_at(&galley, text_pos, pos);
            if let Some(selection) = word_selection(span.text, col, row, side) {
                env.code.selection = Some(selection);
                env.code.focused = true;
                env.code.pressed_inside = true;
            }
        } else if let Some(pos) = env.pointer.pos
            && env.pointer.pressed
            && !env.pointer.jump
            && !env.pointer.alt
            && !env.pointer.double
            && !env.code.suppress_press
            && span_rect.contains(pos)
        {
            apply_press(
                &mut env.code.selection,
                LocHit {
                    loc: TextLoc {
                        row,
                        col: char_at(&galley, text_pos, pos),
                    },
                    side,
                },
                env.pointer.shift,
            );
            if !env.pointer.down
                && let Some(selection) = &mut env.code.selection
            {
                selection.dragging = false;
            }
            env.code.focused = true;
            env.code.pressed_inside = true;
        }
        env.code.geoms.push(RowGeom {
            row,
            side,
            origin: text_pos,
            rect: span_rect,
            galley: galley.clone(),
            line_no: span.no,
        });
        let highlighted = env.line.is_some() && env.line == span.nav_line;
        let pulse = if highlighted { env.pulse } else { 0.0 };
        let (bg, fg) = line_colors(span.kind, highlighted, pulse);
        if bg != egui::Color32::TRANSPARENT {
            painter.rect_filled(span_rect, 0.0, bg);
        }
        if let Some((marked_side, start, end)) = env.gutter_span
            && marked_side == side
            && let Some(line_no) = span.no
            && (start..=end).contains(&line_no)
        {
            let gutter = egui::Rect::from_min_max(
                span_rect.left_top(),
                egui::pos2(text_pos.x, span_rect.bottom()),
            );
            painter.rect_filled(
                gutter,
                0.0,
                egui::Color32::from_rgba_unmultiplied(120, 160, 255, 80),
            );
        }
        painter.text(
            egui::pos2(span_rect.left() + 4.0, span_rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            gutter_label(span.kind, span.no),
            font.clone(),
            egui::Color32::from_gray(145),
        );
        if let Some(name) = env.occurrence {
            paint_occurrences(&painter, &galley, text_pos, span.text, name);
        }
        painter.galley(text_pos, galley.clone(), fg);
        paint_text_selection(
            &painter,
            &SelPaint {
                galley: &galley,
                origin: text_pos,
                row_rect: span_rect,
                text: span.text,
                row,
                side,
                selection: env.code.selection,
                focused: env.code.focused,
            },
        );
        if env.pointer.jump
            && let Some(line_no) = span.nav_line
            && let Some(index) = env.index
            && let Some(pos) = pointer
            && span_rect.contains(pos)
            && pos.x >= text_pos.x
            && let Some((name, start, end)) = ident_at_cursor(span.text, &galley, pos - text_pos)
            && hovered_underline_names(span.text, span.tokens, index, file, line_no, Some(&name))
                .iter()
                .any(|found| found == &name)
        {
            paint_underline(ui, &galley, text_pos, start, end);
        }
        if let Some(pos) = pointer
            && span_rect.contains(pos)
            && pos.x >= text_pos.x
            && let Some((name, start, end)) = ident_at_cursor(span.text, &galley, pos - text_pos)
        {
            let token = token_rect(&galley, text_pos, start, end);
            let linkable = span.nav_line.is_some_and(|line_no| {
                env.index
                    .is_some_and(|index| index.resolve_at(&name, file, Some(line_no)).is_some())
            });
            let activation = symbol_activation(
                env.pointer.alt,
                env.pointer.jump,
                env.pointer.double,
                linkable,
            );
            if response.secondary_clicked() {
                env.code.menu_ident = Some(MenuIdent {
                    name: name.clone(),
                    file: file.to_owned(),
                    line: span.nav_line,
                });
                saw_secondary_ident = true;
            }
            hit = Some(IdentHit {
                name,
                file: file.to_owned(),
                line: span.nav_line,
                token,
                jump: response.clicked()
                    && activation == SymbolActivation::LocalJump
                    && pointer_wants_jump(env.pointer.jump, env.pointer.double),
                new_tab: response.clicked() && activation == SymbolActivation::NewTab,
            });
        }
        x += width;
        if split && index == 0 {
            x += SPLIT_GAP;
        }
    }
    if response.secondary_clicked() && !saw_secondary_ident {
        env.code.menu_ident = None;
    }
    let show_menu = selection_nonempty(env.code.selection)
        || env.code.menu_ident.is_some()
        || response.secondary_clicked()
        || response.context_menu_opened();
    if show_menu {
        response.context_menu(|ui| {
            let can_copy = selection_nonempty(env.code.selection);
            if ui
                .add_enabled(can_copy, egui::Button::new("Copy"))
                .clicked()
            {
                env.code.copy_menu = true;
                ui.close();
            }
            if let Some(ident) = env.code.menu_ident.clone() {
                if ui.button("Call path to here").clicked() {
                    env.code.menu_pick = Some(MenuPick::CallPath(ident.name.clone()));
                    ui.close();
                }
                if ui.button("Open definition").clicked() {
                    env.code.menu_pick = Some(MenuPick::Open {
                        name: ident.name.clone(),
                        file: ident.file.clone(),
                        line: ident.line,
                        new_tab: false,
                    });
                    ui.close();
                }
                if ui.button("Open in new tab").clicked() {
                    env.code.menu_pick = Some(MenuPick::Open {
                        name: ident.name,
                        file: ident.file,
                        line: ident.line,
                        new_tab: true,
                    });
                    ui.close();
                }
            }
        });
    }
    hit
}

fn code_job(text: &str, tokens: &[TokenSpan], fallback: egui::Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let format = |color| egui::TextFormat::simple(egui::FontId::monospace(CODE_SIZE), color);
    if text.is_empty() {
        job.append(" ", 0.0, format(fallback));
        return job;
    }
    let mut cursor = 0usize;
    for token in tokens {
        let start = (token.start as usize).min(text.len());
        let end = (token.end as usize).min(text.len());
        if end <= cursor
            || start >= text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            continue;
        }
        let start = start.max(cursor);
        if !text.is_char_boundary(start) {
            continue;
        }
        if start > cursor {
            job.append(&text[cursor..start], 0.0, format(fallback));
        }
        job.append(&text[start..end], 0.0, format(token_color(token.kind)));
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        job.append(&text[cursor..], 0.0, format(fallback));
    }
    job
}

fn token_color(kind: TokenKind) -> egui::Color32 {
    match kind {
        TokenKind::Keyword => egui::Color32::from_rgb(198, 160, 246),
        TokenKind::Function => egui::Color32::from_rgb(130, 190, 255),
        TokenKind::Type => egui::Color32::from_rgb(120, 210, 190),
        TokenKind::String => egui::Color32::from_rgb(230, 190, 120),
        TokenKind::Number | TokenKind::Constant => egui::Color32::from_rgb(255, 170, 110),
        TokenKind::Comment => egui::Color32::from_rgb(148, 156, 168),
        TokenKind::Property => egui::Color32::from_rgb(160, 200, 255),
        TokenKind::Punct => egui::Color32::from_rgb(176, 184, 196),
        TokenKind::Variable => egui::Color32::from_rgb(226, 230, 236),
    }
}

fn paint_occurrences(
    painter: &egui::Painter,
    galley: &egui::Galley,
    origin: egui::Pos2,
    text: &str,
    name: &str,
) {
    for range in crate::shell::highlight_ranges_for_node(name, &[text]) {
        let (start, end) = (range.start, range.end);
        let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
        let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
        let rect = egui::Rect::from_min_max(
            origin + start_pos.min.to_vec2(),
            origin + egui::vec2(end_pos.min.x.max(start_pos.min.x + 4.0), start_pos.max.y),
        );
        painter.rect_filled(
            rect,
            2.0,
            egui::Color32::from_rgba_unmultiplied(255, 196, 64, 110),
        );
    }
}

fn paint_underline(
    ui: &egui::Ui,
    galley: &egui::Galley,
    origin: egui::Pos2,
    start: usize,
    end: usize,
) {
    let color = ui.visuals().hyperlink_color;
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    let y = origin.y + start_pos.max.y - 1.0;
    let x0 = origin.x + start_pos.min.x;
    let x1 = (origin.x + end_pos.min.x).max(x0 + 4.0);
    ui.painter().line_segment(
        [egui::pos2(x0, y), egui::pos2(x1, y)],
        egui::Stroke::new(1.0, color),
    );
}

/// The hovered name, when that name on this line can be jumped to.
/// Keywords, unknown words, and every other name on the line are absent.
fn hovered_underline_names(
    text: &str,
    tokens: &[TokenSpan],
    index: &SymbolIndex,
    file: &str,
    line: u32,
    hovered: Option<&str>,
) -> Vec<String> {
    let Some(hovered) = hovered else {
        return Vec::new();
    };
    linkable_idents(text, tokens, index, file, line)
        .into_iter()
        .filter_map(|(name, _, _)| (name == hovered).then_some(name))
        .take(1)
        .collect()
}

/// Names on this line that Ctrl/Cmd can jump to. Keywords and unknown words are absent.
fn linkable_idents(
    text: &str,
    tokens: &[TokenSpan],
    index: &SymbolIndex,
    file: &str,
    line: u32,
) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    for (name, start, end) in scan_idents(text, tokens) {
        if index.resolve_at(&name, file, Some(line)).is_none() {
            continue;
        }
        if found.iter().any(|(seen, _, _)| seen == &name) {
            continue;
        }
        found.push((name, start, end));
    }
    found
}

fn scan_idents(text: &str, tokens: &[TokenSpan]) -> Vec<(String, usize, usize)> {
    let mut found = scan_ident_slice(text, 0);
    if tokens.is_empty() {
        return found;
    }
    // Highlight queries do not tag every local. Skip strings and comments, then
    // keep any remaining name the index can resolve.
    found.retain(|(_, start, end)| !in_string_or_comment(text, tokens, *start, *end));
    found
}

fn in_string_or_comment(text: &str, tokens: &[TokenSpan], start: usize, end: usize) -> bool {
    let byte_start = char_to_byte(text, start);
    let byte_end = char_to_byte(text, end);
    tokens.iter().any(|token| {
        matches!(token.kind, TokenKind::String | TokenKind::Comment)
            && (token.start as usize) <= byte_start
            && byte_end <= token.end as usize
    })
}

fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.chars().take(char_index).map(char::len_utf8).sum()
}

fn scan_ident_slice(text: &str, char_base: usize) -> Vec<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if !is_ident_char(chars[index]) || chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if !is_keyword(&name) {
            found.push((name, char_base + start, char_base + index));
        }
    }
    found
}

fn ident_at_cursor(
    text: &str,
    galley: &egui::Galley,
    local: egui::Vec2,
) -> Option<(String, usize, usize)> {
    let cursor = galley.cursor_from_pos(local);
    let mut index = cursor.index.0;
    let count = text.chars().count();
    if index >= count {
        index = count.saturating_sub(1);
    }
    if ident_at(text, index).is_none() && index > 0 {
        index -= 1;
    }
    let (name, start, end) = ident_range(text, index)?;
    Some((name, start, end))
}

fn token_rect(galley: &egui::Galley, origin: egui::Pos2, start: usize, end: usize) -> egui::Rect {
    let start_pos = galley.pos_from_cursor(egui::text::CCursor::new(start));
    let end_pos = galley.pos_from_cursor(egui::text::CCursor::new(end));
    egui::Rect::from_min_max(
        origin + start_pos.min.to_vec2(),
        origin + egui::vec2(end_pos.min.x.max(start_pos.min.x + 6.0), start_pos.max.y),
    )
}

fn hunk_span(row: &SplitRow) -> [Span<'_>; 1] {
    [Span {
        kind: Some(LineKind::Hunk),
        no: None,
        text: row.left_text.as_deref().unwrap_or(""),
        nav_line: None,
        tokens: &[],
    }]
}

fn line_colors(
    kind: Option<LineKind>,
    highlight: bool,
    pulse: f32,
) -> (egui::Color32, egui::Color32) {
    if highlight {
        let boost = (pulse.clamp(0.0, 1.0) * 48.0) as u8;
        return (
            egui::Color32::from_rgb(36 + boost, 64 + boost / 2, 112 + boost.min(36)),
            egui::Color32::from_rgb(232, 238, 255),
        );
    }
    match kind {
        Some(LineKind::Added) => (
            egui::Color32::from_rgb(22, 72, 44),
            egui::Color32::from_rgb(206, 242, 214),
        ),
        Some(LineKind::Removed) => (
            egui::Color32::from_rgb(92, 34, 40),
            egui::Color32::from_rgb(255, 206, 206),
        ),
        Some(LineKind::Hunk) => (
            egui::Color32::from_rgb(32, 40, 56),
            egui::Color32::from_rgb(186, 204, 232),
        ),
        _ => (egui::Color32::TRANSPARENT, egui::Color32::from_gray(220)),
    }
}

fn gutter_label(kind: Option<LineKind>, no: Option<u32>) -> String {
    match (kind, no) {
        (Some(LineKind::Added), Some(number)) => format!("+{number:>4}"),
        (Some(LineKind::Removed), Some(number)) => format!("-{number:>4}"),
        (Some(LineKind::Hunk), _) => "  @@".to_owned(),
        (_, Some(number)) => format!(" {number:>4}"),
        (Some(LineKind::Added), None) => "+".to_owned(),
        (Some(LineKind::Removed), None) => "-".to_owned(),
        _ => String::new(),
    }
}

fn jump_modifiers(mods: egui::Modifiers) -> bool {
    mods.ctrl || mods.command || mods.mac_cmd
}

const HOVER_PAD: f32 = 6.0;

fn pointer_frame(ctx: &egui::Context) -> PointerFrame {
    ctx.input(|input| PointerFrame {
        pos: input.pointer.interact_pos().or(input.pointer.hover_pos()),
        pressed: input.pointer.primary_pressed(),
        released: input.pointer.primary_released(),
        down: input.pointer.primary_down(),
        shift: input.modifiers.shift,
        jump: jump_modifiers(input.modifiers),
        double: input
            .pointer
            .button_double_clicked(egui::PointerButton::Primary),
        alt: input.modifiers.alt,
    })
}

fn ctrl_or_cmd(ui: &egui::Ui) -> bool {
    ui.input(|input| jump_modifiers(input.modifiers))
}

/// Ctrl/Cmd click jumps. A double-click selects the word and does not jump.
fn pointer_wants_jump(modified: bool, double: bool) -> bool {
    modified && !double
}

fn pointer_over_toolbar(hover: &Option<Hover>, pos: Option<egui::Pos2>) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    hover
        .as_ref()
        .and_then(|hover| hover.bar)
        .is_some_and(|rect| rect.expand(4.0).contains(pos))
}

fn pointer_inside(ctx: &egui::Context, region: egui::Rect) -> bool {
    ctx.input(|input| {
        input
            .pointer
            .hover_pos()
            .is_some_and(|pos| region.contains(pos))
    })
}

/// Symbol rect, toolbar rect, and the gap between them, plus a few pixels.
fn hover_region(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    symbol
        .union(toolbar)
        .union(bridge_rect(symbol, toolbar))
        .expand(HOVER_PAD)
}

fn bridge_rect(symbol: egui::Rect, toolbar: egui::Rect) -> egui::Rect {
    let left = symbol.left().min(toolbar.left());
    let right = symbol.right().max(toolbar.right());
    let (top, bottom) = if toolbar.bottom() <= symbol.top() {
        (toolbar.bottom(), symbol.top())
    } else if symbol.bottom() <= toolbar.top() {
        (symbol.bottom(), toolbar.top())
    } else {
        let y = symbol.center().y;
        (y, y)
    };
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
}

fn view_key(session: &Session, mode: DiffMode) -> String {
    match &session.center {
        Center::None => "none".to_owned(),
        Center::Diff { path, .. } => {
            let layout = if mode == DiffMode::Split {
                "split"
            } else {
                "unified"
            };
            format!("diff:{path}:{layout}")
        }
        Center::File { path, .. } => format!("file:{path}"),
    }
}

fn ordered_locs(anchor: TextLoc, head: TextLoc) -> (TextLoc, TextLoc) {
    if (anchor.row, anchor.col) <= (head.row, head.col) {
        (anchor, head)
    } else {
        (head, anchor)
    }
}

fn slice_chars(text: &str, start: usize, end: usize) -> String {
    if end <= start {
        return String::new();
    }
    text.chars().skip(start).take(end - start).collect()
}

/// Source text between two carets. A drag and its reverse select the same range.
fn range_text(lines: &[&str], anchor: TextLoc, head: TextLoc) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let (start, end) = ordered_locs(anchor, head);
    let last = lines.len() - 1;
    if start.row > last {
        return String::new();
    }
    let end_row = end.row.min(last);
    if start.row == end_row && start.col == end.col {
        return String::new();
    }
    if start.row == end_row {
        return slice_chars(lines[start.row], start.col, end.col);
    }
    let mut out = slice_chars(lines[start.row], start.col, usize::MAX);
    for line in &lines[start.row + 1..end_row] {
        out.push('\n');
        out.push_str(line);
    }
    out.push('\n');
    out.push_str(&slice_chars(lines[end_row], 0, end.col));
    out
}

fn center_lines(center: &Center, mode: DiffMode, side: u8) -> Vec<String> {
    match center {
        Center::None => Vec::new(),
        Center::File { lines, .. } => lines.clone(),
        Center::Diff { parsed, .. } => {
            if mode == DiffMode::Split {
                parsed
                    .rows
                    .iter()
                    .map(|row| {
                        if side == 1 {
                            row.right_text.clone().unwrap_or_default()
                        } else {
                            row.left_text.clone().unwrap_or_default()
                        }
                    })
                    .collect()
            } else {
                parsed.lines.iter().map(|line| line.text.clone()).collect()
            }
        }
    }
}

fn selected_text(session: &Session, mode: DiffMode, selection: CodeSelection) -> String {
    let owned = center_lines(&session.center, mode, selection.side);
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    range_text(&lines, selection.anchor, selection.head)
}

fn apply_press(selection: &mut Option<CodeSelection>, hit: LocHit, shift: bool) {
    if shift
        && let Some(current) = selection.as_mut()
        && current.side == hit.side
    {
        current.head = hit.loc;
        current.dragging = true;
        return;
    }
    *selection = Some(CodeSelection {
        anchor: hit.loc,
        head: hit.loc,
        side: hit.side,
        dragging: true,
    });
}

fn char_at(galley: &egui::Galley, origin: egui::Pos2, pos: egui::Pos2) -> usize {
    galley.cursor_from_pos(pos - origin).index.0
}

fn gutter_line_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<(u8, u32)> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x < geom.origin.x && geom.line_no.is_some())?;
    Some((geom.side, geom.line_no?))
}

fn loc_at(geoms: &[RowGeom], pos: egui::Pos2) -> Option<LocHit> {
    let geom = geoms
        .iter()
        .find(|geom| geom.rect.contains(pos) && pos.x >= geom.origin.x)?;
    Some(LocHit {
        loc: TextLoc {
            row: geom.row,
            col: char_at(&geom.galley, geom.origin, pos),
        },
        side: geom.side,
    })
}

fn loc_on_side(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<TextLoc> {
    let geom = nearest_geom(geoms, pos, side)?;
    Some(TextLoc {
        row: geom.row,
        col: char_at(&geom.galley, geom.origin, pos),
    })
}

fn nearest_geom(geoms: &[RowGeom], pos: egui::Pos2, side: u8) -> Option<&RowGeom> {
    let mut best: Option<&RowGeom> = None;
    let mut best_dy = f32::INFINITY;
    for geom in geoms.iter().filter(|geom| geom.side == side) {
        let dy = vertical_distance(geom.rect, pos.y);
        let replace = match best {
            None => true,
            Some(current) => {
                dy < best_dy
                    || (dy <= best_dy && geom.rect.contains(pos) && !current.rect.contains(pos))
            }
        };
        if replace {
            best = Some(geom);
            best_dy = dy;
        }
    }
    best
}

fn vertical_distance(rect: egui::Rect, y: f32) -> f32 {
    if y < rect.top() {
        rect.top() - y
    } else if y > rect.bottom() {
        y - rect.bottom()
    } else {
        0.0
    }
}

struct SelCols {
    from: usize,
    to: usize,
    caret: bool,
}

fn selection_cols(text: &str, row: usize, selection: CodeSelection) -> Option<SelCols> {
    let (start, end) = ordered_locs(selection.anchor, selection.head);
    if row < start.row || row > end.row {
        return None;
    }
    let count = text.chars().count();
    let caret = start.row == end.row && start.col == end.col;
    let from = if row == start.row {
        start.col.min(count)
    } else {
        0
    };
    let to = if caret {
        from
    } else if row == end.row {
        end.col.min(count)
    } else {
        count
    };
    Some(SelCols { from, to, caret })
}

struct SelPaint<'a> {
    galley: &'a egui::Galley,
    origin: egui::Pos2,
    row_rect: egui::Rect,
    text: &'a str,
    row: usize,
    side: u8,
    selection: Option<CodeSelection>,
    focused: bool,
}

fn paint_text_selection(painter: &egui::Painter, paint: &SelPaint<'_>) {
    let Some(selection) = paint.selection else {
        return;
    };
    if selection.side != paint.side {
        return;
    }
    let Some(cols) = selection_cols(paint.text, paint.row, selection) else {
        return;
    };
    if cols.caret {
        if !paint.focused {
            return;
        }
        let cursor = paint
            .galley
            .pos_from_cursor(egui::text::CCursor::new(cols.from));
        let x = paint.origin.x + cursor.min.x;
        let caret = egui::Rect::from_min_max(
            egui::pos2(x, paint.row_rect.top() + 1.0),
            egui::pos2(x + 1.0, paint.row_rect.bottom() - 1.0),
        );
        painter.rect_filled(caret, 0.0, egui::Color32::from_rgb(236, 242, 255));
        return;
    }
    let start = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.from));
    let end = paint
        .galley
        .pos_from_cursor(egui::text::CCursor::new(cols.to));
    let mut x0 = paint.origin.x + start.min.x;
    let mut x1 = paint.origin.x + end.min.x;
    if (x1 - x0).abs() < 1.0 {
        x1 = x0 + 4.0;
    }
    if x1 < x0 {
        std::mem::swap(&mut x0, &mut x1);
    }
    let rect = egui::Rect::from_min_max(
        egui::pos2(x0, paint.row_rect.top()),
        egui::pos2(x1, paint.row_rect.bottom()),
    );
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(80, 150, 230, 140),
    );
}

fn word_selection(text: &str, col: usize, row: usize, side: u8) -> Option<CodeSelection> {
    let (start, end) = word_span(text, col)?;
    Some(CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    })
}

/// Maximal run of Unicode letters, numbers, and `_` that contains `char_idx`.
/// Punctuation, including `.` and `(`, ends the run. This is not a syntax node.
fn word_span(text: &str, char_idx: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_word_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = char_idx + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn ident_at(text: &str, char_idx: usize) -> Option<String> {
    ident_range(text, char_idx).map(|(name, _, _)| name)
}

fn ident_range(text: &str, char_idx: usize) -> Option<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let char_idx = char_idx.min(chars.len() - 1);
    if !is_ident_char(chars[char_idx]) {
        return None;
    }
    let mut start = char_idx;
    let mut end = char_idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    while end + 1 < chars.len() && is_ident_char(chars[end + 1]) {
        end += 1;
    }
    if chars[start].is_ascii_digit() {
        return None;
    }
    let name: String = chars[start..=end].iter().collect();
    if is_keyword(&name) {
        None
    } else {
        Some((name, start, end + 1))
    }
}

fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "def"
            | "class"
            | "elif"
            | "lambda"
            | "None"
            | "True"
            | "False"
            | "pass"
            | "raise"
            | "yield"
            | "from"
            | "import"
            | "global"
            | "nonlocal"
            | "with"
            | "function"
            | "var"
            | "new"
            | "this"
            | "typeof"
            | "void"
            | "delete"
            | "switch"
            | "case"
            | "default"
            | "throw"
            | "try"
            | "catch"
            | "finally"
            | "export"
            | "extends"
            | "interface"
            | "null"
            | "undefined"
            | "of"
            | "and"
            | "or"
            | "not"
            | "is"
    )
}

fn show_cursor(ui: &mut egui::Ui, cursor: &CursorInfo, cmds: &mut Vec<Cmd>) {
    ui.label(egui::RichText::new(&cursor.query).monospace().strong());
    if let Some(best) = &cursor.best {
        ui.label(format!("{} {}", best.kind, best.name));
        ui.label(format!(
            "{}:{}-{}",
            best.path, best.start_line, best.end_line
        ));
        ui.label(format!(
            "signature lines {}-{}",
            best.start_line, best.signature_end_line
        ));
        if !best.signature.is_empty() {
            ui.monospace(&best.signature);
        }
        if let Some(enclosing) = &best.enclosing {
            ui.label(format!("enclosing: {enclosing}"));
        }
        if ui.button("Open definition").clicked() {
            cmds.push(Cmd::OpenSymbol {
                path: best.path.clone(),
                line: best.start_line,
                name: best.name.clone(),
            });
        }
    } else {
        ui.label(format!(
            "No definition named {} in the working tree index (looked up from {}).",
            cursor.query, cursor.from_file
        ));
    }
    if let Some(enclosing) = &cursor.enclosing {
        let same = cursor
            .best
            .as_ref()
            .is_some_and(|best| best.name == enclosing.name);
        if !same {
            ui.label(format!(
                "Enclosing function: {} ({}:{})",
                enclosing.name, enclosing.path, enclosing.start_line
            ));
            if ui.button("Open enclosing function").clicked() {
                cmds.push(Cmd::OpenSymbol {
                    path: enclosing.path.clone(),
                    line: enclosing.start_line,
                    name: enclosing.name.clone(),
                });
            }
        }
    }
    if !cursor.alternatives.is_empty() {
        ui.label("Other definitions with this name. The jump used the nearest file.");
        for alt in &cursor.alternatives {
            let label = format!(
                "{} {} ({}:{})",
                alt.kind, alt.name, alt.path, alt.start_line
            );
            if ui.button(label).clicked() {
                cmds.push(Cmd::OpenSymbol {
                    path: alt.path.clone(),
                    line: alt.start_line,
                    name: alt.name.clone(),
                });
            }
        }
    }
}

fn show_cursor_line(ui: &mut egui::Ui, cursor: &CursorInfo) {
    let detail = cursor.best.as_ref().map_or_else(
        || cursor.query.clone(),
        |best| {
            format!(
                "{} {}  {}:{}",
                best.kind, best.name, best.path, best.start_line
            )
        },
    );
    ui.label(egui::RichText::new(format!("Under cursor: {detail}")).small());
}

fn show_call_path(
    ui: &mut egui::Ui,
    path: &CallPath,
    index: &SymbolIndex,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
) -> Option<String> {
    let drawn = crate::graph::diagram(path, index);
    ui.label(egui::RichText::new(format!("How code reaches {}", path.target)).strong());
    ui.label(
        "Textual path from Tree-sitter. A function is listed when its body contains the call, including self.name( and Type::name(. Not a typechecked call graph and not an LLM.",
    );
    if path.definitions > 1 {
        ui.label(format!(
            "{} definitions share the name {}. The chain is not tied to one of them.",
            path.definitions, path.target
        ));
    }
    if path.chains.is_empty() {
        ui.label("No callers found in the scanned files.");
    }
    let path_count = drawn.paths.len();
    let fitted = crate::graph::fit_to_width(&drawn, (ui.available_width() - 12.0).max(1.0));
    let raw_height = ui.available_height();
    let available = if raw_height.is_finite() {
        raw_height.max(1.0)
    } else {
        480.0
    };
    // Keep the path rows, then let the graph use the rest of its natural height.
    // A short window scrolls the graph inside its rect instead of covering the rows.
    let path_h = path_list_height(path_count).min(available * 0.45);
    let graph_budget = (available - path_h - 40.0).max(96.0);
    let graph_h = (fitted.height + 12.0).clamp(96.0, graph_budget);
    let band_h = (graph_h + path_h).min(available);
    let (band_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), band_h),
        egui::Sense::hover(),
    );
    let graph_h = if path_h > 0.0 {
        (band_rect.height() - path_h).max(0.0)
    } else {
        band_rect.height()
    };
    let graph_rect =
        egui::Rect::from_min_size(band_rect.min, egui::vec2(band_rect.width(), graph_h));
    let path_rect = egui::Rect::from_min_max(
        egui::pos2(band_rect.left(), graph_rect.bottom()),
        band_rect.max,
    );
    // Interact with the rows before painting the graph so hover is this frame's path.
    // `new_child` does not move the parent cursor, which already sits below the band.
    let hovered = paint_path_list(ui, path_rect, &fitted, cmds);
    let node_hover = paint_diagram_band(ui, graph_rect, &fitted, hovered, cmds, editor_symbol);
    if path.truncated {
        ui.label("Caller scan stopped early.");
    }
    node_hover
}

fn path_list_height(paths: usize) -> f32 {
    if paths == 0 {
        0.0
    } else {
        26.0 + (paths as f32 * 30.0).min(150.0)
    }
}

fn paint_in_rect(ui: &mut egui::Ui, id: &str, rect: egui::Rect) -> Option<egui::Ui> {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return None;
    }
    let clip = rect.intersect(ui.clip_rect());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    child.set_clip_rect(clip);
    Some(child)
}

fn paint_path_list(
    ui: &mut egui::Ui,
    path_rect: egui::Rect,
    diagram: &Diagram,
    cmds: &mut Vec<Cmd>,
) -> Option<usize> {
    if diagram.paths.is_empty() || path_rect.height() < 12.0 {
        return None;
    }
    let mut child = paint_in_rect(ui, "call-paths", path_rect)?;
    child.painter().rect_filled(
        path_rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 8),
    );
    child.painter().hline(
        path_rect.x_range(),
        path_rect.top(),
        egui::Stroke::new(1.0, child.visuals().widgets.noninteractive.bg_stroke.color),
    );
    let mut hovered = None;
    // Both axes stay inside the reserved rect. A wide row scrolls; it does not
    // grow the parent and cover the symbol index.
    egui::ScrollArea::both()
        .id_salt("call-path-rows")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.label(egui::RichText::new("Paths").small().weak());
            for (index, chain) in diagram.paths.iter().enumerate() {
                let row = ui.horizontal(|ui| {
                    if let Some((glyph, font)) = path_icon(index) {
                        ui.label(egui::RichText::new(glyph.to_string()).font(font));
                    }
                    for (step, node) in chain.iter().enumerate() {
                        if step > 0 {
                            let from = &chain[step - 1];
                            if ui
                                .small_button("→")
                                .on_hover_text("Cycle through call sites")
                                .clicked()
                            {
                                cmds.push(Cmd::CycleEdge {
                                    from: from.id.clone(),
                                    to: node.id.clone(),
                                });
                            }
                        }
                        let clicked = ui.small_button(&node.name).clicked();
                        if clicked && !node.path.is_empty() && node.line > 0 {
                            cmds.push(Cmd::OpenSymbol {
                                path: node.path.clone(),
                                line: node.line,
                                name: node.name.clone(),
                            });
                        }
                    }
                });
                if row.response.contains_pointer() {
                    hovered = Some(index);
                    ui.painter().rect_stroke(
                        row.response.rect.expand(1.0),
                        4.0,
                        egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
                        egui::StrokeKind::Outside,
                    );
                }
            }
        });
    hovered
}

fn paint_diagram_band(
    ui: &mut egui::Ui,
    band: egui::Rect,
    fitted: &Diagram,
    hover: Option<usize>,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
) -> Option<String> {
    let mut child = paint_in_rect(ui, "call-diagram", band)?;
    let mut node_hover = None;
    egui::ScrollArea::both()
        .id_salt("call-diagram-scroll")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let width = fitted.width.max(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, fitted.height.max(96.0)),
                egui::Sense::hover(),
            );
            let origin = egui::pos2(
                rect.left() + (width - fitted.width).max(0.0) / 2.0,
                rect.top(),
            );
            let paths = &fitted.paths;
            let highlighted = crate::graph::highlighted_path_id(paths, hover);
            for edge in &fitted.edges {
                let tone =
                    crate::graph::edge_tone(&edge.from, &edge.to, highlighted.as_deref(), paths);
                let stroke = edge_stroke(tone);
                let screen: Vec<egui::Pos2> = edge
                    .points
                    .iter()
                    .map(|(x, y)| origin + egui::vec2(*x, *y))
                    .collect();
                let painter = ui.painter();
                for pair in screen.windows(2) {
                    painter.line_segment([pair[0], pair[1]], stroke);
                }
                if let [.., prev, tip] = screen.as_slice() {
                    let delta = *tip - *prev;
                    if delta.length() > 1.0 {
                        painter.arrow(
                            *tip - delta.normalized() * 9.0,
                            delta.normalized() * 9.0,
                            stroke,
                        );
                    }
                }
            }
            for node in &fitted.nodes {
                let tone = crate::graph::path_tone(&node.id, highlighted.as_deref(), paths);
                if let Some(id) = paint_node(ui, origin, node, tone, cmds, editor_symbol) {
                    node_hover = Some(id);
                }
            }
            if ui.input(|input| input.pointer.primary_clicked())
                && let Some(pos) = ui.input(|input| input.pointer.interact_pos())
                && rect.contains(pos)
            {
                let on_node = fitted
                    .nodes
                    .iter()
                    .any(|node| node_screen_rect(origin, node).contains(pos));
                if !on_node {
                    for edge in fitted.edges.iter().rev() {
                        let screen: Vec<(f32, f32)> = edge
                            .points
                            .iter()
                            .map(|(x, y)| (origin.x + x, origin.y + y))
                            .collect();
                        if point_near_polyline(&screen, pos.x, pos.y, 7.0) {
                            cmds.push(Cmd::CycleEdge {
                                from: edge.from.clone(),
                                to: edge.to.clone(),
                            });
                            break;
                        }
                    }
                }
            }
        });
    node_hover
}

fn edge_stroke(tone: PathTone) -> egui::Stroke {
    match tone {
        PathTone::Bright => egui::Stroke::new(2.6, egui::Color32::from_rgb(150, 210, 255)),
        PathTone::Dim => egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(150, 176, 204, 48),
        ),
        PathTone::Normal => egui::Stroke::new(1.6, egui::Color32::from_rgb(150, 176, 204)),
    }
}

fn paint_node(
    ui: &mut egui::Ui,
    origin: egui::Pos2,
    node: &PlacedNode,
    tone: PathTone,
    cmds: &mut Vec<Cmd>,
    editor_symbol: Option<&str>,
) -> Option<String> {
    let rect = egui::Rect::from_min_size(
        origin + egui::vec2(node.x, node.y),
        egui::vec2(node.w, node.h),
    );
    let response = ui.interact(
        rect,
        egui::Id::unique(("call-node", node.id.as_str())),
        egui::Sense::click(),
    );
    let visuals = ui.visuals();
    let base_fill = if node.target {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.extreme_bg_color
    };
    let base_stroke = if node.target {
        visuals.hyperlink_color
    } else {
        visuals.widgets.inactive.fg_stroke.color
    };
    let fill = tone_color(base_fill, tone);
    let stroke_color = tone_color(base_stroke, tone);
    let width = match tone {
        PathTone::Bright => 2.4,
        PathTone::Dim => 1.0,
        PathTone::Normal => {
            if node.target {
                2.0
            } else {
                1.2
            }
        }
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, fill);
    painter.rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(width, stroke_color),
        egui::StrokeKind::Inside,
    );
    let linked = editor_symbol == Some(node.name.as_str());
    if linked || response.hovered() {
        painter.rect_stroke(
            rect,
            8.0,
            egui::Stroke::new(2.8, visuals.hyperlink_color),
            egui::StrokeKind::Outside,
        );
    }
    let name_color = tone_color(visuals.strong_text_color(), tone);
    let kind_color = tone_color(visuals.weak_text_color(), tone);
    let inner = (rect.width() - 16.0).max(8.0);
    paint_fitted_label(
        ui,
        rect.center().x,
        rect.top() + 8.0,
        inner,
        &node.name,
        egui::FontId::proportional(13.0),
        name_color,
    );
    paint_fitted_label(
        ui,
        rect.center().x,
        rect.bottom() - 22.0,
        inner,
        &node.kind,
        egui::FontId::proportional(11.0),
        kind_color,
    );
    if response.clicked() && !node.path.is_empty() && node.line > 0 {
        cmds.push(Cmd::OpenSymbol {
            path: node.path.clone(),
            line: node.line,
            name: node.name.clone(),
        });
    }
    response.hovered().then(|| node.id.clone())
}

fn paint_fitted_label(
    ui: &egui::Ui,
    center_x: f32,
    top: f32,
    max_width: f32,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let mut job = egui::text::LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: max_width.max(8.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        },
        ..Default::default()
    };
    job.append(text, 0.0, egui::TextFormat::simple(font, color));
    let galley = ui.painter().layout_job(job);
    let x = center_x - galley.rect.width() * 0.5;
    ui.painter().galley(egui::pos2(x, top), galley, color);
}

fn tone_color(color: egui::Color32, tone: PathTone) -> egui::Color32 {
    match tone {
        PathTone::Normal => color,
        PathTone::Bright => {
            let lift = |channel: u8| ((u16::from(channel) * 2 + 255) / 3) as u8;
            egui::Color32::from_rgb(lift(color.r()), lift(color.g()), lift(color.b()))
        }
        PathTone::Dim => egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
    }
}

fn show_tree(
    ui: &mut egui::Ui,
    node: &TreeNode,
    depth: usize,
    selected: Option<&str>,
    cmds: &mut Vec<Cmd>,
) {
    for child in &node.children {
        if child.is_dir {
            egui::CollapsingHeader::new(&child.name)
                .id_salt(&child.rel)
                .default_open(depth == 0)
                .show(ui, |ui| show_tree(ui, child, depth + 1, selected, cmds));
        } else {
            let on = selected == Some(child.rel.as_str());
            if ui.selectable_label(on, &child.name).clicked() {
                cmds.push(Cmd::File {
                    path: child.rel.clone(),
                    new_tab: file_click_opens_new_tab(ctrl_or_cmd(ui)),
                });
            }
        }
    }
}

fn selected_path(session: &Session) -> Option<&str> {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => Some(path.as_str()),
        Center::None => None,
    }
}

fn change_label(file: &ChangedFile) -> String {
    let mark = file.status.chars().next().unwrap_or('?');
    match &file.old_path {
        Some(old) => format!("{mark}  {old} -> {}", file.path),
        None => format!("{mark}  {}", file.path),
    }
}

fn change_job(ui: &egui::Ui, label: &str, stat: FileStat) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font_id = egui::FontId::new(
        egui::TextStyle::Body.resolve(ui.style()).size,
        egui::FontFamily::Monospace,
    );
    let format = |color: egui::Color32| egui::TextFormat {
        font_id: font_id.clone(),
        color,
        ..Default::default()
    };
    job.append(label, 0.0, format(egui::Color32::PLACEHOLDER));
    match stat.list_mark() {
        Some(FileListMark::Counts { added, removed }) => {
            job.append(&format!("  {added}"), 0.0, format(added_count_color(ui)));
            job.append(&format!(" {removed}"), 0.0, format(removed_count_color(ui)));
        }
        Some(FileListMark::Marker(marker)) => {
            job.append(
                &format!("  {marker}"),
                0.0,
                format(ui.visuals().weak_text_color()),
            );
        }
        None => {}
    }
    job
}

fn added_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(126, 231, 135)
    } else {
        egui::Color32::from_rgb(15, 122, 55)
    }
}

fn removed_count_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(255, 123, 114)
    } else {
        egui::Color32::from_rgb(207, 34, 46)
    }
}

fn empty_cursor(name: &str, file: &str, pending_index: bool) -> CursorInfo {
    CursorInfo {
        query: name.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: file.to_owned(),
        pending_index,
    }
}

fn browse_start(text: &str) -> PathBuf {
    let entered = PathBuf::from(text.trim());
    if entered.is_dir() {
        entered
    } else if let Some(parent) = entered.parent().filter(|path| path.is_dir()) {
        parent.to_path_buf()
    } else {
        home_dir()
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn child_dirs(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    let entries = std::fs::read_dir(path).map_err(|err| err.to_string())?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        dirs.push(path);
        if dirs.len() >= 400 {
            break;
        }
    }
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    Ok(dirs)
}

struct ColumnWidths {
    left: f32,
    center: f32,
    right: f32,
}

struct ColumnRects {
    left: egui::Rect,
    center: egui::Rect,
    right: egui::Rect,
}

/// Partition the area under the top bar into three columns that share edges and do not overlap.
fn column_widths(
    total: f32,
    left_pref: f32,
    explain_pref: f32,
    expanded: bool,
    explain_open: bool,
) -> ColumnWidths {
    let total = total.max(0.0);
    if explain_open && expanded {
        return ColumnWidths {
            left: 0.0,
            center: 0.0,
            right: total,
        };
    }
    let mut left = left_pref.clamp(LEFT_MIN, LEFT_MAX);
    let mut right = if explain_open {
        explain_pref.max(EXPLAIN_MIN)
    } else {
        EXPLAIN_COLLAPSED.min(total)
    };
    let mut center = (total - left - right).max(0.0);
    if explain_open && center < CENTER_MIN {
        let need = CENTER_MIN - center;
        let from_right = need.min((right - EXPLAIN_MIN).max(0.0));
        right -= from_right;
        center += from_right;
        let from_left = (CENTER_MIN - center).min((left - LEFT_MIN).max(0.0));
        left -= from_left;
        center += from_left;
    }
    fit_columns(total, false, &mut left, &mut center, &mut right);
    ColumnWidths {
        left,
        center,
        right,
    }
}

fn clamp_width(value: f32, min: f32, max: f32) -> f32 {
    if max < min {
        value.min(min).max(0.0)
    } else {
        value.clamp(min, max)
    }
}

fn fit_columns(
    total: f32,
    extra_to_explain: bool,
    left: &mut f32,
    center: &mut f32,
    right: &mut f32,
) {
    *left = left.max(0.0);
    *center = center.max(0.0);
    *right = right.max(0.0);
    let sum = *left + *center + *right;
    if sum > total {
        let mut overflow = sum - total;
        let take = overflow.min(*center);
        *center -= take;
        overflow -= take;
        let take = overflow.min(*right);
        *right -= take;
        overflow -= take;
        *left = (*left - overflow).max(0.0);
    }
    let sum = *left + *center + *right;
    if sum < total {
        if extra_to_explain {
            *right += total - sum;
        } else {
            *center += total - sum;
        }
    }
}

#[cfg(test)]
fn areas_overlap(left: egui::Rect, right: egui::Rect) -> bool {
    left.left() < right.right()
        && right.left() < left.right()
        && left.top() < right.bottom()
        && right.top() < left.bottom()
}

fn column_rects(area: egui::Rect, widths: ColumnWidths) -> ColumnRects {
    let left_right = (area.left() + widths.left).min(area.right());
    let from_center = (left_right + widths.center).min(area.right());
    let from_right = (area.right() - widths.right).max(left_right);
    let center_right = from_center.min(from_right).max(left_right);
    let left = egui::Rect::from_min_max(area.left_top(), egui::pos2(left_right, area.bottom()));
    let center = egui::Rect::from_min_max(
        egui::pos2(left_right, area.top()),
        egui::pos2(center_right, area.bottom()),
    );
    let right = egui::Rect::from_min_max(egui::pos2(center_right, area.top()), area.right_bottom());
    ColumnRects {
        left,
        center,
        right,
    }
}

fn column_ui(parent: &mut egui::Ui, rect: egui::Rect, id: &str, body: impl FnOnce(&mut egui::Ui)) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let mut child = parent.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    body(&mut child);
}

fn handle_rect(x: f32, area: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(x - 3.0, area.top()),
        egui::pos2(x + 3.0, area.bottom()),
    )
}

fn column_drag(ui: &mut egui::Ui, id: &str, rect: egui::Rect) -> Option<f32> {
    let response = ui.interact(rect, egui::Id::unique(id), egui::Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        response.interact_pointer_pos().map(|pos| pos.x)
    } else {
        None
    }
}

/// Headings Explain draws. The symbol list is not one of them.
fn explain_section_titles(has_call_path: bool) -> &'static [&'static str] {
    if has_call_path {
        &[]
    } else {
        &["Under cursor"]
    }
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

/// A jump that starts in the diff asks for a diff of the target file.
fn jump_load(from_diff: bool, path: &str, line: u32, name: &str) -> JumpLoad {
    if from_diff {
        JumpLoad::Diff {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
            context: JUMP_DIFF_CONTEXT,
        }
    } else {
        JumpLoad::File {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
        }
    }
}

fn diff_row_for_line(parsed: &ParsedDiff, line: u32, mode: DiffMode) -> Option<u32> {
    let index = if mode == DiffMode::Split {
        parsed
            .rows
            .iter()
            .position(|row| row.right_no == Some(line))
            .or_else(|| parsed.rows.iter().position(|row| row.left_no == Some(line)))
    } else {
        parsed
            .lines
            .iter()
            .position(|row| row.new_no == Some(line))
            .or_else(|| parsed.lines.iter().position(|row| row.old_no == Some(line)))
    }?;
    u32::try_from(index)
        .ok()
        .map(|index| index.saturating_add(1))
}

fn jump_caret(
    parsed: &ParsedDiff,
    mode: DiffMode,
    row: usize,
    name: &str,
    span: Option<(usize, usize)>,
) -> CodeSelection {
    let place = |text: &str, side: u8| match span {
        Some((start, end)) => span_selection(text, start, end, row, side),
        None => caret_on(text, name, row, side),
    };
    if mode == DiffMode::Split {
        let data = parsed.rows.get(row);
        let right = data.and_then(|row| row.right_text.as_deref()).unwrap_or("");
        let left = data.and_then(|row| row.left_text.as_deref()).unwrap_or("");
        if name_span(right, name).is_some() {
            place(right, 1)
        } else {
            place(left, 0)
        }
    } else {
        let text = parsed
            .lines
            .get(row)
            .map(|line| line.text.as_str())
            .unwrap_or("");
        place(text, 0)
    }
}

fn span_selection(text: &str, start: usize, end: usize, row: usize, side: u8) -> CodeSelection {
    let count = text.chars().count();
    let start = start.min(count);
    let end = end.min(count).max(start);
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    }
}

fn caret_on(text: &str, name: &str, row: usize, side: u8) -> CodeSelection {
    let (start, end) = name_span(text, name).unwrap_or((0, 0));
    CodeSelection {
        anchor: TextLoc { row, col: start },
        head: TextLoc { row, col: end },
        side,
        dragging: false,
    }
}

fn dragged_split_ratio(area_left: f32, area_width: f32, pointer_x: f32) -> f32 {
    if area_width <= 1.0 {
        return 0.5;
    }
    ((pointer_x - area_left) / area_width).clamp(0.15, 0.85)
}

fn split_left_width(inner: f32, ratio: f32) -> f32 {
    if inner <= 96.0 {
        return inner * 0.5;
    }
    (inner * ratio).clamp(48.0, inner - 48.0)
}

fn ensure_jump_diff(root: &Path, review: &str, path: &str, raw: &str) -> String {
    let parsed = crate::diff::parse_unified(raw);
    let has_text = parsed.lines.iter().any(|line| line.kind != LineKind::Hunk);
    if parsed.binary || has_text {
        return raw.to_owned();
    }
    if let Some(text) = crate::git::show_blob(root, review, path) {
        return crate::git::identical_unified(&text);
    }
    raw.to_owned()
}

fn jump_pulse(jump: Option<&JumpMotion>, now: f64) -> f32 {
    let Some(jump) = jump else {
        return 0.0;
    };
    let duration = f64::from(jump.duration).max(0.001);
    let t = ((now - jump.started) / duration).clamp(0.0, 1.0) as f32;
    (t * std::f32::consts::PI).sin()
}

fn install_icon_fonts(ctx: &egui::Context) {
    let mut definitions = egui::FontDefinitions::default();
    let fallback_fonts: Vec<String> = definitions.font_data.keys().cloned().collect();
    for font in fonts() {
        definitions.font_data.insert(
            font.family.to_string(),
            std::sync::Arc::new(egui::FontData::from_static(font.bytes)),
        );
        let family = definitions
            .families
            .entry(egui::FontFamily::Name(font.family.into()))
            .or_default();
        family.insert(0, font.family.to_string());
        for fallback in &fallback_fonts {
            if fallback != font.family {
                family.push(fallback.clone());
            }
        }
    }
    ctx.set_fonts(definitions);
}

fn icon_button(ui: &mut egui::Ui, name: &str, tip: &str) -> egui::Response {
    match phosphor_icon(name) {
        Some((glyph, font)) => ui
            .add(egui::Button::new(
                egui::RichText::new(glyph.to_string()).font(font),
            ))
            .on_hover_text(tip),
        None => ui.button(name).on_hover_text(tip),
    }
}

fn phosphor_icon(name: &str) -> Option<(char, egui::FontId)> {
    let icon = try_icon(Pack::Phosphor, name, Style::Regular, Size::Regular).ok()?;
    let glyph = char::from_u32(icon.codepoint)?;
    Some((
        glyph,
        egui::FontId::new(16.0, egui::FontFamily::Name(icon.family.into())),
    ))
}

fn path_icon(index: usize) -> Option<(char, egui::FontId)> {
    let name = PATH_ICON_NAMES[index % PATH_ICON_NAMES.len()];
    phosphor_icon(name)
}

fn anchored_underline(token: egui::Rect) -> [egui::Pos2; 2] {
    [
        egui::pos2(token.left(), token.bottom() - 1.0),
        egui::pos2(token.right(), token.bottom() - 1.0),
    ]
}

/// The toolbar stays open across the gap, so the anchored name stays underlined.
fn toolbar_underline_name(name: Option<&str>, toolbar_open: bool) -> Option<String> {
    if toolbar_open {
        name.map(str::to_owned)
    } else {
        None
    }
}

fn advance_edge<'a>(
    cursor: &mut Option<EdgeCursor>,
    from: &str,
    to: &str,
    sites: &'a [crate::symbols::LocatedCall],
) -> Option<&'a crate::symbols::LocatedCall> {
    if sites.is_empty() {
        return None;
    }
    let index = match cursor {
        Some(current) if current.from == from && current.to == to => current.next % sites.len(),
        _ => 0,
    };
    *cursor = Some(EdgeCursor {
        from: from.to_owned(),
        to: to.to_owned(),
        next: index + 1,
    });
    sites.get(index)
}

fn node_screen_rect(origin: egui::Pos2, node: &PlacedNode) -> egui::Rect {
    egui::Rect::from_min_size(
        origin + egui::vec2(node.x, node.y),
        egui::vec2(node.w, node.h),
    )
}

fn point_near_polyline(points: &[(f32, f32)], x: f32, y: f32, pad: f32) -> bool {
    points
        .windows(2)
        .any(|pair| dist_to_segment(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1) <= pad)
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len2 = abx * abx + aby * aby;
    if len2 <= f32::EPSILON {
        return ((px - ax) * (px - ax) + (py - ay) * (py - ay)).sqrt();
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0);
    let qx = ax + abx * t;
    let qy = ay + aby * t;
    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
}

fn name_span(text: &str, name: &str) -> Option<(usize, usize)> {
    if name.is_empty() {
        return None;
    }
    scan_ident_slice(text, 0)
        .into_iter()
        .find(|(found, _, _)| found == name)
        .map(|(_, start, end)| (start, end))
}

fn selection_nonempty(selection: Option<CodeSelection>) -> bool {
    selection.is_some_and(|selection| selection.anchor != selection.head)
}

#[cfg(test)]
mod tests {
    use super::TextLoc;
    use super::bridge_rect;
    use super::hover_region;
    use super::range_text;

    #[test]
    fn hover_region_covers_gap_between_symbol_and_toolbar() {
        let symbol = egui::Rect::from_min_max(egui::pos2(40.0, 80.0), egui::pos2(90.0, 96.0));
        let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
        // Mid-gap, and under the wide toolbar but not above the narrow token.
        // Farther than HOVER_PAD from either rect, so a pad around one rect is not enough.
        let gap = egui::pos2(50.0, 72.0);
        let wide_gap = egui::pos2(180.0, 72.0);
        assert!(!symbol.contains(gap));
        assert!(!toolbar.contains(gap));
        assert!(!symbol.expand(super::HOVER_PAD).contains(gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(gap));
        assert!(!symbol.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(!toolbar.expand(super::HOVER_PAD).contains(wide_gap));
        assert!(bridge_rect(symbol, toolbar).contains(gap));
        assert!(bridge_rect(symbol, toolbar).contains(wide_gap));
        let region = hover_region(symbol, toolbar);
        assert!(region.contains(gap));
        assert!(region.contains(wide_gap));
        assert!(region.contains(symbol.center()));
        assert!(region.contains(toolbar.center()));
        assert!(!region.contains(egui::pos2(400.0, 72.0)));

        let below = egui::Rect::from_min_max(egui::pos2(40.0, 120.0), egui::pos2(220.0, 144.0));
        let gap_below = egui::pos2(60.0, 108.0);
        assert!(!symbol.contains(gap_below));
        assert!(!below.contains(gap_below));
        assert!(hover_region(symbol, below).contains(gap_below));
    }

    #[test]
    fn modifier_underline_is_only_the_hovered_symbol() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("reviewable-ui-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/far.rs"), "fn message() {}\n").unwrap();
        std::fs::write(
            dir.join("src/near.rs"),
            "\
fn greet() {
    let message = 1;
    let _ = message + greet();
}
",
        )
        .unwrap();
        let index = crate::symbols::index_repo(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let line = "    let _ = message + greet();";
        let names = |hovered: Option<&str>| {
            super::hovered_underline_names(line, &[], &index, "src/near.rs", 3, hovered)
        };
        assert_eq!(names(Some("message")), vec!["message".to_owned()]);
        assert_eq!(names(Some("greet")), vec!["greet".to_owned()]);
        assert!(names(None).is_empty());
        assert!(names(Some("let")).is_empty());
        assert!(names(Some("plain")).is_empty());
    }

    #[test]
    fn fullscreen_covers_the_file_column() {
        let total = 1680.0;
        let full = super::column_widths(total, 280.0, 360.0, true, true);
        assert!(full.left < 1.0);
        assert!(full.center < 1.0);
        assert!((full.right - total).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::column_rects(area, full);
        assert!(rects.right.left() <= area.left() + 0.5);
        assert!(rects.right.right() >= area.right() - 0.5);
        assert!(!super::areas_overlap(rects.left, rects.right));
        let normal = super::column_widths(total, 280.0, 900.0, false, true);
        assert!(normal.right > 420.0);
        assert!(normal.center >= super::CENTER_MIN - 0.5);
        assert!(normal.left > 1.0);
    }

    #[test]
    fn double_click_inside_show_cursor_selects_that_word_only() {
        let text = "self.show_cursor(";
        let inside = text.find("show_cursor").unwrap() + 2;
        let selection = super::word_selection(text, inside, 0, 0).unwrap();
        assert!(!selection.dragging);
        assert_eq!(
            super::range_text(&[text], selection.anchor, selection.head),
            "show_cursor"
        );
        let self_word = super::word_selection(text, 1, 0, 0).unwrap();
        assert_eq!(
            super::range_text(&[text], self_word.anchor, self_word.head),
            "self"
        );
        assert!(super::word_selection(text, text.find('.').unwrap(), 0, 0).is_none());
        assert!(super::word_selection(text, text.find('(').unwrap(), 0, 0).is_none());
        let unicode = "名前_2";
        let wide = super::word_selection(unicode, 1, 0, 0).unwrap();
        assert_eq!(
            super::range_text(&[unicode], wide.anchor, wide.head),
            "名前_2"
        );
        assert!(!super::pointer_wants_jump(true, true));
        assert!(super::pointer_wants_jump(true, false));
        assert!(!super::pointer_wants_jump(false, true));
    }

    #[test]
    fn toolbar_underline_stays_on_the_anchored_symbol() {
        let token = egui::Rect::from_min_max(egui::pos2(100.0, 80.0), egui::pos2(180.0, 98.0));
        let bar = egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(280.0, 64.0));
        let gap = egui::pos2(140.0, 72.0);
        assert!(super::hover_region(token, bar).contains(gap));
        assert!(super::hover_region(token, bar).contains(bar.center()));
        assert_eq!(
            super::toolbar_underline_name(Some("show_cursor"), true).as_deref(),
            Some("show_cursor")
        );
        assert!(super::toolbar_underline_name(Some("show_cursor"), false).is_none());
        let segment = super::anchored_underline(token);
        assert!((segment[0].x - token.left()).abs() < 0.1);
        assert!((segment[1].x - token.right()).abs() < 0.1);
        assert!((segment[0].y - (token.bottom() - 1.0)).abs() < 0.1);
        assert!(segment[0].y > gap.y);
    }

    #[test]
    fn edge_and_arrow_share_one_cycle() {
        let sites = vec![
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 40,
                start_col: 4,
                end_col: 20,
                text: "self.show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
            },
            crate::symbols::LocatedCall {
                path: "src/ui.rs".to_owned(),
                line: 41,
                start_col: 4,
                end_col: 22,
                text: "Type::show_cursor(".to_owned(),
                callee: "show_cursor".to_owned(),
            },
        ];
        let mut cursor = None;
        let first = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let second = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        let wrapped = super::advance_edge(&mut cursor, "caller", "callee", &sites)
            .unwrap()
            .text
            .clone();
        assert_eq!(first, "self.show_cursor(");
        assert_eq!(second, "Type::show_cursor(");
        assert_eq!(wrapped, first);
        let line = "    self.show_cursor(name);";
        let selection = super::span_selection(line, 4, 21, 0, 0);
        assert_eq!(
            super::range_text(&[line], selection.anchor, selection.head),
            "self.show_cursor("
        );
        match super::jump_load(true, "src/ui.rs", 40, "show_cursor") {
            super::JumpLoad::Diff { path, line, .. } => {
                assert_eq!(path, "src/ui.rs");
                assert_eq!(line, 40);
            }
            super::JumpLoad::File { .. } => panic!("a call site opened from a diff stays a diff"),
        }
    }

    #[test]
    fn explain_has_no_symbols_in_this_file_section() {
        for has_path in [false, true] {
            let titles = super::explain_section_titles(has_path);
            assert!(titles.iter().all(|title| *title != "Symbols in this file"));
        }
    }

    #[test]
    fn diff_origin_jump_asks_for_a_diff() {
        match super::jump_load(true, "src/lib.rs", 12, "added") {
            super::JumpLoad::Diff {
                path,
                line,
                name,
                context,
            } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 12);
                assert_eq!(name, "added");
                assert_eq!(context, super::JUMP_DIFF_CONTEXT);
            }
            super::JumpLoad::File { .. } => panic!("a diff jump must ask for a diff"),
        }
        match super::jump_load(false, "src/lib.rs", 4, "kept") {
            super::JumpLoad::File { path, line, name } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 4);
                assert_eq!(name, "kept");
            }
            super::JumpLoad::Diff { .. } => panic!("a file jump stays in the file"),
        }
        let parsed = crate::diff::parse_unified("@@ -1,1 +1,2 @@\n kept\n+fn added() {}\n");
        assert_eq!(
            super::diff_row_for_line(&parsed, 2, super::DiffMode::Unified),
            Some(2)
        );
    }

    #[test]
    fn divider_ratio_changes_when_dragged() {
        let start = 0.5;
        let next = super::dragged_split_ratio(100.0, 400.0, 400.0);
        assert!((next - 0.75).abs() < 0.001);
        assert!(next != start);
        assert!((super::dragged_split_ratio(100.0, 400.0, 0.0) - 0.15).abs() < 0.001);
        assert!((super::dragged_split_ratio(100.0, 400.0, 10_000.0) - 0.85).abs() < 0.001);
    }

    #[test]
    fn copy_text_matches_the_source_range() {
        let lines = [
            "fn compare(left: &str, right: &str) {",
            "    reload_compare();",
            "}",
        ];
        let anchor = TextLoc { row: 1, col: 4 };
        let head = TextLoc { row: 1, col: 18 };
        assert_eq!(range_text(&lines, anchor, head), "reload_compare");
        assert_eq!(
            range_text(
                &lines,
                TextLoc { row: 0, col: 3 },
                TextLoc { row: 1, col: 4 }
            ),
            "compare(left: &str, right: &str) {\n    "
        );
        assert_eq!(range_text(&lines, anchor, anchor), "");
    }

    #[test]
    fn path_row_icons_resolve() {
        for (index, name) in super::PATH_ICON_NAMES.iter().enumerate() {
            let icon = iconflow::try_icon(
                iconflow::Pack::Phosphor,
                name,
                iconflow::Style::Regular,
                iconflow::Size::Regular,
            )
            .unwrap_or_else(|err| panic!("{name}: {err}"));
            assert!(char::from_u32(icon.codepoint).is_some());
            let painted = super::path_icon(index).unwrap();
            assert_eq!(painted.0, char::from_u32(icon.codepoint).unwrap());
        }
    }

    #[test]
    fn drag_maps_to_source_range() {
        let lines = ["fn greet() {", "    hello()", "}"];
        let press = TextLoc { row: 0, col: 3 };
        let release = TextLoc { row: 1, col: 9 };
        assert_eq!(range_text(&lines, press, release), "greet() {\n    hello");
        assert_eq!(range_text(&lines, release, press), "greet() {\n    hello");
        assert_eq!(range_text(&lines, press, press), "");
        let one = ["let message = greet(\"ada\");"];
        assert_eq!(
            range_text(
                &one,
                TextLoc { row: 0, col: 14 },
                TextLoc { row: 0, col: 19 }
            ),
            "greet"
        );
    }
}
