//! Tabs and the jump history stored on each tab.

use super::Center;
use super::CodeSelection;
use super::DiffMode;
use super::JumpLoad;

/// A jump keeps the whole file, same as selecting the file from the change list.
pub(super) const JUMP_DIFF_CONTEXT: u32 = crate::git::FULL_FILE_CONTEXT;

#[derive(Clone, Copy)]
pub(super) enum JumpSource {
    Diff,
    File,
}

#[derive(Clone, Copy)]
pub(super) enum TabTarget {
    Current,
    NewTab,
}

#[derive(Clone, Copy)]
pub(super) enum RestoreScroll {
    Keep,
    Force,
}

/// A jump that starts in the diff asks for a diff of the target file.
pub(super) fn jump_load(source: JumpSource, path: &str, line: u32, name: &str) -> JumpLoad {
    match source {
        JumpSource::Diff => JumpLoad::Diff {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
            context: JUMP_DIFF_CONTEXT,
        },
        JumpSource::File => JumpLoad::File {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
        },
    }
}

impl super::ReviewApp {
    pub(super) fn capture(&self) -> crate::shell::ViewSnapshot {
        let Some(session) = &self.session else {
            return self.tabs.active().view.clone();
        };
        let (path, kind) = match &session.center {
            Center::None => (String::new(), crate::shell::ViewKind::None),
            Center::Diff { path, .. } => (path.clone(), crate::shell::ViewKind::Diff),
            Center::File { path, .. } => (path.clone(), crate::shell::ViewKind::File),
        };
        crate::shell::ViewSnapshot {
            path: path.clone(),
            kind,
            line: session.highlight_line.unwrap_or(0),
            name: session.land_name.clone(),
            review: session.diff_review.clone(),
            base: session.diff_base.clone(),
            compare: if session.history.selection.is_active() {
                crate::git::CompareKind::Commits
            } else {
                crate::git::CompareKind::Branches
            },
            split: self.diff_mode == DiffMode::Split,
            split_ratio: self.split_ratio,
            hunk_at: self.hunk_at,
            address: self.view_address(
                &path,
                session.highlight_line.unwrap_or(0),
                &session.land_name,
            ),
        }
    }

