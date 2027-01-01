//! Per-frame input on the code view: selection, jumps, and copy.

use super::deletions::deletion_target;
use super::dragged_before_pane_width_share;
use super::hover::pointer_over_toolbar;
use super::pointer::ClickKind;
use super::pointer::CodeActivity;
use super::pointer::CodePointerOwner;
use super::pointer::OriginFallback;
use super::pointer::PointerClaim;
use super::pointer::PointerFrame;
use super::pointer::PointerIntent;
use super::pointer::PointerOwnership;
use super::pointer::PointerTarget;
use super::pointer::code_row_owns_pointer;
use super::pointer::deletion_mark_owns_pointer;
use super::pointer::other_widget_owns;
use super::pointer::pointer_frame;
use super::pointer::pointer_intent;
use super::pointer::press_started_in_code;
use super::selection::SelectionExtend;
use super::selection::apply_press;
use super::selection::caret_on;
use super::selection::gutter_line_at;
use super::selection::jump_caret;
use super::selection::loc_at;
use super::selection::loc_on_side;
use super::selection::selected_text;
use super::selection::span_selection;
use super::view_key;
use crate::diff::DeletionClick;
use crate::diff::deletion_click;
use crate::ui::GutterDrag;
use crate::ui::SourceDocument;

#[derive(Clone, Copy)]
enum DeletionClickOrigin {
    Code,
    Foreign,
}

fn sticky_covers(rects: &[Option<egui::Rect>; 2], pos: egui::Pos2) -> bool {
    rects.iter().flatten().any(|rect| rect.contains(pos))
}

impl crate::ui::CodeState {
    pub(super) fn sync_input_view(
        &mut self,
        center: &crate::ui::SourceDocument,
        mode: crate::ui::DiffMode,
        deletion: &mut Option<usize>,
        popup: &mut Option<egui::Rect>,
    ) {
        let key = super::document_key(center, mode);
        if self.view_key == key {
            return;
        }
        let pending = self.remap_pending(center, mode);
        *popup = None;
        super::reset_code_for_view(self, key, deletion);
        self.pending_minimap_scroll = pending;
    }

    pub(super) fn handle_divider(&mut self, input: PointerFrame, ratio: &mut f32) {
        let on_divider = !self.frame.suppress_press
            && input.pos.is_some_and(|pos| {
                self.split_dividers
                    .iter()
                    .any(|divider| divider.contains(pos))
            });
        if input.button.pressed && on_divider {
            self.divider_drag = input.click != ClickKind::Double;
            if !self.divider_drag {
                *ratio = 0.5;
            }
        }
        self.frame.suppress_press |= on_divider || self.divider_drag;
        if self.divider_drag
            && let (Some(pos), Some(track)) = (input.pos, self.split_track)
        {
            *ratio = dragged_before_pane_width_share(track.left(), track.width(), pos.x);
        }
        self.divider_drag &= input.button.down;
    }
}

impl crate::ui::ReviewApp {
    fn open_gutter_draft(
        &mut self,
        ctx: &egui::Context,
        drag: &GutterDrag,
        action: Option<crate::shell::ComposerMode>,
    ) {
        let Some(path) = self
            .session
            .as_ref()
            .and_then(crate::ui::app::selected_path)
            .map(str::to_owned)
        else {
            return;
        };
        let split = self.painted_diff_mode() == crate::ui::DiffMode::Split
            && self.session.as_ref().is_some_and(|session| {
                matches!(session.center, crate::ui::SourceDocument::Diff { .. })
            });
        let origin = if split && drag.side == 0 {
            crate::diff::SourceSide::Before
        } else {
            crate::diff::SourceSide::After
        };
        if self
            .draft
            .as_ref()
            .is_some_and(crate::shell::InlineDraft::has_text)
        {
            self.inline_draft_flags.draft_scroll = true;
            self.inline_draft_flags.draft_focus = true;
            return;
        }
        let mut draft =
            crate::shell::InlineDraft::from_lines(&path, drag.anchor, drag.head, origin);
        draft.mode = action.unwrap_or_else(|| crate::ui::inline_annotations::initial_mode(ctx));
        self.pin_review_address(&mut draft);
        if self.nav_mode == crate::ui::NavMode::Zen {
            // A plain file stays unified even when Split is the saved diff preference.
            let layout = if split {
                crate::ui::DiffMode::Split
            } else {
                crate::ui::DiffMode::Unified
            };
            self.nav.sync_diff_layout_for_side(layout, Some(drag.side));
            self.nav
                .adopt_line_selection(draft.start_line, draft.end_line);
            draft.source = crate::shell::DraftSource::Zen;
            self.nav
                .set_composer_mode(draft.mode, None, self.frame_time);
        }
        self.draft = Some(draft);
        self.inline_draft_flags.draft_scroll = true;
        self.inline_draft_flags.draft_focus = true;
    }

