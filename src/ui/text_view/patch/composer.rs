//! GitHub comments belong to the PR and exact comparison that supplied the lines.
use super::{DiffMode, PatchState};
use crate::diff::SourceSide;
use crate::shell::{InlineDraft, ReviewComment};
use crate::ui::{GutterDrag, InlineDraftFlags, inline_annotations::InlineAnnotationUi};

#[derive(Default)]
pub(super) struct PrThreadState {
    pub(super) threads: crate::ui::inline_annotations::Threads,
    pub(super) comments: Vec<ReviewComment>,
    upstream: std::collections::HashMap<String, usize>,
    parked: std::collections::HashMap<String, InlineDraft>,
    pub(super) draft: Option<InlineDraft>,
    edit_id: Option<egui::Id>,
    flags: InlineDraftFlags,
}

pub(super) struct AnnotationSource<'a> {
    pub path: &'a str,
    pub before_path: &'a str,
    pub before_oid: &'a str,
    pub after_oid: &'a str,
}

impl PrThreadState {
    pub(super) fn reveal_comment(&mut self, path: &str, id: Option<&str>) {
        if let Some(&index) = id.and_then(|id| self.upstream.get(id))
            && let Some(comment) = self.comments.get(index)
            && comment.path == path
        {
            let root = comment.root_comment_index.unwrap_or(index);
            self.threads.collapsed.remove(&root);
            self.threads.reveal = Some(root);
        }
    }

    pub(super) fn annotation_jump(&mut self) -> Option<super::Jump> {
        let comment = self.comments.get(self.threads.jump.take()?)?;
        Some(super::Jump {
            pane: if comment.source_side.is_before() {
                super::InspectionSource::Before
            } else {
                super::InspectionSource::After
            },
            line: comment.start_line,
            span: None,
        })
    }
    pub(super) fn set_delivery(&mut self, access: super::ReviewAccess) {
        self.threads.writes.submitting = access == super::ReviewAccess::Submitting;
        self.threads.posting = if access == super::ReviewAccess::ImmediateOnly {
            crate::ui::inline_annotations::Posting::ImmediateOnly
        } else {
            crate::ui::inline_annotations::Posting::PendingOrImmediate
        };
        self.threads.read_only = access == super::ReviewAccess::ReadOnly;
        if let Some(draft) = &mut self.draft {
            if access == super::ReviewAccess::ReadOnly {
                draft.delivery = crate::shell::Delivery::Unavailable;
            } else if draft.delivery == crate::shell::Delivery::Unavailable {
                draft.delivery = crate::shell::Delivery::Ready;
            }
        }
    }

    pub(super) fn start_visual(&mut self) {
        if let Some(d) = &mut self.draft
            && !d.has_text()
        {
            d.source = crate::shell::DraftSource::Zen;
            d.mode = crate::shell::ComposerMode::Idle;
            self.flags.draft_focus = false;
        }
    }

    fn shortcut(&mut self, key: crate::ui::nav::NavKey) -> bool {
        use crate::shell::{ComposerMode, DraftSource};
        use crate::ui::nav::{NavKey, ViewStep};
        // Keep the pending result tied to its editor while freeing navigation.
        self.threads.writes.park_sending(&mut self.draft);
        let Some(d) = self.draft.as_mut().filter(|d| d.source == DraftSource::Zen) else {
            return false;
        };
        match key {
            NavKey::Tab | NavKey::ShiftTab => {
                d.mode = d.mode.step(if key == NavKey::Tab {
                    ViewStep::Next
                } else {
                    ViewStep::Prev
                });
                if d.mode == ComposerMode::Idle && d.has_text() {
                    d.mode = if key == NavKey::Tab {
                        ComposerMode::AskAi
                    } else {
                        ComposerMode::ReviewComment
                    };
                }
                self.flags.draft_focus = d.mode != ComposerMode::Idle;
                self.flags.draft_scroll = true;
            }
            NavKey::Enter if d.mode != ComposerMode::Idle => self.flags.draft_focus = true,
            NavKey::Escape if !d.has_text() => self.draft = None,
            _ => return false,
        }
        true
    }

