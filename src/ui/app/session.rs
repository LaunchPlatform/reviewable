//! Opening a repository, choosing branches, and loading diffs and files.

use std::path::Path;
use std::sync::mpsc;

use crate::diff::LineKind;
use crate::symbols::NameRole;
use crate::symbols::SymbolIndex;
use crate::ui::Center;
use crate::ui::CursorInfo;
use crate::ui::IndexWait;
use crate::ui::Session;

/// Path open in the center pane, if any.
pub(in crate::ui) fn selected_path(session: &Session) -> Option<&str> {
    match &session.center {
        Center::Diff { path, .. } | Center::File { path, .. } => Some(path.as_str()),
        Center::None => None,
    }
}

#[derive(Clone, Copy)]
pub(super) enum IndexStatus {
    Ready,
    Pending,
}

pub(super) fn empty_cursor(name: &str, file: &str, status: IndexStatus) -> CursorInfo {
    CursorInfo {
        query: name.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: file.to_owned(),
        pending_index: matches!(status, IndexStatus::Pending),
    }
}

pub(super) fn ensure_jump_diff(root: &Path, review: &str, path: &str, raw: &str) -> String {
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

impl crate::ui::ReviewApp {
    pub(super) fn open_input(&mut self) {
        let text = self.path_input.trim();
        if text.is_empty() {
            self.error = Some("Enter a path to a repository.".to_owned());
            return;
        }
        match crate::git::open_repo(Path::new(text)) {
            Ok(repo) => self.install_repo(repo),
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    pub(super) fn install_repo(&mut self, repo: crate::git::Repo) {
        self.cancel_analysis();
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
            self.note_flags.open = false;
            self.pins.clear();
        }
        self.session = Some(Session {
            root: root.clone(),
            branches: repo.branches,
            default_branch: repo.default_branch,
            review_branch: review.clone(),
            base_branch: base.clone(),
            review_oid: crate::git::commit_id(&root, &review).unwrap_or_default(),
            base_oid: crate::git::commit_id(&root, &base).unwrap_or_default(),
            three_dot,
            compare_note: note,
            changes,
            tree: repo.tree,
            tree_truncated: repo.tree_truncated,
            index: SymbolIndex::default(),
            index_ready: false,
            trust: crate::analysis::load_trust(&root),
            center: Center::None,
            explain: crate::ui::explain::ExplainPanes::default(),
            highlights: None,
            highlight_line: None,
            scroll_line: None,
            scroll_row: None,
            scroll_name: String::new(),
            land_name: String::new(),
        });
        self.tabs = crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank());
        self.selections = vec![None];
        self.gutter = None;
        self.occurrence = None;
        self.hunk_at = 0;
        self.draft = None;
        self.note_flags.draft_scroll = false;
        self.note_flags.draft_focus = false;
        self.error = compare_error;
        if let Some(path) = first_change {
            self.show_diff(&path);
        }
    }

    pub(super) fn set_review(&mut self, branch: String) {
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

    pub(super) fn set_base(&mut self, branch: String) {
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

    pub(super) fn reload_compare(&mut self) {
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
                    session.review_oid = crate::git::commit_id(&root, &review).unwrap_or_default();
                    session.base_oid = crate::git::commit_id(&root, &base).unwrap_or_default();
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

    pub(in crate::ui) fn show_diff(&mut self, path: &str) {
        self.open_diff(path, None, "", crate::git::FULL_FILE_CONTEXT);
    }

    pub(in crate::ui) fn show_diff_at(&mut self, path: &str, line: u32, name: &str, context: u32) {
        self.open_diff(path, Some(line), name, context);
    }

    pub(super) fn open_diff(
        &mut self,
        path: &str,
        scroll_to: Option<u32>,
        name: &str,
        context: u32,
    ) {
        let Some(session) = &self.session else {
            return;
        };
        let root = session.root.clone();
        let base = session.base_branch.clone();
        let review = session.review_branch.clone();
        let range = if session.three_dot {
            crate::git::DiffRange::ThreeDot
        } else {
            crate::git::DiffRange::TwoDot
        };
        let loaded = if context == crate::git::FULL_FILE_CONTEXT {
            crate::git::file_diff(&root, &base, &review, path, range)
        } else {
            crate::git::file_diff_with_context(&root, &base, &review, path, range, context)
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
                    session.scroll_row = None;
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

    pub(super) fn note_split_file(&mut self, path: &str) {
        if self.split_path != path {
            path.clone_into(&mut self.split_path);
            if !self.restoring {
                self.split_ratio = 0.5;
                self.divider_drag = false;
                self.split_divider = None;
                self.split_track = None;
            }
        }
    }

    pub(in crate::ui) fn show_file(&mut self, rel: &str, scroll_to: Option<u32>, name: &str) {
        let Some(root) = self.session.as_ref().map(|session| session.root.clone()) else {
            return;
        };
        match crate::worktree::read_worktree_file(&root, rel) {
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
                    session.scroll_row = None;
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

    pub(in crate::ui) fn diff_commit_oid(&self, side: u8) -> Option<String> {
        let session = self.session.as_ref()?;
        if !matches!(session.center, crate::ui::Center::Diff { .. }) {
            return None;
        }
        let oid = if self.diff_mode == crate::ui::DiffMode::Split && side == 0 {
            &session.base_oid
        } else {
            &session.review_oid
        };
        if oid.is_empty() {
            None
        } else {
            Some(oid.clone())
        }
    }

    pub(super) fn cursor_from(
        &self,
        name: &str,
        file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, file, IndexStatus::Ready);
        };
        if !session.index_ready {
            return empty_cursor(name, file, IndexStatus::Pending);
        }
        let resolved = session
            .index
            .resolve_at_column(name, file, line, column, role);
        let (best, alternatives) = match resolved {
            Some(item) if item.unique => (
                Some(item.best.clone()),
                item.alternatives.into_iter().cloned().collect(),
            ),
            Some(item) => {
                let mut all = vec![item.best.clone()];
                all.extend(item.alternatives.into_iter().cloned());
                (None, all)
            }
            None => (None, Vec::new()),
        };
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

    pub(super) fn cursor_pinned(&self, name: &str, path: &str, line: u32) -> CursorInfo {
        let Some(session) = &self.session else {
            return empty_cursor(name, path, IndexStatus::Ready);
        };
        if !session.index_ready {
            return empty_cursor(name, path, IndexStatus::Pending);
        }
        let Some(resolved) = session.index.pin(name, path, line) else {
            return self.cursor_from(name, path, Some(line), None, NameRole::Value);
        };
        let enclosing = session.index.enclosing_function(path, line).cloned();
        CursorInfo {
            query: name.to_owned(),
            best: Some(resolved.best.clone()),
            alternatives: resolved.alternatives.into_iter().cloned().collect(),
            enclosing,
            from_file: path.to_owned(),
            pending_index: false,
        }
    }
}