    fn sync_code_view_key(&mut self) {
        // While the left pane is closing, the rows on screen are still split.
        // Keying off the target mode would clear the selection every frame.
        let center = self
            .session
            .as_ref()
            .map_or(&crate::ui::SourceDocument::None, |s| &s.center);
        let mode = self.painted_diff_mode();
        self.code.sync_input_view(
            center,
            mode,
            &mut self.open_deletion,
            &mut self.deletion_popup,
        );
    }

    fn update_split_divider_drag(&mut self, input: PointerFrame) {
        // The bars sit on top of a code row. That press is the toolbar or find control, not a drag.
        let over_toolbar = pointer_over_toolbar(self.hover.as_ref(), input.pos);
        let over_find = input
            .pos
            .is_some_and(|pos| self.search.find.covers_pointer(pos));
        let over_pins = input
            .pos
            .is_some_and(|pos| sticky_covers(&self.code.sticky_rects, pos));
        self.code.frame.suppress_press =
            over_toolbar || over_find || over_pins || self.code.over_hunk_bar(input.pos);
        self.code
            .handle_divider(input, &mut self.before_pane_width_share);
        if let Some(pos) = input.pos {
            let near_left =
                self.left_handle_x.is_finite() && (pos.x - self.left_handle_x).abs() <= 4.0;
            let near_context = self
                .context_handle_x
                .is_some_and(|handle| (pos.x - handle).abs() <= 4.0);
            self.code.frame.suppress_press |= near_left || near_context;
        }
    }

    pub(in crate::ui) fn begin_frame_selection(&mut self, ctx: &egui::Context) {
        self.sync_code_view_key();
        self.code.frame.pressed_inside = false;
        let input = pointer_frame(ctx);
        self.update_split_divider_drag(input);
        if self.jump.is_some()
            && input.button.pressed
            && let Some(jump) = &mut self.jump
        {
            jump.place_caret = false;
        }
        let open = SelectionInput {
            code: &mut self.code,
            gutter: &mut self.gutter,
            deletion_popup: self.deletion_popup,
            open_deletion: &mut self.open_deletion,
        }
        .begin(ctx, input);
        if let Some(drag) = &self.gutter {
            self.search.find.focus_side(drag.side);
        }
        if open && let Some(drag) = self.gutter.take() {
            self.open_gutter_draft(ctx, &drag, None);
        }
    }

    pub(in crate::ui) fn finish_frame_selection(&mut self, ctx: &egui::Context) {
        if let Some((drag, action)) = self.code.hunk_action.take() {
            self.search.find.focus_side(drag.side);
            self.open_gutter_draft(ctx, &drag, Some(action));
        }
        let input = pointer_frame(ctx);
        let over_pin_or_find = input.pos.is_some_and(|pos| {
            sticky_covers(&self.code.sticky_rects, pos) || self.search.find.covers_pointer(pos)
        });
        if input.button.pressed
            && !input.modifiers.jump
            && !self.code.frame.pressed_inside
            && !over_pin_or_find
        {
            self.code.focused = false;
        }
        if self.code.frame.pressed_inside {
            ctx.memory_mut(egui::Memory::stop_text_input);
        }
    }

