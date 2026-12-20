//! Isolated input state for a diff that has no local checkout or symbol index.
use super::{
    Center, CenterChrome, CenterPaint, Cmd, CodeState, DiffMode, LineWrap, SplitDividerState,
    paint_document,
};
use crate::ui::{FileHighlights, ScrollPolicy, ScrollRequest, worker::Worker};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(in crate::ui) struct PatchState {
    code: CodeState,
    document: Option<u64>,
    job: Option<Worker<FileHighlights>>,
    colors: Option<FileHighlights>,
    pub(in crate::ui) split: bool,
    pub(in crate::ui) reveal: bool,
    pub(in crate::ui) ratio: Option<f32>,
    deletion: Option<usize>,
    popup: Option<egui::Rect>,
    pub(in crate::ui) wrap: LineWrap,
}

impl PatchState {
    pub(in crate::ui) fn clear_document(&mut self) {
        *self = Self {
            split: self.split,
            ratio: self.ratio,
            wrap: self.wrap,
            ..Self::default()
        };
    }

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
            self.clear_document();
            ui.monospace(path);
            ui.weak(crate::diff::empty_diff_message(parsed).unwrap_or_default());
            return None;
        }
        self.sync_colors(ui.ctx(), *id, path, parsed);
        let (mode, layout) = if self.split {
            (DiffMode::Split, crate::diff::DiffLayout::Split)
        } else {
            (DiffMode::Unified, crate::diff::DiffLayout::Unified)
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
            self.colors.as_ref(),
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

    fn sync_colors(
        &mut self,
        ctx: &egui::Context,
        id: u64,
        path: &str,
        parsed: &Arc<crate::diff::ParsedDiff>,
    ) {
        if self.document != Some(id) {
            self.document = Some(id);
            self.colors = None;
            self.job = None;
            if crate::highlight::can_highlight(path) {
                let parsed = Arc::clone(parsed);
                let path = path.to_owned();
                self.job = Worker::start("patch-colors", ctx.clone(), move |cancel| {
                    patch_colors(path, &parsed, cancel)
                })
                .ok();
            }
        }
        if let Some(Ok(colors)) = Worker::poll(&mut self.job) {
            self.colors = Some(colors);
        }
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

// Use only the supplied fragments. Padding up to a remote hunk's line number
// could allocate an entire file for a two-line patch.
fn patch_colors(
    path: String,
    parsed: &crate::diff::ParsedDiff,
    cancel: &AtomicBool,
) -> FileHighlights {
    let side = |old: bool| {
        let mut source = String::new();
        let mut numbers: Vec<u32> = Vec::new();
        let mut lines = Vec::new();
        // A missing region may close a comment or string opened in an earlier hunk.
        let mut flush = |source: &mut String| {
            let fragment = crate::highlight::highlight_source(&path, source)?;
            lines.extend(fragment.lines);
            source.clear();
            Some(())
        };
        for line in &parsed.lines {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(number) = if old { line.old_no } else { line.new_no } {
                if numbers
                    .last()
                    .is_some_and(|n| n.checked_add(1) != Some(number))
                {
                    flush(&mut source)?;
                }
                numbers.push(number);
                source.push_str(&line.text);
                source.push('\n');
            }
        }
        if source.is_empty() || cancel.load(Ordering::Relaxed) {
            return None;
        }
        flush(&mut source)?;
        Some(Arc::new(crate::highlight::Highlighted {
            lines,
            source_lines: Some(numbers),
        }))
    };
    FileHighlights {
        new_side: side(false),
        old_side: side(true),
        path,
    }
}

#[test]
fn remote_patch_colors_use_original_numbers_on_both_sides() {
    let parsed =
        crate::diff::parse_unified("@@ -200000,1 +300000,1 @@\n-fn before() {}\n+fn after() {}");
    let colors = patch_colors("code.rs".into(), &parsed, &AtomicBool::new(false));
    for (side, n) in [(colors.old_side, 200_000), (colors.new_side, 300_000)] {
        assert_eq!(side.as_ref().unwrap().lines.len(), 1);
        assert!(
            super::line_tokens(side.as_deref(), Some(n))
                .iter()
                .any(|t| t.kind == crate::highlight::TokenKind::Keyword)
        );
        assert_eq!(super::line_tokens(side.as_deref(), Some(1)), []);
    }
}
