//! Three-pane review shell: changes, diff, and a local explanation.

use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use crate::diff::DiffLine;
use crate::diff::LineKind;
use crate::diff::ParsedDiff;
use crate::diff::SplitRow;
use crate::git::ChangedFile;
use crate::git::TreeNode;
use crate::symbols::CallPath;
use crate::symbols::Symbol;
use crate::symbols::SymbolIndex;

const ROW_H: f32 = 18.0;
const GUTTER_W: f32 = 68.0;
const CODE_SIZE: f32 = 13.0;

pub struct ReviewApp {
    path_input: String,
    session: Option<Session>,
    error: Option<String>,
    side_tab: SideTab,
    diff_mode: DiffMode,
    explain_open: bool,
    picker: Option<PathBuf>,
    hover: Option<Hover>,
    hover_alive: bool,
    toolbar_hovered: bool,
    index_wait: Option<IndexWait>,
    generation: u64,
    styled: bool,
}

struct IndexWait {
    generation: u64,
    rx: mpsc::Receiver<(u64, SymbolIndex)>,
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
    highlight_line: Option<u32>,
    scroll_line: Option<u32>,
}

enum Center {
    None,
    Diff {
        path: String,
        parsed: ParsedDiff,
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
    anchor: egui::Pos2,
}

struct IdentHit {
    name: String,
    file: String,
    line: Option<u32>,
    anchor: egui::Pos2,
    jump: bool,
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
    Change(String),
    File(String),
    Focus {
        name: String,
        file: String,
        line: Option<u32>,
    },
    Goto {
        name: String,
        file: String,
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
            picker: None,
            hover: None,
            hover_alive: false,
            toolbar_hovered: false,
            index_wait: None,
            generation: 0,
            styled: false,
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
            highlight_line: None,
            scroll_line: None,
        });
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
        let Some(session) = &self.session else {
            return;
        };
        let root = session.root.clone();
        let base = session.base_branch.clone();
        let review = session.review_branch.clone();
        let three_dot = session.three_dot;
        match crate::git::file_diff(&root, &base, &review, path, three_dot) {
            Ok(text) => {
                let parsed = crate::diff::parse_unified(&text);
                if let Some(session) = &mut self.session {
                    session.center = Center::Diff {
                        path: path.to_owned(),
                        parsed,
                    };
                    session.highlight_line = None;
                    session.scroll_line = None;
                }
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn show_file(&mut self, rel: &str, scroll_to: Option<u32>) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        match crate::git::read_worktree_file(&root, rel) {
            Ok(loaded) => {
                if let Some(session) = &mut self.session {
                    session.center = Center::File {
                        path: rel.to_owned(),
                        lines: loaded.lines,
                        truncated: loaded.truncated,
                    };
                    session.highlight_line = scroll_to;
                    session.scroll_line = scroll_to;
                }
                self.error = None;
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn cursor_from(&self, name: &str, file: &str, line: Option<u32>) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, file, false);
        };
        if !session.index_ready {
            return empty_cursor(name, file, true);
        }
        let resolved = session.index.resolve(name, file);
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
            Cmd::Change(path) => self.show_diff(&path),
            Cmd::File(path) => self.show_file(&path, None),
            Cmd::Focus { name, file, line } => {
                let info = self.cursor_from(&name, &file, line);
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
            }
            Cmd::Goto { name, file } => {
                let info = self.cursor_from(&name, &file, None);
                let dest = info
                    .best
                    .as_ref()
                    .map(|symbol| (symbol.path.clone(), symbol.start_line));
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
                if let Some((path, line)) = dest {
                    self.show_file(&path, Some(line));
                }
            }
            Cmd::CallPath(name) => self.store_call_path(&name),
            Cmd::OpenSymbol { path, line, name } => {
                self.show_file(&path, Some(line));
                let info = self.cursor_from(&name, &path, Some(line));
                if let Some(session) = &mut self.session {
                    session.cursor = Some(info);
                }
            }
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
        }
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
            if ui
                .selectable_label(on, egui::RichText::new(label).monospace())
                .clicked()
            {
                cmds.push(Cmd::Change(file.path.clone()));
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

    fn explain(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Explain").strong());
            if ui.button("Hide").clicked() {
                self.explain_open = false;
            }
        });
        ui.label("Local structure from Tree-sitter. Not an LLM.");
        egui::ScrollArea::vertical()
            .id_salt("explain-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(session) = &self.session else {
                    ui.label("Open a repository to see structure.");
                    return;
                };
                if session.index_ready {
                    let mut status = format!(
                        "Indexed {} files, {} symbols.",
                        session.index.files_indexed,
                        session.index.symbols.len()
                    );
                    if session.index.truncated {
                        status.push_str(" Scan stopped early so a large tree stays responsive.");
                    }
                    if session.index.files_skipped > 0 {
                        status
                            .push_str(&format!(" Skipped {} files.", session.index.files_skipped));
                    }
                    ui.label(status);
                } else {
                    ui.label("Indexing the working tree…");
                }
                ui.separator();
                ui.label(egui::RichText::new("Under cursor").strong());
                match &session.cursor {
                    None => {
                        ui.label(
                            "Hover an identifier. Ctrl+click or Cmd+click jumps to a definition.",
                        );
                    }
                    Some(cursor) if cursor.pending_index => {
                        ui.label("Indexing the working tree…");
                    }
                    Some(cursor) => show_cursor(ui, cursor, cmds),
                }
                if let Some(path) = &session.call_path {
                    ui.separator();
                    show_call_path(ui, path);
                }
                ui.separator();
                ui.label(egui::RichText::new("Symbols in this file").strong());
                let Some(file) = selected_path(session) else {
                    ui.label("No file open.");
                    return;
                };
                let symbols = session.index.in_file(file);
                if symbols.is_empty() {
                    ui.label("No indexed symbols in this file.");
                    return;
                }
                let extra = symbols.len().saturating_sub(80);
                for symbol in symbols.into_iter().take(80) {
                    let label = format!(
                        "{} {}  {}:{}",
                        symbol.kind, symbol.name, symbol.start_line, symbol.end_line
                    );
                    if ui.button(label).clicked() {
                        cmds.push(Cmd::OpenSymbol {
                            path: symbol.path.clone(),
                            line: symbol.start_line,
                            name: symbol.name.clone(),
                        });
                    }
                }
                if extra > 0 {
                    ui.label(format!("{extra} more symbols not listed."));
                }
            });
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

    fn toolbar(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        let Some(hover) = self.hover.clone() else {
            return;
        };
        let shown = egui::Area::new(egui::Id::unique("ident-toolbar"))
            .order(egui::Order::Foreground)
            .fixed_pos(hover.anchor + egui::vec2(12.0, 28.0))
            .pivot(egui::Align2::LEFT_BOTTOM)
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
        let inside = ctx.input(|input| {
            input
                .pointer
                .hover_pos()
                .is_some_and(|pos| shown.response.rect.contains(pos))
        });
        if inside {
            self.toolbar_hovered = true;
        }
    }
}