    pub(super) fn sync_tab(&mut self) {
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

    pub(super) fn jumped_view(
        &self,
        path: &str,
        line: u32,
        name: &str,
        source: JumpSource,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.capture();
        if view.path != path {
            view.split_ratio = 0.5;
        }
        path.clone_into(&mut view.path);
        view.kind = match source {
            JumpSource::Diff => crate::shell::ViewKind::Diff,
            JumpSource::File => crate::shell::ViewKind::File,
        };
        view.line = line;
        name.clone_into(&mut view.name);
        view.hunk_at = 0;
        view.address = self.view_address(path, line, name);
        view
    }

    fn view_address(&self, path: &str, line: u32, name: &str) -> String {
        if path.is_empty() {
            return String::new();
        }
        if !name.is_empty()
            && let Some(session) = &self.session
            && let Some(symbol) = session.index.symbols.iter().find(|symbol| {
                symbol.path == path && symbol.name == name && symbol.start_line == line
            })
        {
            return symbol.address.clone();
        }
        let commit = self.session.as_ref().and_then(|session| {
            let diff = matches!(session.center, super::Center::Diff { .. });
            if diff && !session.review_oid.is_empty() {
                Some(session.review_oid.as_str())
            } else {
                None
            }
        });
        if line == 0 {
            reviewable_model::line_span_address(commit.filter(|oid| !oid.is_empty()), path, 0, 0)
        } else {
            reviewable_model::line_address(commit.filter(|oid| !oid.is_empty()), path, line)
        }
    }

    pub(super) fn navigate(&mut self, dest: &crate::shell::ViewSnapshot, target: TabTarget) {
        self.sync_tab();
        match target {
            TabTarget::NewTab => {
                self.tabs.open_new(dest.clone());
                self.selections.push(None);
                self.restore(dest, None, RestoreScroll::Force);
            }
            TabTarget::Current => {
                self.tabs.record_jump(dest.clone());
                self.restore(dest, None, RestoreScroll::Force);
            }
        }
    }

    /// Record `dest` as the current visit. An exact match of the current entry is left as it is.
    pub(super) fn remember_visit(&mut self, dest: &crate::shell::ViewSnapshot) {
        self.sync_tab();
        if self.tabs.active().view.same_place(dest) {
            return;
        }
        self.navigate(dest, TabTarget::Current);
    }

    pub(super) fn restore(
        &mut self,
        view: &crate::shell::ViewSnapshot,
        selection: Option<CodeSelection>,
        scroll_mode: RestoreScroll,
    ) {
        let force_scroll = matches!(scroll_mode, RestoreScroll::Force);
        self.restoring = true;
        self.diff_mode = if view.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        self.split_ratio = view.split_ratio;
        self.split_path.clone_from(&view.path);
        self.hunk_at = view.hunk_at;
        self.jump_span = None;
        if self.session.is_some() {
            self.assign_compare(&view.base, &view.review, view.compare);
            let scroll = (force_scroll && view.line > 0).then_some(view.line);
            match view.kind {
                crate::shell::ViewKind::None => {
                    if let Some(session) = &mut self.session {
                        session.center = Center::None;
                        session.highlight_line = None;
                        session.scroll_line = None;
                        session.scroll_row = None;
                        session.land_name.clear();
                    }
                }
                crate::shell::ViewKind::Diff => {
                    if let Some(line) = scroll {
                        match jump_load(JumpSource::Diff, &view.path, line, &view.name) {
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
            self.code.view_key = super::text_view::view_key(session, self.diff_mode);
        }
        self.restoring = false;
    }

    pub(super) fn assign_compare(
        &mut self,
        base: &str,
        review: &str,
        compare: crate::git::CompareKind,
    ) {
        let same = self.session.as_ref().is_some_and(|session| {
            let current_kind = if session.history.selection.is_active() {
                crate::git::CompareKind::Commits
            } else {
                crate::git::CompareKind::Branches
            };
            current_kind == compare && session.diff_base == base && session.diff_review == review
        });
        if same {
            return;
        }
        let mut review_branch_changed = false;
        if let Some(session) = &mut self.session {
            base.clone_into(&mut session.diff_base);
            review.clone_into(&mut session.diff_review);
            match compare {
                crate::git::CompareKind::Branches => {
                    review_branch_changed = session.review_branch != review;
                    base.clone_into(&mut session.base_branch);
                    review.clone_into(&mut session.review_branch);
                    session.history.selection = super::commits::CommitSelection::None;
                }
                crate::git::CompareKind::Commits => {
                    session.history.selection = if crate::git::is_empty_tree(base) {
                        super::commits::CommitSelection::One {
                            oid: review.to_owned(),
                        }
                    } else {
                        super::commits::CommitSelection::Pair {
                            anchor_oid: review.to_owned(),
                            base_oid: base.to_owned(),
                            review_oid: review.to_owned(),
                        }
                    };
                }
            }
        }
        if review_branch_changed {
            self.reload_commits();
        }
        let (root, base, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (
                session.root.clone(),
                session.diff_base.clone(),
                session.diff_review.clone(),
            )
        };
        let result = match compare {
            crate::git::CompareKind::Branches => crate::git::compare(&root, &base, &review),
            crate::git::CompareKind::Commits => crate::git::compare_commits(&root, &base, &review),
        };
        match result {
            Ok(compared) => {
                if let Some(session) = &mut self.session {
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
                    session.review_oid = crate::git::commit_id(&root, &review).unwrap_or_default();
                    session.base_oid = crate::git::commit_id(&root, &base).unwrap_or_default();
                    if compare == crate::git::CompareKind::Branches {
                        let (br, mb) = super::app::branch_diff_endpoints(
                            &root,
                            &session.base_branch,
                            &session.review_branch,
                        );
                        session.branch_review_oid = br;
                        session.branch_merge_base_oid = mb;
                    }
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

    pub(super) fn go_back_tab(&mut self) {
        self.sync_tab();
        let Some(previous) = self.tabs.go_back() else {
            return;
        };
        self.restore(&previous, None, RestoreScroll::Force);
    }

    pub(super) fn select_earlier_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_earlier(index) else {
            return;
        };
        self.restore(&view, None, RestoreScroll::Force);
    }

    pub(super) fn select_later_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_later(index) else {
            return;
        };
        self.restore(&view, None, RestoreScroll::Force);
    }

    pub(super) fn go_forward_tab(&mut self) {
        self.sync_tab();
        let Some(next) = self.tabs.go_forward() else {
            return;
        };
        self.restore(&next, None, RestoreScroll::Force);
    }

    pub(super) fn select_tab(&mut self, index: usize) {
        if index == self.tabs.active_index() {
            return;
        }
        self.sync_tab();
        let Some(view) = self.tabs.select(index) else {
            return;
        };
        let selection = self.selections.get(index).copied().flatten();
        self.restore(&view, selection, RestoreScroll::Keep);
    }

    pub(super) fn close_tab(&mut self, index: usize) {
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
            .copied()
            .flatten();
        self.restore(&view, selection, RestoreScroll::Keep);
    }
}

#[cfg(test)]
mod tests {
    use super::JumpSource;

    #[test]
    fn diff_origin_jump_asks_for_a_diff() {
        match super::jump_load(JumpSource::Diff, "src/lib.rs", 12, "added") {
            super::super::JumpLoad::Diff {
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
            super::super::JumpLoad::File { .. } => panic!("a diff jump must ask for a diff"),
        }
        match super::jump_load(JumpSource::File, "src/lib.rs", 4, "kept") {
            super::super::JumpLoad::File { path, line, name } => {
                assert_eq!(path, "src/lib.rs");
                assert_eq!(line, 4);
                assert_eq!(name, "kept");
            }
            super::super::JumpLoad::Diff { .. } => panic!("a file jump stays in the file"),
        }
        let parsed = crate::diff::parse_unified("@@ -1,1 +1,2 @@\n kept\n+fn added() {}\n");
        assert_eq!(
            super::super::text_view::diff_row_for_line(&parsed, 2, super::super::DiffMode::Unified),
            Some(2)
        );
    }
}