    pub(in crate::ui) fn settle_jump(&mut self, ctx: &egui::Context) {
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
        let mode = self.painted_diff_mode();
        if view_key(session, mode) != jump.view_key {
            return;
        }
        let placed = match &session.center {
            SourceDocument::File { lines, .. } => {
                let row = crate::idx(jump.line.saturating_sub(1));
                lines.get(row).map(|text| match jump.span {
                    Some((start, end)) => {
                        span_selection(text, start, end, row, crate::ui::CodePane::Single)
                    }
                    None => caret_on(text, &jump.name, row, crate::ui::CodePane::Single),
                })
            }
            SourceDocument::Diff { parsed, cache, .. } => {
                let row = crate::idx(jump.line.saturating_sub(1));
                Some(jump_caret(
                    parsed,
                    &cache.unified,
                    mode,
                    row,
                    &jump.name,
                    jump.span,
                    jump.side,
                ))
            }
            SourceDocument::None => None,
        };
        let Some(selection) = placed else {
            return;
        };
        self.code.selection = Some(selection);
        self.code.focused = true;
    }

    pub(in crate::ui) fn copy_selection(&mut self, ctx: &egui::Context) {
        if self.code.quote_menu.is_some()
            && let Some(session) = &self.session
        {
            self.code
                .quote_selection(ctx, &session.center, self.painted_diff_mode());
        }
        let from_menu = self.code.copy_menu;
        self.code.copy_menu = false;
        // eframe turns Ctrl+C and Cmd+C into Event::Copy before a Key event exists.
        // A text editor keeps that event when it is focused. A code selection copies
        // otherwise, including when some other widget still holds focus.
        let copy_keys = ctx.input(|input| {
            input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Copy))
        });
        if !from_menu
            && (!copy_keys
                || ctx.text_edit_focused()
                || self.project_search.input_focused
                || self.find_has_focus(ctx))
        {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let Some(selection) = self.code.selection else {
            return;
        };
        let text = selected_text(session, self.painted_diff_mode(), selection);
        if text.is_empty() {
            return;
        }
        ctx.copy_text(text);
    }
}

/// Both Git and PR documents own the same text, deletion and line drag gestures.
pub(super) struct SelectionInput<'a> {
    pub(super) code: &'a mut crate::ui::CodeState,
    pub(super) gutter: &'a mut Option<GutterDrag>,
    pub(super) deletion_popup: Option<egui::Rect>,
    pub(super) open_deletion: &'a mut Option<usize>,
}