impl eframe::App for ReviewApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_index(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.styled {
            ui.ctx().set_visuals(egui::Visuals::dark());
            self.styled = true;
        }
        self.hover_alive = false;
        self.toolbar_hovered = false;
        let scroll_line = self.session.as_mut().and_then(|session| {
            if matches!(session.center, Center::File { .. }) {
                session.scroll_line.take()
            } else {
                None
            }
        });
        let mut cmds = Vec::new();
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &mut cmds));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("files")
            .resizable(true)
            .default_size(280.0)
            .min_size(180.0)
            .max_size(520.0)
            .show(ui, |ui| self.sidebar(ui, &mut cmds));
        if self.explain_open {
            egui::Panel::right("explain")
                .resizable(true)
                .default_size(360.0)
                .min_size(240.0)
                .max_size(680.0)
                .show(ui, |ui| self.explain(ui, &mut cmds));
        } else {
            egui::Panel::right("explain-collapsed")
                .exact_size(36.0)
                .resizable(false)
                .show(ui, |ui| {
                    if ui.button("›").on_hover_text("Show explain").clicked() {
                        self.explain_open = true;
                    }
                });
        }
        let mut mode = self.diff_mode;
        let mut hit = None;
        egui::CentralPanel::default().show(ui, |ui| {
            hit = paint_center(ui, self.session.as_ref(), &mut mode, scroll_line);
        });
        self.diff_mode = mode;
        if let Some(hit) = hit {
            self.hover = Some(Hover {
                name: hit.name.clone(),
                anchor: hit.anchor,
            });
            self.hover_alive = true;
            if hit.jump {
                cmds.push(Cmd::Goto {
                    name: hit.name,
                    file: hit.file,
                });
            } else {
                cmds.push(Cmd::Focus {
                    name: hit.name,
                    file: hit.file,
                    line: hit.line,
                });
            }
        }
        self.toolbar(ui.ctx(), &mut cmds);
        self.picker_window(ui.ctx(), &mut cmds);
        if !self.hover_alive && !self.toolbar_hovered {
            self.hover = None;
        }
        for cmd in cmds {
            self.apply(cmd);
        }
    }
}