    pub(super) fn ui<'a>(
        &'a mut self,
        mapped: &'a crate::ui::viewer::MappedRows,
        avatar: &'a dyn Fn(&str) -> Option<egui::TextureId>,
    ) -> InlineAnnotationUi<'a> {
        InlineAnnotationUi {
            threads: &mut self.threads,
            mapped: Some(mapped),
            avatar,
            comments: &self.comments,
            draft: &mut self.draft,
            edit_id: &mut self.edit_id,
            draft_scroll: &mut self.flags.draft_scroll,
            draft_focus: &mut self.flags.draft_focus,
        }
    }

    pub(super) fn span(
        &self,
        path: &str,
        gutter: Option<&GutterDrag>,
        mode: DiffMode,
    ) -> Option<(u8, u32, u32)> {
        if let Some(drag) = gutter {
            let (a, b) = crate::shell::ordered_lines(drag.anchor, drag.head);
            return Some((drag.side, a, b));
        }
        let Some(draft) = self.draft.as_ref().filter(|d| d.path == path) else {
            let c = self
                .comments
                .get(self.threads.highlight?)
                .filter(|c| c.path == path)?;
            return Some((
                crate::ui::CodePane::for_source(mode, c.source_side).index(),
                c.start_line,
                c.end_line,
            ));
        };
        if draft.delivery == crate::shell::Delivery::Sending
            && draft.source == crate::shell::DraftSource::Zen
        {
            return None;
        }
        if mode == DiffMode::Unified && draft.source_side.is_before() {
            return None;
        }
        let side = crate::ui::CodePane::for_source(mode, draft.source_side).index();
        Some((side, draft.start_line, draft.end_line))
    }
    pub(super) fn select_navigation(
        &mut self,
        nav: &mut crate::ui::nav::NavState,
        compose: &mut Option<(crate::shell::ComposerMode, Option<crate::shell::Excerpt>)>,
        drag: Option<(GutterDrag, crate::shell::ComposerMode)>,
        source: &AnnotationSource<'_>,
        mode: DiffMode,
        zen: crate::ui::NavMode,
    ) -> Option<(u8, u32, u32)> {
        // Only a newly accepted pointer range skips Select lines. A second
        // drag must leave navigation with the draft that still owns the editor.
        let (drag, initial) = drag.unzip();
        if let Some(GutterDrag { side, head, .. }) = self.select(drag, source, mode, zen)
            && let Some(initial) = initial
            && let Some(draft) = &mut self.draft
        {
            draft.mode = initial;
            if zen == crate::ui::NavMode::Zen {
                nav.sync_diff_layout_for_side(mode, Some(side));
                *compose = None;
                nav.reset_file_cursor(head);
                self.flags.draft_focus = true;
            }
        }
        let visual = nav
            .visual_line_range()
            .map(|(a, b)| (nav.file_view().active_side(), a, b));
        if let Some((action, excerpt)) = compose.take()
            && let Some((side, anchor, head)) = visual
        {
            // A split pane may still be painted while closing. Use the
            // keyboard's target layout for source coordinates.
            let target = if nav.file_view().is_split() {
                DiffMode::Split
            } else {
                DiffMode::Unified
            };
            self.select(Some(GutterDrag { anchor, head, side }), source, target, zen);
            if let Some(draft) = &mut self.draft {
                if !draft.has_text() {
                    draft.excerpt = excerpt;
                }
                draft.mode = action;
                self.flags.draft_focus = action != crate::shell::ComposerMode::Idle;
            }
            if !nav.free_form() {
                nav.finish_composing();
            }
        }
        visual
    }

    pub(super) fn select_hunk(
        &mut self,
        nav: &mut crate::ui::nav::NavState,
        (drag, action): (GutterDrag, crate::shell::ComposerMode),
        source: &AnnotationSource<'_>,
        mode: DiffMode,
        zen: crate::ui::NavMode,
    ) {
        // Only an explicit drag can reanchor a failed or out-of-range comment.
        if self.draft.as_ref().is_some_and(InlineDraft::has_text) {
            self.flags.draft_scroll = true;
            self.flags.draft_focus = true;
            return;
        }
        let (side, head) = (drag.side, drag.head);
        self.select(Some(drag), source, mode, zen);
        if let Some(draft) = &mut self.draft
            && !draft.has_text()
        {
            draft.mode = action;
            self.flags.draft_focus = true;
            if zen == crate::ui::NavMode::Zen {
                nav.sync_diff_layout_for_side(mode, Some(side));
                nav.reset_file_cursor(head);
            }
        }
    }

    pub(super) fn finish_selection(&self, nav: &mut crate::ui::nav::NavState) {
        if nav.free_form()
            && nav.selection_action() != crate::shell::ComposerMode::Idle
            && self.draft.as_ref().is_none_or(|d| {
                d.source != crate::shell::DraftSource::Zen
                    || matches!(
                        d.delivery,
                        crate::shell::Delivery::AddToPendingReview
                            | crate::shell::Delivery::PublishNow
                            | crate::shell::Delivery::Sending
                    )
            })
        {
            nav.finish_composing();
        }
    }

    /// Returns the accepted range only for a fresh draft.
    pub(super) fn select(
        &mut self,
        drag: Option<GutterDrag>,
        source: &AnnotationSource<'_>,
        mode: DiffMode,
        nav: crate::ui::NavMode,
    ) -> Option<GutterDrag> {
        if self.draft.as_ref().is_some_and(|d| d.path != source.path)
            && let Some(draft) = self.draft.take()
        {
            self.parked.insert(draft.path.clone(), draft);
            self.flags.draft_focus = false;
            self.flags.draft_scroll = false;
        }
        if self.draft.is_none() {
            self.draft = self.parked.remove(source.path);
        }
        // Recover an earlier failed send once the newer editor is free.
        if self.draft.is_none()
            && let Some(i) = self.threads.writes.displaced.iter().position(|d| {
                d.path == source.path && d.delivery != crate::shell::Delivery::Sending
            })
        {
            self.draft = Some(self.threads.writes.displaced.remove(i));
            self.flags.draft_scroll = true;
        }
        if nav == crate::ui::NavMode::Off
            && let Some(d) = &mut self.draft
        {
            if d.mode == crate::shell::ComposerMode::Idle {
                self.draft = None;
            } else {
                d.source = crate::shell::DraftSource::Pointer;
            }
        }
        if let Some(drag) = drag {
            self.threads.highlight = None;
            self.threads.writes.park_sending(&mut self.draft);
            let retry = self.draft.take_if(|d| {
                d.root_comment_index.is_none()
                    && d.has_text()
                    && (matches!(d.delivery, crate::shell::Delivery::Failed(_))
                        || (self.threads.range_status
                            == crate::ui::inline_annotations::RangeStatus::Outside
                            && d.delivery == crate::shell::Delivery::Ready))
            });
            if self.draft.as_ref().is_some_and(InlineDraft::has_text) {
                self.flags.draft_scroll = true;
                self.flags.draft_focus = true;
                return None;
            }
            let origin = if mode == DiffMode::Split && drag.side == 0 {
                SourceSide::Before
            } else {
                SourceSide::After
            };
            self.open(
                InlineDraft::from_lines(source.path, drag.anchor, drag.head, origin),
                source,
            );
            let fresh = retry.is_none();
            if let (Some(prior), Some(d)) = (retry, self.draft.as_mut()) {
                d.mode = prior.mode;
                d.body = prior.body;
                d.editor = prior.editor;
                d.source = prior.source;
                d.delivery = crate::shell::Delivery::Ready;
            }
            if nav == crate::ui::NavMode::Zen {
                self.start_visual();
            }
            return fresh.then_some(drag);
        }
        None
    }

    fn open(&mut self, mut draft: InlineDraft, source: &AnnotationSource<'_>) {
        let (oid, path) = if draft.source_side.is_before() {
            (source.before_oid, source.before_path)
        } else {
            (source.after_oid, source.path)
        };
        draft.address =
            crate::symbols::line_note_address(Some(oid), path, draft.start_line, draft.end_line);
        self.draft = Some(draft);
        self.flags.draft_scroll = true;
        self.flags.draft_focus = true;
    }
}

