//! Isolated input state for a diff that has no local checkout or symbol index.
use super::{
    Center, CenterChrome, CenterPaint, Cmd, CodeState, DiffMode, LineWrap, SplitDividerState,
    paint_document,
};
use crate::ui::{ScrollPolicy, ScrollRequest};

#[derive(Default)]
pub(in crate::ui) struct PatchState {
    code: CodeState,
    pub(in crate::ui) split: bool,
    pub(in crate::ui) reveal: bool,
    pub(in crate::ui) ratio: Option<f32>,
    deletion: Option<usize>,
    popup: Option<egui::Rect>,
    pub(in crate::ui) wrap: LineWrap,
}

impl PatchState {
    pub(in crate::ui) fn show(
        &mut self,
        ui: &mut egui::Ui,
        center: &Center,
        index: Option<usize>,
    ) -> Option<usize> {
        let Center::Diff {
            id,
            parsed,
            cache,
            path,
            ..
        } = center
        else {
            return None;
        };
        if parsed.lines.is_empty() {
            ui.monospace(path);
            ui.weak("GitHub provided no text patch for this file.");
            return None;
        }
        let mode = if self.split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        let layout = if self.split {
            crate::diff::DiffLayout::Split
        } else {
            crate::diff::DiffLayout::Unified
        };
        let mut next_mode = mode;
        let mark = index.and_then(|i| cache.hunk_marks.get(i));
        let reveal = std::mem::take(&mut self.reveal);
        let scroll = mark.filter(|_| reveal).map(|m| {
            ScrollRequest::range(
                crate::diff::hunk_scroll_row(m, layout),
                crate::diff::hunk_scroll_end_row(m, layout),
                ScrollPolicy::Center,
            )
        });
        let mut cmds = Vec::new();
        let mut divider = None;
        let mut track = None;
        self.pointer(ui);
        paint_document(
            ui,
            center,
            CenterPaint {
                session: None,
                mode: &mut next_mode,
                scroll,
                pulse: 0.,
                nav_line_pulse: None,
                nav_split_focus: None,
                zen_level: None,
                code: &mut self.code,
                split_ratio: self.ratio.unwrap_or(0.5),
                divider_drag: SplitDividerState::Idle,
                divider: &mut divider,
                track: &mut track,
                cmds: &mut cmds,
                tab_id: *id,
                occurrence: None,
                mark_pane: None,
                symbol_marks: &[],
                pin_washes: &[],
                pins: &[],
                gutter_span: None,
                hunk_at: mark.map_or(0, |m| m.line),
                hunk_index: index,
                note_count: 0,
                find_hits: &[],
                find_active: None,
                find_frame: &mut None,
                open_deletion: &mut self.deletion,
                deletion_popup: &mut self.popup,
                notes: crate::ui::notes::NoteUi {
                    notes: &mut vec![],
                    draft: &mut None,
                    edit_id: &mut None,
                    draft_scroll: &mut false,
                    draft_focus: &mut false,
                    open_list: &mut false,
                },
                hover_bar: None,
                find_bar: None,
                minimap_load_state: crate::ui::minimap::MinimapLoadState::Idle,
                hunk_flash: 0.,
                minimap_flash_line: 0,
                chrome: CenterChrome::Patch,
                line_wrap: self.wrap,
            },
        );
        self.finish(ui, center, mode, divider, track);
        self.split = next_mode == DiffMode::Split;
        if mode != next_mode {
            ui.ctx().request_repaint();
            return index;
        }
        cmds.into_iter().find_map(|cmd| match cmd {
            Cmd::RevealHunk { index, .. } => index,
            _ => None,
        })
    }

    fn pointer(&mut self, ui: &egui::Ui) {
        let input = super::pointer_frame(ui.ctx());
        self.code.frame.suppress_press = false;
        if input.button.pressed
            && let Some(pos) = input.pos
            && let Some(target) = super::deletions::deletion_target(
                &self.code.deletion_marks,
                self.popup,
                self.deletion,
                pos,
            )
        {
            crate::diff::deletion_click(&mut self.deletion, target);
        }
        if let Some(sel) = &mut self.code.selection
            && sel.dragging
        {
            if let Some(pos) = input.pos
                && let Some(loc) = super::selection::loc_on_side(&self.code.geoms, pos, sel.side)
            {
                sel.head = loc;
            }
            sel.dragging = input.button.down;
        }
    }
    fn finish(
        &mut self,
        ui: &mut egui::Ui,
        center: &Center,
        mode: DiffMode,
        divider: Option<egui::Rect>,
        track: Option<egui::Rect>,
    ) {
        if let (Some(rect), Some(track)) = (divider, track) {
            let response = ui
                .interact(
                    rect,
                    ui.scope_id().with("patch-divider"),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            if response.double_clicked() {
                self.ratio = None;
            } else if response.dragged()
                && let Some(pos) = response.interact_pointer_pos()
            {
                self.ratio = Some(super::dragged_split_ratio(
                    track.left(),
                    track.width(),
                    pos.x,
                ));
            }
        }
        if (std::mem::take(&mut self.code.copy_menu)
            || !ui.ctx().egui_wants_keyboard_input()
                && ui.input(|i| i.events.contains(&egui::Event::Copy)))
            && let Some(sel) = self.code.selection
        {
            let lines = super::selection::center_lines(center, mode, sel.side);
            let refs = lines.iter().map(String::as_str).collect::<Vec<_>>();
            ui.ctx()
                .copy_text(super::selection::range_text(&refs, sel.anchor, sel.head));
        }
    }
}