fn paint_center(
    ui: &mut egui::Ui,
    session: Option<&Session>,
    mode: &mut DiffMode,
    scroll_line: Option<u32>,
) -> Option<IdentHit> {
    let Some(session) = session else {
        empty_state(ui);
        return None;
    };
    ui.horizontal_wrapped(|ui| match &session.center {
        Center::Diff { path, .. } => {
            ui.monospace(path);
            ui.label("diff");
            ui.selectable_value(mode, DiffMode::Unified, "Unified");
            ui.selectable_value(mode, DiffMode::Split, "Split");
        }
        Center::File {
            path, truncated, ..
        } => {
            ui.monospace(path);
            ui.label("working tree, read only");
            if *truncated {
                ui.label("first 1 MB");
            }
        }
        Center::None => {
            ui.label("No file selected");
        }
    });
    match &session.center {
        Center::None => {
            ui.label("Pick a changed file, or open one from the file list.");
            None
        }
        Center::Diff { parsed, .. }
            if parsed.binary || (parsed.lines.is_empty() && parsed.rows.is_empty()) =>
        {
            ui.label(
                parsed
                    .note
                    .clone()
                    .unwrap_or_else(|| "No text changes in this file.".to_owned()),
            );
            None
        }
        Center::Diff { path, parsed } => {
            if let Some(note) = &parsed.note {
                ui.label(note);
            }
            let split = *mode == DiffMode::Split;
            if split {
                ui.label("Base on the left. Change on the right.");
            }
            show_diff(ui, path, parsed, split, session.highlight_line)
        }
        Center::File { path, lines, .. } => {
            show_file(ui, path, lines, scroll_line, session.highlight_line)
        }
    }
}

fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    ui.label("Open a Git working tree.");
    ui.label("Pass a path to cargo run, type one above, or use Browse.");
    ui.monospace("cargo run -- path/to/repo");
}

fn show_diff(
    ui: &mut egui::Ui,
    path: &str,
    parsed: &ParsedDiff,
    split: bool,
    highlight: Option<u32>,
) -> Option<IdentHit> {
    let rows = if split {
        parsed.rows.len()
    } else {
        parsed.lines.len()
    };
    let salt = format!("diff:{path}:{split}");
    scroll_code(ui, &salt, rows, None, |ui, index, char_w| {
        if split {
            let row = &parsed.rows[index];
            if matches!(row.left_kind, Some(LineKind::Hunk)) {
                paint_row(ui, path, &hunk_span(row), char_w, highlight)
            } else {
                paint_row(ui, path, &split_spans(row), char_w, highlight)
            }
        } else {
            let line = &parsed.lines[index];
            paint_row(ui, path, &unified_spans(line), char_w, highlight)
        }
    })
}

fn show_file(
    ui: &mut egui::Ui,
    path: &str,
    lines: &[String],
    scroll_line: Option<u32>,
    highlight: Option<u32>,
) -> Option<IdentHit> {
    let salt = format!("file:{path}");
    scroll_code(ui, &salt, lines.len(), scroll_line, |ui, index, char_w| {
        let line_no = u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1);
        let span = Span {
            kind: None,
            no: Some(line_no),
            text: lines[index].as_str(),
            nav_line: Some(line_no),
        };
        paint_row(ui, path, &[span], char_w, highlight)
    })
}

fn scroll_code(
    ui: &mut egui::Ui,
    salt: &str,
    rows: usize,
    scroll_line: Option<u32>,
    mut draw: impl FnMut(&mut egui::Ui, usize, f32) -> Option<IdentHit>,
) -> Option<IdentHit> {
    if rows == 0 {
        return None;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::both()
        .id_salt(salt)
        .auto_shrink([false, false]);
    if let Some(line) = scroll_line {
        let y = (line.saturating_sub(1) as f32) * ROW_H;
        area = area.vertical_scroll_offset((y - ROW_H * 4.0).max(0.0));
    }
    let char_w = char_width(ui);
    let mut hit = None;
    area.show_rows(ui, ROW_H, rows, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for index in range {
            if let Some(next) = draw(ui, index, char_w) {
                hit = Some(next);
            }
        }
    });
    hit
}

struct Span<'a> {
    kind: Option<LineKind>,
    no: Option<u32>,
    text: &'a str,
    nav_line: Option<u32>,
}

fn unified_spans(line: &DiffLine) -> [Span<'_>; 1] {
    [Span {
        kind: Some(line.kind),
        no: match line.kind {
            LineKind::Removed => line.old_no,
            LineKind::Added | LineKind::Context => line.new_no,
            LineKind::Hunk => None,
        },
        text: &line.text,
        nav_line: match line.kind {
            LineKind::Removed | LineKind::Hunk => None,
            LineKind::Added | LineKind::Context => line.new_no,
        },
    }]
}