impl PatchState {
    // Keep reply drafts attached across refreshes even if GitHub
    // changes the order of threads. Retire missing slots without renumbering.
    pub(in crate::ui) fn update_threads(
        &mut self,
        pull: u64,
        before_oid: &str,
        after_oid: &str,
        viewer_handle: Option<String>,
        incoming: Vec<(String, ReviewComment)>,
    ) {
        let thread_state = self
            .threads_by_comparison
            .entry((pull, before_oid.into(), after_oid.into()))
            .or_default();
        thread_state.threads.viewer_handle = viewer_handle;
        let mut positions = Vec::with_capacity(incoming.len());
        for &index in thread_state.upstream.values() {
            thread_state.comments[index].path.clear();
            thread_state.comments[index].body.clear();
            thread_state.comments[index].markdown = None;
        }
        for (id, mut comment) in incoming {
            comment.root_comment_index = comment
                .root_comment_index
                .and_then(|i| positions.get(i).copied());
            let index = *thread_state
                .upstream
                .entry(id)
                .or_insert(thread_state.comments.len());
            if comment.root_comment_index.is_none()
                && thread_state
                    .comments
                    .get(index)
                    .is_none_or(|old| old.resolved != comment.resolved)
            {
                if comment.resolved {
                    thread_state.threads.collapsed.insert(index);
                } else {
                    thread_state.threads.collapsed.remove(&index);
                }
            }
            if index == thread_state.comments.len() {
                thread_state.comments.push(comment);
            } else {
                thread_state.comments[index] = comment;
            }
            positions.push(index);
        }
        // A refresh may replace or remove a comment while its editor is open.
        thread_state.threads.editors.retain(|root, editor| {
            thread_state.upstream.get(&editor.id).is_some_and(|&i| {
                let c = &thread_state.comments[i];
                !c.path.is_empty()
                    && c.root_comment_index.unwrap_or(i) == *root
                    && editor.matches(c)
            })
        });
    }

