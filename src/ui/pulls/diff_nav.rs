//! Adapt a reviewed comparison to the same keyboard state machine used by local diffs.
use super::{Center, Event, NavKey, State};
use crate::ui::{
    app::nav::{center_metrics, composer_target, diff_side_for_view, map_line_between_views},
    nav::{FileItem, HunkItem, NavContext, NavEffect, NavLevel, NavMapModel, NavState},
    text_view::PatchState,
};

#[derive(Clone, Copy)]
pub(in crate::ui) struct Controls {
    pub(in crate::ui) level: NavLevel,
    pub(in crate::ui) find_open: bool,
    pub(in crate::ui) visual: bool,
    pub(in crate::ui) split: bool,
    pub(in crate::ui) ratio: f32,
}

impl State {
    pub(in crate::ui) fn set_zen(&mut self, enabled: crate::ui::NavMode) {
        let viewer = self.viewer.get_mut();
        if viewer.zen != enabled {
            viewer.zen = enabled;
            viewer.reset_navigation();
        }
    }

    pub(in crate::ui) fn diff_controls(&self) -> Option<Controls> {
        self.file?;
        let viewer = self.viewer.borrow();
        Some(Controls {
            level: viewer.nav.level(),
            visual: viewer.nav.visual_line_range().is_some(),
            split: viewer.split,
            ratio: viewer.ratio.unwrap_or(0.5),
            find_open: viewer.search.find.is_open(),
        })
    }

    pub(in crate::ui) fn menu_selection(&self) -> Option<String> {
        self.viewer.borrow().menu_selection(self.review_document()?)
    }

    pub(in crate::ui) fn menu_document(&self) -> Option<crate::ui::project_menu::Document> {
        let mut doc = self
            .viewer
            .borrow()
            .menu_document(self.review_document()?)?;
        doc.compose = self.browser.target.is_none()
            && self.pending_review.is_none()
            && !self.unavailable()
            && self.hunk_can_compose();
        Some(doc)
    }
    pub(in crate::ui) fn menu_action(
        &self,
        ctx: &egui::Context,
        event: &crate::ui::project_menu::Event,
    ) {
        if let Some(center) = self.review_document() {
            self.viewer.borrow_mut().menu_action(ctx, center, event);
        }
    }

    pub(in crate::ui) fn open_find(&self) {
        if let Some(center) = self.review_document() {
            self.viewer.borrow_mut().open_find(center);
        }
    }

    pub(in crate::ui) fn resize_split(&mut self, ratio: f32) {
        self.viewer.get_mut().ratio = Some(ratio);
    }

    // The PR hunk wheel uses global indices. Check the active file without
    // building a second wheel of local hunks just to decide which hints to show.
    pub(super) fn hunk_can_compose(&self) -> bool {
        let (Some(changes), Some(file)) = (self.changes(), self.file) else {
            return false;
        };
        let Some(center @ Center::Diff { path, cache, .. }) = changes.patches.get(file) else {
            return false;
        };
        let local = self
            .hunk
            .and_then(|h| changes.hunks.get(h))
            .map(|&(_, n)| n);
        let viewer = self.viewer.borrow();
        !viewer.search.find.is_open()
            && composer_target(
                center,
                cache.active_hunk_index(local, 0),
                &viewer.nav,
                viewer.draft_for_path(path),
            )
            .is_some()
    }