fn split_spans(row: &SplitRow) -> [Span<'_>; 2] {
    [
        Span {
            kind: row.left_kind,
            no: row.left_no,
            text: row.left_text.as_deref().unwrap_or(""),
            nav_line: None,
        },
        Span {
            kind: row.right_kind,
            no: row.right_no,
            text: row.right_text.as_deref().unwrap_or(""),
            nav_line: match row.right_kind {
                Some(LineKind::Removed | LineKind::Hunk) | None => None,
                Some(LineKind::Added | LineKind::Context) => row.right_no,
            },
        },
    ]
}

fn paint_row(
    ui: &mut egui::Ui,
    file: &str,
    spans: &[Span<'_>],
    char_w: f32,
    highlight: Option<u32>,
) -> Option<IdentHit> {
    let min_each = if spans.len() <= 1 {
        ui.available_width()
    } else {
        ui.available_width() / spans.len() as f32
    };
    let widths: Vec<f32> = spans
        .iter()
        .map(|span| {
            let cols = span.text.chars().count() as f32;
            (GUTTER_W + cols * char_w + 12.0).max(min_each)
        })
        .collect();
    let total = widths
        .iter()
        .copied()
        .sum::<f32>()
        .max(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(total, ROW_H), egui::Sense::click());
    let font = egui::FontId::monospace(CODE_SIZE);
    let pointer = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos());
    let jump = response.clicked() && jump_modifiers(ui);
    let painter = ui.painter();
    let mut x = rect.left();
    let mut hit = None;
    for (span, width) in spans.iter().zip(widths) {
        let span_rect =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(width, ROW_H));
        let highlighted = highlight.is_some() && highlight == span.nav_line;
        let (bg, fg) = line_colors(span.kind, highlighted);
        if bg != egui::Color32::TRANSPARENT {
            painter.rect_filled(span_rect, 0.0, bg);
        }
        painter.text(
            egui::pos2(span_rect.left() + 4.0, span_rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            gutter_label(span.kind, span.no),
            font.clone(),
            egui::Color32::from_gray(145),
        );
        painter.text(
            egui::pos2(span_rect.left() + GUTTER_W, span_rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            span.text,
            font.clone(),
            fg,
        );
        if let Some(pos) = pointer
            && span_rect.contains(pos)
            && pos.x >= span_rect.left() + GUTTER_W
        {
            let text_x = span_rect.left() + GUTTER_W;
            let char_idx = ((pos.x - text_x) / char_w) as usize;
            if let Some(name) = ident_at(span.text, char_idx) {
                hit = Some(IdentHit {
                    name,
                    file: file.to_owned(),
                    line: span.nav_line,
                    anchor: pos,
                    jump,
                });
            }
        }
        x += width;
    }
    hit
}

fn hunk_span(row: &SplitRow) -> [Span<'_>; 1] {
    [Span {
        kind: Some(LineKind::Hunk),
        no: None,
        text: row.left_text.as_deref().unwrap_or(""),
        nav_line: None,
    }]
}

fn line_colors(kind: Option<LineKind>, highlight: bool) -> (egui::Color32, egui::Color32) {
    if highlight {
        return (
            egui::Color32::from_rgb(36, 64, 112),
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

fn char_width(ui: &egui::Ui) -> f32 {
    let galley = ui.painter().layout_no_wrap(
        "M".to_owned(),
        egui::FontId::monospace(CODE_SIZE),
        egui::Color32::WHITE,
    );
    galley.rect.width().max(1.0)
}

fn jump_modifiers(ui: &egui::Ui) -> bool {
    ui.input(|input| input.modifiers.ctrl || input.modifiers.command || input.modifiers.mac_cmd)
}

fn ident_at(text: &str, char_idx: usize) -> Option<String> {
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
    if is_keyword(&name) { None } else { Some(name) }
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

fn show_call_path(ui: &mut egui::Ui, path: &CallPath) {
    ui.label(egui::RichText::new("Textual call path").strong());
    ui.label(
        "A function is listed when its body contains name(. This is a textual match, not a typechecked call graph.",
    );
    if path.definitions > 1 {
        ui.label(format!(
            "{} definitions share the name {}. The chain is not tied to one of them.",
            path.definitions, path.target
        ));
    }
    if path.chains.is_empty() {
        ui.label(format!("No textual callers found for {}.", path.target));
        return;
    }
    for chain in &path.chains {
        let text = chain
            .iter()
            .map(|site| {
                if site.path.is_empty() || site.line == 0 {
                    site.name.clone()
                } else {
                    format!("{} ({}:{})", site.name, site.path, site.line)
                }
            })
            .collect::<Vec<_>>()
            .join(" -> ");
        ui.monospace(text);
    }
    if path.truncated {
        ui.label("Caller scan stopped early.");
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
                cmds.push(Cmd::File(child.rel.clone()));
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