    pub(in crate::ui) fn review_suggestion(
        &mut self,
        ctx: &egui::Context,
        path: &str,
        before: Option<&str>,
        suggest: impl FnOnce(
            &InlineDraft,
        ) -> (
            crate::ui::inline_annotations::RangeStatus,
            Option<(u32, u32)>,
        ),
    ) {
        let Some(key) = self.active_comparison_key.as_ref() else {
            return;
        };
        let Some(thread_state) = self.threads_by_comparison.get_mut(key) else {
            return;
        };
        let requested = std::mem::take(&mut thread_state.threads.use_suggestion);
        let (status, next) = thread_state
            .draft
            .as_ref()
            .filter(|d| {
                !thread_state.threads.read_only && d.path == path && d.root_comment_index.is_none()
            })
            .map(|d| {
                let (status, range) = suggest(d);
                (status, range.map(|(start, end)| (d.editor, start, end)))
            })
            .unwrap_or_default();
        if thread_state.threads.suggestion != next || thread_state.threads.range_status != status {
            thread_state.threads.range_status = status;
            thread_state.threads.suggestion = next;
            ctx.request_repaint();
        } else if requested
            && let Some((_, start, end)) = next
            && let Some(mut draft) = thread_state.draft.take()
        {
            self.gutter = None;
            self.code.selection = None;
            if self.nav.visual_line_range().is_some() {
                self.nav.adopt_line_selection(start, end);
            } else {
                self.nav.set_line_cursor(end);
            }
            thread_state.threads.range_status = crate::ui::inline_annotations::RangeStatus::Inline;
            draft.excerpt = None;
            draft.start_line = start;
            draft.end_line = end;
            draft.delivery = crate::shell::Delivery::Ready;
            thread_state.threads.suggestion = None;
            thread_state.open(
                draft,
                &AnnotationSource {
                    path,
                    before_path: before.unwrap_or(path),
                    before_oid: &key.1,
                    after_oid: &key.2,
                },
            );
            ctx.request_repaint();
        }
    }

    pub(in crate::ui) fn take_range_retry(&mut self) -> bool {
        self.active_comparison_key
            .as_ref()
            .and_then(|key| self.threads_by_comparison.get_mut(key))
            .is_some_and(|thread_state| std::mem::take(&mut thread_state.threads.retry_ranges))
    }

    pub(in crate::ui) fn take_edit(&mut self) -> Option<(usize, String)> {
        self.threads_by_comparison
            .get_mut(self.active_comparison_key.as_ref()?)?
            .threads
            .edit
            .take()
    }

    pub(in crate::ui) fn take_delete(&mut self) -> Option<usize> {
        self.threads_by_comparison
            .get_mut(self.active_comparison_key.as_ref()?)?
            .threads
            .delete
            .take()
    }

    pub(in crate::ui) fn take_toggle(&mut self) -> Option<usize> {
        self.threads_by_comparison
            .get_mut(self.active_comparison_key.as_ref()?)?
            .threads
            .toggle
            .take()
    }

    pub(in crate::ui) fn thread(&self, index: usize) -> Option<&ReviewComment> {
        self.threads_by_comparison
            .get(self.active_comparison_key.as_ref()?)?
            .comments
            .get(index)
    }

    pub(in crate::ui) fn comment_root(
        &self,
        key: &(u64, String, String),
        id: &str,
    ) -> Option<usize> {
        let thread_state = self.threads_by_comparison.get(key)?;
        let &i = thread_state.upstream.get(id)?;
        Some(
            thread_state
                .comments
                .get(i)?
                .root_comment_index
                .unwrap_or(i),
        )
    }