    fn with_diff<R>(
        &self,
        viewer: &mut PatchState,
        run: impl FnOnce(&mut NavState, &NavContext<'_>) -> R,
    ) -> Option<R> {
        let changes = self.changes()?;
        let i = self.file?;
        let center = changes.patches.get(i)?;
        let local = self
            .hunk
            .and_then(|h| changes.hunks.get(h))
            .map(|&(_, n)| n);
        let view = viewer.nav.file_view();
        let (marks, active_hunk, line_count) = center_metrics(center, 0, local, view);
        let hunks: Vec<_> = marks
            .iter()
            .map(|(line, label)| HunkItem {
                line: *line,
                summary: label,
            })
            .collect();
        let active_line = active_hunk.and_then(|n| hunks.get(n)).map_or(1, |h| h.line);
        let cursor = viewer.nav.line_cursor();
        let line_window = match center {
            Center::Diff { parsed, .. } if line_count > 0 => crate::diff::diff_side_line_window(
                parsed,
                if cursor == 0 { active_line } else { cursor }.clamp(1, line_count),
                diff_side_for_view(view),
            ),
            _ => None,
        };
        // Only adjacent paths are needed to cross a boundary.
        let files: Vec<_> = changes.files[i.saturating_sub(1)..(i + 2).min(changes.files.len())]
            .iter()
            .map(|f| FileItem {
                path: &f.path,
                stat: f.stat,
            })
            .collect();
        let path = &changes.files[i].path;

        let ctx = NavContext {
            project_name: &self.repo,
            active_branch: &self.repo,
            branches: &[],
            commits: &[],
            active_commit_oid: None,
            files: &files,
            active_file: Some(path),
            hunks: &hunks,
            active_hunk,
            composer_target: composer_target(
                center,
                active_hunk,
                &viewer.nav,
                viewer.draft_for_path(path),
            )
            .filter(|_| !viewer.search.find.is_open()),
            line_count,
            active_line,
            line_text: if viewer.nav.free_form() {
                crate::ui::nav::source_line(center, view, cursor).unwrap_or_default()
            } else {
                ""
            },
            line_window,
            page_lines: viewer.page_lines(),
            split_left_oid: &changes.revisions.base,
            split_right_oid: &changes.revisions.head,
        };
        Some(run(&mut viewer.nav, &ctx))
    }

    pub(super) fn diff_key(&self, key: Option<NavKey>, now: f64) -> Option<Event> {
        let mut viewer = self.viewer.borrow_mut();
        if key.is_some_and(|key| viewer.annotation_key(key)) {
            return None;
        }
        let i = self.file?;
        let changes = self.changes()?;
        let center = changes.patches.get(i)?;
        viewer.sync_navigation();
        if viewer.nav.level() == NavLevel::Hunk && matches!(key, Some(NavKey::H | NavKey::Escape)) {
            return Some(Event::Tab(self.tab));
        }
        if matches!(center, Center::None) {
            match key {
                Some(k @ (NavKey::J | NavKey::K)) => return Some(Event::Step(k)),
                Some(NavKey::L | NavKey::Enter) => return None,
                _ => {}
            }
        }
        let previous = viewer.nav.line_cursor();
        let effect = self.with_diff(&mut viewer, |nav, ctx| match key {
            Some(k) => nav.on_key(k, ctx, now),
            None => nav.on_g_press(ctx, now),
        })??;
        match effect {
            NavEffect::OpenFile { path, .. } => {
                if let Some(k @ (NavKey::J | NavKey::K)) = key {
                    return Some(Event::Step(k));
                }
                changes
                    .files
                    .iter()
                    .position(|file| file.path == path)
                    .map(Event::File)
            }
            NavEffect::RevealHunk(local) => {
                viewer.reveal = true;
                let start = changes.hunks.partition_point(|&(f, _)| f < i);
                Some(Event::Hunk {
                    from: self.hunk,
                    to: start + local,
                })
            }
            NavEffect::SetFileView {
                view,
                from_view,
                anchor_line,
                ..
            } => {
                viewer.split = view.is_split();
                viewer.reveal = viewer.nav.level() == NavLevel::Hunk;
                if !viewer.reveal
                    && let Center::Diff { parsed, .. } = center
                {
                    if let Some(line) = map_line_between_views(parsed, from_view, view, anchor_line)
                    {
                        viewer.focus_line(line);
                    } else {
                        viewer.nav.clear_file_cursor();
                    }
                }
                None
            }
            NavEffect::FocusLine(line) => {
                let target = if let Center::Diff { parsed, .. } = center {
                    use crate::diff::LineStepDir;
                    let dir = match line.cmp(&previous) {
                        std::cmp::Ordering::Greater => LineStepDir::Forward,
                        std::cmp::Ordering::Less => LineStepDir::Backward,
                        std::cmp::Ordering::Equal => LineStepDir::Nearest,
                    };
                    crate::diff::diff_side_snap_line(
                        parsed,
                        line,
                        diff_side_for_view(viewer.nav.file_view()),
                        dir,
                    )
                } else {
                    Some(line)
                };
                if let Some(line) = target {
                    viewer.focus_line(line);
                } else {
                    viewer.nav.clear_file_cursor();
                }
                None
            }
            NavEffect::FocusComposer => {
                viewer.split = viewer.nav.file_view().is_split();
                viewer.compose_selection =
                    Some((viewer.nav.selection_action(), viewer.nav.excerpt(center)));
                None
            }
            _ => None,
        }
    }

    pub(super) fn line_map(
        &self,
        anchor: egui::Rect,
        opacity: f32,
        now: f64,
    ) -> Option<NavMapModel<'static>> {
        let mut viewer = self.viewer.borrow_mut();
        if !matches!(viewer.nav.level(), NavLevel::Line | NavLevel::Selection) {
            return None;
        }
        self.with_diff(&mut viewer, |nav, ctx| {
            nav.model_with_opacity(ctx, now, anchor, None, opacity)
        })?
    }
}
