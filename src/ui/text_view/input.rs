//! Per-frame input on the code view: selection, jumps, copy, and the toolbar.

use super::deletions::deletion_target;
use super::dragged_split_ratio;
use super::hover::pointer_over_toolbar;
use super::hover::toolbar_pose;
use super::pointer::PointerClaim;
use super::pointer::PointerIntent;
use super::pointer::code_row_owns_pointer;
use super::pointer::deletion_mark_owns_pointer;
use super::pointer::other_widget_owns;
use super::pointer::pointer_frame;
use super::pointer::pointer_intent;
use super::pointer::press_started_in_code;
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
use crate::ui::Center;
use crate::ui::Cmd;
use crate::ui::GutterDrag;

impl crate::ui::ReviewApp {
    fn open_gutter_draft(&mut self) {
        let Some(drag) = self.gutter.take() else {
            return;
        };
        let Some(path) = self
            .session
            .as_ref()
            .and_then(crate::ui::sidebar::selected_path)
            .map(str::to_owned)
        else {
            return;
        };
        let split = self.diff_mode == crate::ui::DiffMode::Split
            && self
                .session
                .as_ref()
                .is_some_and(|session| matches!(session.center, crate::ui::Center::Diff { .. }));
        let mut draft = crate::shell::NoteDraft::from_lines(
            &path,
            drag.anchor,
            drag.head,
            drag.side,
            split && drag.side == 0,
        );
        if let Some(oid) = self.diff_commit_oid(drag.side) {
            draft.address = crate::symbols::line_note_address(
                Some(&oid),
                &path,
                draft.start_line,
                draft.end_line,
            );
        }
        self.draft = Some(draft);
        self.draft_scroll = true;
        self.draft_focus = true;
    }

    pub(in crate::ui) fn begin_frame_selection(&mut self, ctx: &egui::Context) {
        let key = match &self.session {
            Some(session) => view_key(session, self.diff_mode),
            None => "none".to_owned(),
        };
        if self.code.view_key != key {
            self.code.view_key = key;
            self.code.selection = None;
            self.code.geoms.clear();
            self.code.deletion_marks.clear();
            self.code.focused = false;
            self.open_deletion = None;
            self.deletion_popup = None;
        }
        self.code.pressed_inside = false;
        let input = pointer_frame(ctx);
        // The bars sit on top of a code row. That press is the toolbar or find control, not a drag.
        let over_find = input.pos.is_some_and(|pos| self.find.covers_pointer(pos));
        self.code.suppress_press =
            pointer_over_toolbar(self.hover.as_ref(), input.pos) || over_find;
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
        let row_owns = code_row_owns_pointer(ctx, &self.code.geoms, input.pos);
        let mark_owns = deletion_mark_owns_pointer(ctx, &self.code.deletion_marks, input.pos);
        let other_owns = other_widget_owns(ctx, row_owns, mark_owns);
        let press_in_code = press_started_in_code(
            input.press_origin,
            input.pos,
            input.pressed || input.double,
            self.code.viewport,
        );
        let foreign = !press_in_code || other_owns;
        let plain_press = input.pressed
            && !input.double
            && !input.jump
            && !input.alt
            && !self.code.suppress_press;
        if plain_press
            && let Some(pos) = input.pos
            && let Some(target) = deletion_target(
                &self.code.deletion_marks,
                self.deletion_popup,
                self.open_deletion,
                pos,
            )
        {
            let on_gutter = if !foreign && matches!(target, DeletionClick::Outside) {
                gutter_line_at(&self.code.geoms, pos)
            } else {
                None
            };
            let swallow = !matches!(target, DeletionClick::Outside);
            deletion_click(&mut self.open_deletion, target);
            if swallow || on_gutter.is_some() {
                self.code.suppress_press = true;
            }
            if let Some((side, line)) = on_gutter {
                self.gutter = Some(GutterDrag {
                    anchor: line,
                    head: line,
                    side,
                });
                self.find.focus_side(side);
            }
        }
        let claim = PointerClaim {
            pressed: input.pressed,
            down: input.down,
            released: input.released,
            press_in_code,
            code_owns_pointer: row_owns,
            other_owns_pointer: other_owns,
            over_text: input
                .pos
                .is_some_and(|pos| loc_at(&self.code.geoms, pos).is_some()),
            over_gutter: input
                .pos
                .is_some_and(|pos| gutter_line_at(&self.code.geoms, pos).is_some()),
            selecting: self
                .code
                .selection
                .as_ref()
                .is_some_and(|selection| selection.dragging),
            noting: self.gutter.is_some(),
            jump: input.jump,
            alt: input.alt,
            double_click: input.double,
            suppress: self.code.suppress_press,
        };
        let intent = pointer_intent(claim);
        match intent {
            PointerIntent::None | PointerIntent::OpenNote => {}
            PointerIntent::SelectText => {
                if let Some(pos) = input.pos
                    && let Some(hit) = loc_at(&self.code.geoms, pos)
                {
                    apply_press(&mut self.code.selection, hit, input.shift);
                    self.code.focused = true;
                    self.code.pressed_inside = true;
                    ctx.memory_mut(egui::Memory::stop_text_input);
                }
            }
            PointerIntent::DragText => {
                if let Some(pos) = input.pos {
                    let side = self.code.selection.map(|selection| selection.side);
                    if let Some(side) = side
                        && let Some(loc) = loc_on_side(&self.code.geoms, pos, side)
                        && let Some(selection) = &mut self.code.selection
                    {
                        selection.head = loc;
                    }
                }
            }
            PointerIntent::StartNote => {
                if let Some(pos) = input.pos
                    && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
                {
                    self.gutter = Some(GutterDrag {
                        anchor: line,
                        head: line,
                        side,
                    });
                    self.find.focus_side(side);
                    self.code.suppress_press = true;
                }
            }
        }
        if let Some(pos) = input.pos
            && let Some(drag) = &mut self.gutter
            && let Some((side, line)) = gutter_line_at(&self.code.geoms, pos)
            && side == drag.side
        {
            drag.head = line;
        }
        if matches!(intent, PointerIntent::OpenNote)
            || (matches!(intent, PointerIntent::StartNote) && !input.down)
        {
            self.open_gutter_draft();
        }
        // A missed release must not leave the toolbar hidden.
        if !input.down
            && let Some(selection) = &mut self.code.selection
        {
            selection.dragging = false;
        }
    }

    pub(in crate::ui) fn finish_frame_selection(&mut self, ctx: &egui::Context) {
        let input = pointer_frame(ctx);
        if input.pressed && !input.jump && !self.code.pressed_inside {
            self.code.focused = false;
        }
        if self.code.pressed_inside {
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

    pub(in crate::ui) fn copy_selection(&mut self, ctx: &egui::Context) {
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
        if !from_menu && (!copy_keys || path_focused || self.find_has_focus(ctx)) {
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

    pub(in crate::ui) fn toolbar(
        &mut self,
        ctx: &egui::Context,
        cmds: &mut Vec<Cmd>,
    ) -> Option<egui::Rect> {
        let hover = self.hover.clone()?;
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let (pos, pivot) = toolbar_pose(hover.token, ctx.viewport_rect(), hover.bar, pointer);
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
                            cmds.push(Cmd::CallPath {
                                name: hover.name,
                                file: hover.file.clone(),
                                line: hover.line,
                                explain: hover.explain,
                            });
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