impl SelectionInput<'_> {
    fn handle_deletion_click(&mut self, input: PointerFrame, origin: DeletionClickOrigin) {
        let plain_press = input.button.pressed
            && input.click == ClickKind::Single
            && !input.modifiers.jump
            && !input.modifiers.alt
            && !self.code.frame.suppress_press;
        if !plain_press {
            return;
        }
        let Some(pos) = input.press_origin.or(input.pos) else {
            return;
        };
        let Some(target) = deletion_target(
            &self.code.deletion_marks,
            self.deletion_popup,
            *self.open_deletion,
            pos,
        ) else {
            return;
        };
        let on_gutter = if matches!(origin, DeletionClickOrigin::Code)
            && matches!(target, DeletionClick::Outside)
        {
            gutter_line_at(&self.code.geoms, pos)
        } else {
            None
        };
        let swallow = !matches!(target, DeletionClick::Outside);
        if !matches!(target, DeletionClick::InsideFrame) {
            self.code.deletion_selection = None;
            self.code.deletion_position = super::DeletionPosition::default();
        }
        deletion_click(self.open_deletion, target);
        if swallow || on_gutter.is_some() {
            self.code.frame.suppress_press = true;
        }
        if let Some((side, line)) = on_gutter {
            *self.gutter = Some(GutterDrag {
                anchor: line,
                head: line,
                side,
            });
        }
    }

    fn pointer_claim_for(&self, input: PointerFrame, ownership: PointerOwnership) -> PointerClaim {
        let target = if input
            .pos
            .is_some_and(|pos| gutter_line_at(&self.code.geoms, pos).is_some())
        {
            PointerTarget::Gutter
        } else if input
            .pos
            .is_some_and(|pos| loc_at(&self.code.geoms, pos).is_some())
        {
            PointerTarget::Text
        } else {
            PointerTarget::None
        };
        let activity = if self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging)
        {
            CodeActivity::Selecting
        } else if self.gutter.is_some() {
            CodeActivity::Noting
        } else {
            CodeActivity::Idle
        };
        PointerClaim {
            button: input.button,
            ownership,
            target,
            activity,
            click: input.click,
            jump: input.modifiers.jump,
            alt: input.modifiers.alt,
            suppress: self.code.frame.suppress_press,
        }
    }

    pub(super) fn begin(&mut self, ctx: &egui::Context, input: PointerFrame) -> bool {
        let row_owns = code_row_owns_pointer(ctx, &self.code.geoms, input.pos);
        let mark_owns = deletion_mark_owns_pointer(ctx, &self.code.deletion_marks, input.pos);
        let owner = if row_owns {
            CodePointerOwner::CodeRow
        } else if mark_owns {
            CodePointerOwner::DeletionMark
        } else {
            CodePointerOwner::None
        };
        let other_owns = other_widget_owns(ctx, owner);
        let fallback = if input.button.pressed || input.click == ClickKind::Double {
            OriginFallback::UsePos
        } else {
            OriginFallback::Strict
        };
        let press_in_code =
            press_started_in_code(input.press_origin, input.pos, fallback, self.code.viewport);
        let origin = if press_in_code && !other_owns {
            DeletionClickOrigin::Code
        } else {
            DeletionClickOrigin::Foreign
        };
        // A Copy menu can extend past the edge of the deletion frame.
        if self.code.deletion_selection.is_none() || !egui::Popup::is_any_open(ctx) {
            self.handle_deletion_click(input, origin);
        }
        let ownership = PointerOwnership {
            press_in_code,
            code_owns_pointer: row_owns,
            other_owns_pointer: other_owns,
        };
        let intent = pointer_intent(self.pointer_claim_for(input, ownership));
        match intent {
            PointerIntent::None | PointerIntent::OpenReview => {}
            PointerIntent::SelectText => {
                if let Some(pos) = input.pos
                    && let Some(hit) = loc_at(&self.code.geoms, pos)
                {
                    let extend = if input.modifiers.shift {
                        SelectionExtend::Extend
                    } else {
                        SelectionExtend::Replace
                    };
                    apply_press(&mut self.code.selection, hit, extend);
                    self.code.focused = true;
                    self.code.frame.pressed_inside = true;
                    ctx.memory_mut(egui::Memory::stop_text_input);
                }
            }
            PointerIntent::DragText => {
                if let Some(pos) = input.pos {
                    let side = self
                        .code
                        .selection
                        .map(|selection| selection.display_pane.index());
                    if let Some(side) = side
                        && let Some(loc) = loc_on_side(&self.code.geoms, pos, side)
                        && let Some(selection) = &mut self.code.selection
                    {
                        selection.head = loc;
                    }
                }
            }
            PointerIntent::StartReview => {
                if let Some(pos) = input.pos
                    && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
                {
                    *self.gutter = Some(GutterDrag {
                        anchor: line,
                        head: line,
                        side,
                    });

                    self.code.frame.suppress_press = true;
                }
            }
        }
        if let Some(pos) = input.pos
            && let Some(drag) = self.gutter.as_mut()
            && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
            && side == drag.side
        {
            drag.head = line;
        }
        // A missed release must not leave the toolbar hidden.
        if !input.button.down
            && let Some(selection) = &mut self.code.selection
        {
            selection.dragging = false;
        }
        self.gutter.is_some() && !input.button.down
    }
}