    pub(in crate::ui) fn thread_delivery(
        &mut self,
        key: &(u64, String, String),
        index: usize,
        status: Option<crate::shell::Delivery>,
    ) {
        if let Some(thread_state) = self.threads_by_comparison.get_mut(key) {
            if status == Some(crate::shell::Delivery::Sending) {
                thread_state.threads.writes.busy.insert(index);
            } else {
                thread_state.threads.writes.busy.remove(&index);
            }
            thread_state.threads.writes.errors.remove(&index);
            if let Some(crate::shell::Delivery::Failed(message)) = status {
                thread_state.threads.collapsed.remove(&index);
                thread_state.threads.writes.errors.insert(index, message);
            }
        }
    }

    pub(in crate::ui) fn outgoing(&self) -> Option<(&InlineDraft, Option<&ReviewComment>)> {
        let thread_state = self
            .threads_by_comparison
            .get(self.active_comparison_key.as_ref()?)?;
        let draft = thread_state.draft.as_ref()?;
        if !matches!(
            draft.delivery,
            crate::shell::Delivery::AddToPendingReview | crate::shell::Delivery::PublishNow
        ) {
            return None;
        }
        Some((
            draft,
            draft
                .root_comment_index
                .and_then(|index| thread_state.comments.get(index)),
        ))
    }

    pub(in crate::ui) fn delivery(&mut self, editor: u64, status: Option<crate::shell::Delivery>) {
        // A file switch can park the draft or clear the active document before
        // GitHub replies. Editor IDs are unique across all comparisons.
        for thread_state in self.threads_by_comparison.values_mut() {
            if thread_state
                .draft
                .as_ref()
                .is_some_and(|d| d.editor == editor)
            {
                Self::set_delivery_result(&mut thread_state.draft, status);
                thread_state.finish_selection(&mut self.nav);
                return;
            }
            if let Some(i) = thread_state
                .threads
                .writes
                .displaced
                .iter()
                .position(|d| d.editor == editor)
            {
                let mut draft = Some(thread_state.threads.writes.displaced.remove(i));
                Self::set_delivery_result(&mut draft, status);
                if let Some(draft) = draft {
                    thread_state.threads.writes.displaced.push(draft);
                }
                return;
            }
            if let Some(path) = thread_state
                .parked
                .values()
                .find(|d| d.editor == editor)
                .map(|d| d.path.clone())
            {
                let mut draft = thread_state.parked.remove(&path);
                Self::set_delivery_result(&mut draft, status);
                if let Some(draft) = draft {
                    thread_state.parked.insert(path, draft);
                }
                return;
            }
        }
    }

    fn set_delivery_result(slot: &mut Option<InlineDraft>, status: Option<crate::shell::Delivery>) {
        let Some(draft) = slot.as_mut() else { return };
        if let Some(status) = status {
            draft.delivery = status;
        } else {
            *slot = None;
        }
    }

    #[cfg(feature = "storybook")]
    pub(in crate::ui) fn preview_send(&mut self) {
        let thread_state = self
            .threads_by_comparison
            .entry((248, String::new(), String::new()))
            .or_default();
        let mut draft = InlineDraft::from_lines("src/nav.rs", 1, 1, SourceSide::After);
        draft.body = "Can we keep the previous shortcut as an alias?".into();
        draft.delivery = crate::shell::Delivery::Sending;
        thread_state.draft = Some(draft);
        thread_state.shortcut(crate::ui::nav::NavKey::J);
    }

    #[cfg(test)]
    pub(in crate::ui) fn open_zen_draft_for_test(&mut self) {
        let key = (248, "base".to_string(), "head".to_string());
        self.active_comparison_key = Some(key.clone());
        let thread_state = self.threads_by_comparison.entry(key).or_default();
        thread_state.draft = Some(InlineDraft::from_lines(
            "src/nav.rs",
            1,
            2,
            SourceSide::After,
        ));
        thread_state.start_visual();
    }

    pub(in crate::ui) fn draft_for_path(&self, path: &str) -> Option<&InlineDraft> {
        let thread_state = self
            .threads_by_comparison
            .get(self.active_comparison_key.as_ref()?)?;
        thread_state
            .draft
            .as_ref()
            .filter(|d| d.path == path)
            .or_else(|| thread_state.parked.get(path))
    }

    pub(in crate::ui) fn zen_composer_mode(&self) -> Option<crate::shell::ComposerMode> {
        let draft = self
            .threads_by_comparison
            .get(self.active_comparison_key.as_ref()?)?
            .draft
            .as_ref()?;
        (draft.source == crate::shell::DraftSource::Zen
            && draft.delivery != crate::shell::Delivery::Sending)
            .then_some(draft.mode)
    }

    pub(in crate::ui) fn annotation_key(&mut self, key: crate::ui::nav::NavKey) -> bool {
        self.active_comparison_key
            .as_ref()
            .and_then(|id| self.threads_by_comparison.get_mut(id))
            .is_some_and(|thread_state| thread_state.shortcut(key))
    }

    pub(super) fn pointer(&mut self, ui: &egui::Ui) -> Option<GutterDrag> {
        let input = super::super::pointer_frame(ui.ctx());
        self.code.frame.pressed_inside = false;
        self.code.frame.suppress_press = self.code.over_hunk_bar(input.pos)
            || super::super::hover::pointer_over_toolbar(
                self.interactions.hover.as_ref(),
                input.pos,
            )
            || input.pos.is_some_and(|pos| {
                self.search.find.covers_pointer(pos)
                    || self
                        .code
                        .sticky_rects
                        .iter()
                        .flatten()
                        .any(|r| r.contains(pos))
            });
        let mut ratio = self.ratio.unwrap_or(0.5);
        self.code.handle_divider(input, &mut ratio);
        self.ratio = ((ratio - 0.5).abs() > f32::EPSILON).then_some(ratio);
        let open = super::super::input::SelectionInput {
            code: &mut self.code,
            gutter: &mut self.gutter,
            deletion_popup: self.popup,
            open_deletion: &mut self.deletion,
        }
        .begin(ui.ctx(), input);
        if open { self.gutter.take() } else { None }
    }

    pub(in crate::ui) fn retain_reviews(&mut self, allowed: impl Fn(u64) -> bool) {
        self.recent.clear();
        self.threads_by_comparison
            .retain(|(n, _, _), _| allowed(*n));
    }

    pub(in crate::ui) fn for_refresh(&mut self) -> Self {
        Self {
            threads_by_comparison: std::mem::take(&mut self.threads_by_comparison),
            ..Self::default()
        }
    }

    pub(in crate::ui) fn forget_reviews(&mut self, pull: u64) {
        if self.pull == pull {
            self.clear_document();
        }
        self.recent.retain(|entry| entry.pull != pull);
        self.threads_by_comparison.retain(|(n, _, _), _| *n != pull);
    }
}

#[test]
fn inline_drafts_follow_the_file_and_revision() {
    let mut thread_state = PrThreadState::default();
    let a = AnnotationSource {
        path: "a.rs",
        before_path: "old.rs",
        before_oid: "abc",
        after_oid: "def",
    };
    let b = AnnotationSource {
        path: "b.rs",
        before_path: "b.rs",
        before_oid: "abc",
        after_oid: "def",
    };
    let drag = || {
        Some(GutterDrag {
            anchor: 1,
            head: 2,
            side: 0,
        })
    };
    thread_state.select(drag(), &a, DiffMode::Unified, crate::ui::NavMode::Off);
    let draft = thread_state.draft.as_mut().unwrap();
    assert_eq!(draft.source_side, SourceSide::After);
    draft.body = "unfinished".into();
    thread_state.select(drag(), &b, DiffMode::Split, crate::ui::NavMode::Off);
    thread_state.select(None, &a, DiffMode::Split, crate::ui::NavMode::Off);
    assert_eq!(thread_state.draft.as_ref().unwrap().body, "unfinished");
    assert_eq!(
        thread_state.span(a.path, None, DiffMode::Split),
        Some((1, 1, 2))
    );
    assert_eq!(
        thread_state.span(a.path, None, DiffMode::Unified),
        Some((0, 1, 2))
    );
}

#[cfg(test)]
impl PatchState {
    pub(in crate::ui) fn review_root(
        &self,
        pull: u64,
        before_oid: &str,
        after_oid: &str,
    ) -> Option<&ReviewComment> {
        self.threads_by_comparison
            .get(&(pull, before_oid.into(), after_oid.into()))?
            .comments
            .first()
    }
}

#[test]
fn zen_hunk_actions_target_review_while_split_is_closing() {
    use crate::ui::{NavMode, nav::NavState};
    let mut thread_state = PrThreadState::default();
    let source = AnnotationSource {
        path: "a.rs",
        before_path: "old.rs",
        before_oid: "base",
        after_oid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    };
    let mut nav = NavState::default();
    nav.adopt_line_selection(5, 7);
    thread_state.select_navigation(
        &mut nav,
        &mut Some((crate::shell::ComposerMode::ReviewComment, None)),
        None,
        &source,
        DiffMode::Split,
        NavMode::Zen,
    );
    let draft = thread_state.draft.unwrap();
    assert_eq!(draft.source_side, SourceSide::After);
    assert!(
        draft
            .address
            .contains("/commit/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/a.rs#")
    );
}

#[test]
fn zen_gutter_keeps_navigation_on_a_typed_draft() {
    use crate::ui::{NavMode, nav::NavState};
    let mut thread_state = PrThreadState::default();
    let mut nav = NavState::default();
    let source = AnnotationSource {
        path: "a.rs",
        before_path: "old.rs",
        before_oid: "base",
        after_oid: "head",
    };
    let select = |thread_state: &mut PrThreadState, nav: &mut NavState, side, anchor, head| {
        thread_state.select_navigation(
            nav,
            &mut None,
            Some((
                GutterDrag { anchor, head, side },
                crate::shell::ComposerMode::AskAi,
            )),
            &source,
            DiffMode::Split,
            NavMode::Zen,
        );
    };
    nav.adopt_line_selection(10, 12);
    select(&mut thread_state, &mut nav, 0, 2, 2);
    assert_eq!(
        nav.line_target(),
        Some((crate::ui::nav::ZenDiffView::SplitBefore, 2, 2))
    );
    let draft = thread_state
        .draft
        .as_ref()
        .expect("click opens the line editor");
    assert_eq!(draft.mode, crate::shell::ComposerMode::AskAi);
    assert_eq!(draft.source_side, SourceSide::Before);
    assert_eq!((draft.start_line, draft.end_line), (2, 2));
    assert!(thread_state.flags.draft_focus);
    // An empty selection outside a review hunk can be replaced by another drag.
    select(&mut thread_state, &mut nav, 1, 8, 10);
    thread_state.set_delivery(super::ReviewAccess::PendingOrImmediate);
    thread_state.threads.range_status = crate::ui::inline_annotations::RangeStatus::Outside;
    select(&mut thread_state, &mut nav, 0, 2, 5);
    assert_eq!(
        thread_state.draft.as_ref().unwrap().mode,
        crate::shell::ComposerMode::AskAi
    );
    assert!(thread_state.flags.draft_focus);
    thread_state.threads.range_status = crate::ui::inline_annotations::RangeStatus::Inline;
    let draft = thread_state.draft.as_mut().unwrap();
    draft.body = "keep".into();
    let editor = draft.editor;
    select(&mut thread_state, &mut nav, 1, 10, 13);
    let draft = thread_state.draft.unwrap();
    assert_eq!(draft.editor, editor);
    assert_eq!(draft.body, "keep");
    assert_eq!((draft.start_line, draft.end_line), (2, 5));
    assert_eq!(nav.file_view().active_side(), 0);
    assert_eq!(nav.line_cursor(), 5);
}

#[test]
fn zen_tabs_never_hide_a_typed_pr_draft() {
    use crate::shell::ComposerMode;
    use crate::ui::{NavMode, nav::NavKey};
    let mut thread_state = PrThreadState::default();
    let source = AnnotationSource {
        path: "a.rs",
        before_path: "a.rs",
        before_oid: "base",
        after_oid: "head",
    };
    let drag = GutterDrag {
        anchor: 5,
        head: 2,
        side: 0,
    };
    thread_state.select(Some(drag), &source, DiffMode::Split, NavMode::Zen);
    assert_eq!(
        thread_state.draft.as_ref().unwrap().mode,
        ComposerMode::Idle
    );
    assert!(thread_state.shortcut(NavKey::Tab));
    assert_eq!(
        thread_state.draft.as_ref().unwrap().mode,
        ComposerMode::AskAi
    );
    assert!(thread_state.shortcut(NavKey::Tab));
    assert_eq!(
        thread_state.draft.as_ref().unwrap().mode,
        ComposerMode::ReviewComment
    );
    thread_state.draft.as_mut().unwrap().body = "keep".into();
    assert!(thread_state.shortcut(NavKey::Tab));
    thread_state.select(None, &source, DiffMode::Split, NavMode::Off);
    let draft = thread_state.draft.unwrap();
    assert_ne!(draft.mode, ComposerMode::Idle);
    assert_eq!(draft.body, "keep");
    assert_eq!((draft.start_line, draft.end_line), (2, 5));
}

#[test]
fn reselect_after_failed_line_comment_preserves_the_inline_draft() {
    let mut thread_state = PrThreadState::default();
    let source = AnnotationSource {
        path: "nav.rs",
        before_path: "nav.rs",
        before_oid: "base",
        after_oid: "head",
    };
    let select = |thread_state: &mut PrThreadState, anchor, head| {
        thread_state.select(
            Some(GutterDrag {
                anchor,
                head,
                side: 0,
            }),
            &source,
            DiffMode::Split,
            crate::ui::NavMode::Off,
        );
    };
    select(&mut thread_state, 818, 831);
    let draft = thread_state.draft.as_mut().unwrap();
    draft.body = "test".into();
    draft.delivery = crate::shell::Delivery::Failed("Select just the deletion".into());
    thread_state.select_hunk(
        &mut crate::ui::nav::NavState::default(),
        (
            GutterDrag {
                anchor: 2,
                head: 6,
                side: 1,
            },
            crate::shell::ComposerMode::AskAi,
        ),
        &source,
        DiffMode::Split,
        crate::ui::NavMode::Off,
    );
    let saved = thread_state.draft.as_ref().unwrap();
    assert_eq!((saved.start_line, saved.end_line), (818, 831));
    assert!(matches!(saved.delivery, crate::shell::Delivery::Failed(_)));
    select(&mut thread_state, 828, 823);
    let draft = thread_state.draft.unwrap();
    assert_eq!(draft.body, "test");
    assert_eq!((draft.start_line, draft.end_line), (823, 828));
    assert_eq!(draft.delivery, crate::shell::Delivery::Ready);
}

#[test]
fn accepting_a_suggestion_reanchors_the_text_without_sending_it() {
    let mut viewer = PatchState::default();
    let key = (122, "base".to_string(), "head".to_string());
    let path = "src/ui/app/nav.rs";
    viewer.active_comparison_key = Some(key.clone());
    let mut draft = InlineDraft::from_lines(path, 1943, 1955, SourceSide::After);
    draft.body = "abc".into();
    draft.delivery = crate::shell::Delivery::Failed("could not be resolved".into());
    viewer
        .threads_by_comparison
        .entry(key.clone())
        .or_default()
        .draft = Some(draft);
    let ctx = egui::Context::default();
    viewer.review_suggestion(&ctx, path, None, |_| {
        (
            crate::ui::inline_annotations::RangeStatus::Outside,
            Some((1944, 1953)),
        )
    });
    let thread_state = viewer.threads_by_comparison.get_mut(&key).unwrap();
    assert_eq!(thread_state.draft.as_ref().unwrap().start_line, 1943);
    viewer.nav.adopt_line_selection(1943, 1955);
    thread_state.threads.use_suggestion = true;
    viewer.review_suggestion(&ctx, path, None, |_| {
        (
            crate::ui::inline_annotations::RangeStatus::Outside,
            Some((1944, 1953)),
        )
    });
    assert_eq!(viewer.nav.visual_line_range(), Some((1944, 1953)));
    let draft = viewer.threads_by_comparison[&key].draft.as_ref().unwrap();
    assert_eq!((draft.start_line, draft.end_line), (1944, 1953));
    assert_eq!(
        draft.address,
        crate::symbols::line_note_address(Some("head"), path, 1944, 1953)
    );
    assert_eq!(draft.body, "abc");
    assert_eq!(draft.delivery, crate::shell::Delivery::Ready);
    assert!(viewer.outgoing().is_none());
}

#[test]
fn second_selection_while_sending_keeps_both_drafts_on_failure() {
    use crate::shell::Delivery;
    let mut viewer = PatchState::default();
    let key = (248, "base".into(), "head".into());
    let source = AnnotationSource {
        path: "lib.rs",
        before_path: "lib.rs",
        before_oid: "base",
        after_oid: "head",
    };
    let thread_state = viewer.threads_by_comparison.entry(key.clone()).or_default();
    let select = |thread_state: &mut PrThreadState, line| {
        thread_state.select(
            Some(GutterDrag {
                anchor: line,
                head: line,
                side: 1,
            }),
            &source,
            DiffMode::Unified,
            crate::ui::NavMode::Off,
        );
    };
    select(thread_state, 1);
    let first = thread_state.draft.as_mut().unwrap();
    first.body = "first".into();
    first.delivery = Delivery::Sending;
    let editor = first.editor;
    select(thread_state, 8);
    let second = thread_state.draft.as_mut().unwrap();
    assert_eq!(second.start_line, 8);
    second.body = "second".into();
    viewer.delivery(editor, Some(Delivery::Failed("retry".into())));
    let thread_state = viewer.threads_by_comparison.get_mut(&key).unwrap();
    assert_eq!(thread_state.draft.take().unwrap().body, "second");
    thread_state.select(None, &source, DiffMode::Unified, crate::ui::NavMode::Off);
    let retry = thread_state.draft.as_ref().unwrap();
    assert_eq!(retry.body, "first");
    assert!(matches!(retry.delivery, Delivery::Failed(_)));
}
