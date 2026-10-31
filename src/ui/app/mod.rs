//! The eframe app: construction, the per-frame layout, and the top and status bars.

use super::Center;
use super::Cmd;
use super::CodeState;
use super::DiffMode;
use super::JUMP_SECS;
use super::JumpMotion;
use super::MenuPick;
use super::SideTab;
use crate::ui::kit::column_ui;
use layout::CENTER_MIN;
use layout::EXPLAIN_MIN;
use layout::LEFT_MAX;
use layout::LEFT_MIN;
use layout::clamp_width;
use layout::column_drag;
use layout::column_rects;
use layout::column_widths;
use layout::handle_rect;
use layout::jump_pulse;

mod commands;
pub(super) mod events;
mod find_bar;
mod jobs;
mod layout;
mod picker;
mod session;

pub(super) use picker::FolderBrowse;
pub(super) use session::selected_path;

impl super::ReviewApp {
    pub fn new(path: Option<String>) -> Self {
        let path_input = path.unwrap_or_default();
        let mut app = Self {
            path_input,
            session: None,
            error: None,
            side_tab: SideTab::Changes,
            diff_mode: DiffMode::Unified,
            explain_ui: super::explain::ExplainUiState::default(),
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
            before_edge: None,
            tabs: crate::shell::TabStrip::new(crate::shell::ViewSnapshot::blank()),
            selections: vec![None],
            restoring: false,
            hunk_at: 0,
            notes: Vec::new(),
            draft: None,
            notes_open: false,
            draft_scroll: false,
            draft_focus: false,
            gutter: None,
            open_deletion: None,
            deletion_popup: None,
            occurrence: None,
            note_edit_id: None,
            find: super::find::FindState::default(),
            find_frame: None,
            analysis_wait: None,
            analysis_cancel: None,
            analysis_note: String::new(),
        };
        if !app.path_input.is_empty() {
            app.open_input();
        }
        app
    }

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Reviewable").strong());
            let edit = egui::TextEdit::singleline(&mut self.path_input)
                .desired_width(280.0)
                .hint_text("Path to a repository");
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
                events::branches(ui, session, cmds);
            }
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let analysis_note = self.analysis_note.clone();
        let analysis_running = self.analysis_wait.is_some();
        ui.horizontal(|ui| {
            if let Some(error) = &self.error {
                ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(255, 170, 170)));
            } else if let Some(session) = &self.session {
                let trust = session.trust;
                let truncated = session.tree_truncated;
                ui.label(&session.compare_note);
                if truncated {
                    ui.label("Some folders are not listed.");
                }
                match trust {
                    crate::analysis::TrustChoice::Ask => {
                        ui.label("Choose whether to trust this project.");
                    }
                    crate::analysis::TrustChoice::Syntax => {
                        ui.label("Names only");
                        if ui.button("Trust project").clicked() {
                            cmds.push(Cmd::TrustProject);
                        }
                    }
                    crate::analysis::TrustChoice::Trusted => {
                        if !analysis_note.is_empty() {
                            resolving_status(ui, &analysis_note, analysis_running);
                        }
                        if ui.button("Names only").clicked() {
                            cmds.push(Cmd::SyntaxOnly);
                        }
                    }
                }
            } else {
                ui.label("No repository open.");
            }
        });
    }

    /// Move the hover to the symbol's current row, or drop it when that row
    /// has scrolled out of the pane. The stored screen rect is not reused.
    fn place_hover(&mut self, path: Option<&str>) {
        let Some((line, anchor, same_file)) = self.hover.as_ref().map(|hover| {
            (
                hover.line,
                super::text_view::HoverAnchor {
                    line: hover.line.unwrap_or(0),
                    side: hover.side,
                    start: hover.start,
                    end: hover.end,
                },
                path.is_some_and(|path| path == hover.file),
            )
        }) else {
            return;
        };
        let next = if same_file && line.is_some() {
            self.code.viewport.and_then(|viewport| {
                super::text_view::relocated_token(anchor, &self.code.geoms, viewport)
            })
        } else {
            None
        };
        if let Some(token) = next {
            if let Some(hover) = &mut self.hover {
                hover.token = token;
            }
        } else {
            self.hover = None;
        }
    }

    /// Occurrences of the settled hover, in the open file.
    ///
    /// The line on screen has to be that indexed line.
    fn symbol_occurrence_marks(&self) -> Vec<crate::symbols::SymbolMark> {
        let Some(hover) = &self.hover else {
            return Vec::new();
        };
        let Some(line) = hover.line else {
            return Vec::new();
        };
        let Some(session) = &self.session else {
            return Vec::new();
        };
        if !session.index_ready {
            return Vec::new();
        }
        let Some(shown) = shown_hover_line(session, hover, self.diff_mode) else {
            return Vec::new();
        };
        let Some(indexed) = session.index.line_text(&hover.file, line) else {
            return Vec::new();
        };
        if shown != indexed {
            return Vec::new();
        }
        let byte = super::text_view::column_byte(indexed, hover.start);
        session
            .index
            .occurrence_marks(&hover.file, line, byte, &hover.name)
    }
}

fn shown_hover_line<'a>(
    session: &'a super::Session,
    hover: &super::Hover,
    mode: super::DiffMode,
) -> Option<&'a str> {
    let line = hover.line?;
    match &session.center {
        super::Center::File { path, lines, .. } if path == &hover.file => lines
            .get(usize::try_from(line.saturating_sub(1)).ok()?)
            .map(String::as_str),
        super::Center::Diff { path, parsed, .. } if path == &hover.file => {
            let want_old = mode == super::DiffMode::Split && hover.side == 0;
            parsed.lines.iter().find_map(|row| {
                let hit = if want_old {
                    row.old_no == Some(line)
                } else {
                    row.new_no == Some(line)
                };
                hit.then_some(row.text.as_str())
            })
        }
        _ => None,
    }
}

/// Status text, and a mark while name resolution is still running.
///
/// The mark does not ask for frames. `poll_analysis` already requests one
/// every 120ms until the thread finishes.
fn resolving_status(ui: &mut egui::Ui, note: &str, running: bool) {
    if running {
        paint_resolving_spinner(ui);
    }
    ui.label(note);
}

fn paint_resolving_spinner(ui: &mut egui::Ui) {
    const SIZE: f32 = 12.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(SIZE, SIZE), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let time = ui.input(|input| input.time);
    let radius = (SIZE * 0.5) - 1.5;
    let points = resolving_spinner_points(rect.center(), radius, time);
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(1.5, ui.visuals().weak_text_color()),
    ));
}

fn resolving_spinner_points(center: egui::Pos2, radius: f32, time: f64) -> Vec<egui::Pos2> {
    const POINTS: usize = 10;
    let start = time * std::f64::consts::TAU;
    let sweep = 240f64.to_radians();
    (0..POINTS)
        .map(|index| {
            let angle = start + sweep * (index as f64 / POINTS as f64);
            let (sin, cos) = angle.sin_cos();
            center + radius * egui::vec2(cos as f32, sin as f32)
        })
        .collect()
}

impl eframe::App for super::ReviewApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_index(ctx);
        self.poll_analysis(ctx);
        self.poll_highlight(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.styled {
            ui.ctx().set_visuals(egui::Visuals::dark());
            super::kit::install_fonts(ui.ctx());
            self.styled = true;
        }
        self.sync_find_view();
        self.take_find_shortcut(ui.ctx());
        let mode_now = self.diff_mode;
        let jump_request = self.session.as_mut().and_then(|session| {
            let name = std::mem::take(&mut session.scroll_name);
            if let Some(row) = session.scroll_row.take() {
                session.scroll_line = None;
                return Some((row, name));
            }
            let line = session.scroll_line.take()?;
            let row = match &session.center {
                Center::Diff { parsed, .. } => {
                    super::text_view::diff_row_for_line(parsed, line, mode_now).unwrap_or(1)
                }
                _ => line,
            };
            Some((row, name))
        });
        let jump_key = self
            .session
            .as_ref()
            .map(|session| super::text_view::view_key(session, self.diff_mode));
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
        let ask = self
            .session
            .as_ref()
            .is_some_and(|session| session.trust == crate::analysis::TrustChoice::Ask);
        if ask {
            egui::Panel::top("trust").show(ui, |ui| match super::trust::show(ui) {
                super::trust::TrustBannerEvent::Trust => cmds.push(Cmd::TrustProject),
                super::trust::TrustBannerEvent::Syntax => cmds.push(Cmd::SyntaxOnly),
                super::trust::TrustBannerEvent::None => {}
            });
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, &mut cmds));
        let area = ui.available_rect_before_wrap();
        let widths = column_widths(
            area.width(),
            self.sidebar_width,
            self.explain_width,
            self.explain_ui.expanded,
            self.explain_ui.open,
        );
        let rects = column_rects(area, widths);
        self.left_handle_x = rects.left.right();
        self.explain_handle_x = if self.explain_ui.open && !self.explain_ui.expanded {
            Some(rects.right.left())
        } else {
            None
        };
        column_ui(ui, rects.left, "col-files", |ui| {
            events::sidebar(ui, self.side_tab, self.session.as_ref(), &mut cmds);
        });
        let mut mode = self.diff_mode;
        let mut hit = None;
        let mut divider = None;
        let mut track = None;
        let ratio = self.split_ratio;
        let occurrence = self.occurrence.clone();
        let symbol_marks = self.symbol_occurrence_marks();
        let open_path = self
            .session
            .as_ref()
            .and_then(session::selected_path)
            .map(str::to_owned);
        let gutter_span = self
            .gutter
            .as_ref()
            .map(|drag| {
                let (start, end) = crate::shell::ordered_lines(drag.anchor, drag.head);
                (drag.side, start, end)
            })
            .or_else(|| {
                self.draft.as_ref().and_then(|draft| {
                    if draft.file_level || open_path.as_deref() != Some(draft.path.as_str()) {
                        None
                    } else {
                        Some((draft.side, draft.start_line, draft.end_line))
                    }
                })
            });
        let tab_id = self.tabs.active().id;
        let hunk_at = self.hunk_at;
        let note_count = self.notes.len();
        let mut editor_symbol = None;
        self.show_find_bar(ui);
        let (find_hits, find_active, find_scroll) = self.find_scroll();
        let scroll_line = scroll_line.or(find_scroll);
        column_ui(ui, rects.center, "col-center", |ui| {
            events::tab_bar(ui, &self.tabs, &mut cmds);
            hit = super::text_view::paint_center(
                ui,
                super::text_view::CenterPaint {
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
                    symbol_marks: &symbol_marks,
                    gutter_span,
                    hunk_at,
                    note_count,
                    find_hits: &find_hits,
                    find_active,
                    find_frame: &mut self.find_frame,
                    open_deletion: &mut self.open_deletion,
                    deletion_popup: &mut self.deletion_popup,
                    notes: super::notes::NoteUi {
                        notes: &mut self.notes,
                        draft: &mut self.draft,
                        edit_id: &mut self.note_edit_id,
                        draft_scroll: &mut self.draft_scroll,
                        draft_focus: &mut self.draft_focus,
                        open_list: &mut self.notes_open,
                    },
                    hover_bar: self.hover.as_ref().and_then(|hover| hover.bar),
                },
            );
            editor_symbol = hit.as_ref().map(|hit| hit.name.clone());
        });
        let mut node_hover = None;
        column_ui(ui, rects.right, "col-explain", |ui| {
            if self.explain_ui.open {
                node_hover = events::explain(
                    ui,
                    &mut self.explain_ui,
                    self.session.as_ref(),
                    editor_symbol.as_deref(),
                    &mut cmds,
                );
            } else if ui.button("›").on_hover_text("Show explain").clicked() {
                self.explain_ui.open = true;
            }
        });
        self.occurrence = node_hover
            .as_deref()
            .map(crate::shell::symbol_name_from_node)
            .map(str::to_owned);
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        if !self.explain_ui.expanded {
            ui.painter()
                .vline(rects.left.right(), area.y_range(), stroke);
            ui.painter()
                .vline(rects.right.left(), area.y_range(), stroke);
        }
        if !self.explain_ui.expanded
            && let Some(x) = column_drag(ui, "handle-left", handle_rect(rects.left.right(), area))
        {
            self.sidebar_width = (x - area.left()).clamp(LEFT_MIN, LEFT_MAX);
        }
        if self.explain_ui.open
            && !self.explain_ui.expanded
            && let Some(x) =
                column_drag(ui, "handle-explain", handle_rect(rects.right.left(), area))
        {
            let max_explain = (area.width() - LEFT_MIN - CENTER_MIN).max(EXPLAIN_MIN);
            self.explain_width = clamp_width(area.right() - x, EXPLAIN_MIN, max_explain);
        }
        ui.advance_cursor_after_rect(area);
        if let Some(icon) = self.find.hover_cursor() {
            ui.ctx().set_cursor_icon(icon);
        }
        if self.code.pressed_inside
            && let Some(selection) = self.code.selection
        {
            self.find.focus_side(selection.side);
        }
        self.diff_mode = mode;
        if mode == DiffMode::Split {
            self.split_divider = divider;
            self.split_track = track;
        } else {
            self.split_divider = None;
            self.split_track = None;
        }
        self.finish_frame_selection(ui.ctx());
        self.place_hover(open_path.as_deref());
        let dragging = self
            .code
            .selection
            .as_ref()
            .is_some_and(|selection| selection.dragging);
        let pointer = ui
            .ctx()
            .input(|input| input.pointer.interact_pos().or(input.pointer.hover_pos()));
        if let Some(hit) = &hit {
            if hit.jump || hit.new_tab {
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                cmds.push(Cmd::Goto {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                    column: hit.column,
                    from_diff,
                    new_tab: hit.new_tab,
                    role: hit.role,
                    explain: hit.explain,
                });
            } else {
                cmds.push(Cmd::Focus {
                    name: hit.name.clone(),
                    file: hit.file.clone(),
                    line: hit.line,
                    column: hit.column,
                    role: hit.role,
                    explain: hit.explain,
                });
            }
        }
        let hover_hit = hit.as_ref().map(|hit| {
            let toolbar_ok = self.session.as_ref().is_some_and(|session| {
                if !session.index_ready {
                    return false;
                }
                if let Some(text) = &hit.removed_line {
                    let lines = match &session.center {
                        Center::Diff { parsed, .. } => parsed.lines.as_slice(),
                        _ => &[],
                    };
                    return super::explain::removed_line_offers_toolbar(
                        &session.index,
                        &hit.file,
                        &hit.name,
                        text,
                        lines,
                    );
                }
                session
                    .index
                    .shows_toolbar(&hit.name, &hit.file, hit.line, hit.column, hit.role)
            });
            super::text_view::HoverHit {
                name: hit.name.clone(),
                file: hit.file.clone(),
                line: hit.line,
                start: hit.start,
                end: hit.end,
                side: hit.side,
                token: hit.token,
                toolbar_ok,
                explain: hit.explain,
            }
        });
        // A scroll with no pointer move still follows the symbol. A different
        // name inside the gap does not replace it. Leaving the region closes
        // the toolbar only once the pane has settled.
        let scrolled = self.code.scrolled;
        self.hover = super::text_view::settle_hover(
            self.hover.take(),
            pointer,
            hover_hit,
            dragging,
            scrolled,
        );
        let toolbar = if dragging {
            None
        } else {
            events::hover_toolbar(ui, self.hover.as_ref(), &mut cmds)
        };
        self.hover = super::text_view::finish_hover(self.hover.take(), pointer, toolbar, scrolled);
        events::folder_picker(ui, self.picker.as_ref(), &mut cmds);
        if self.notes_open {
            events::notes_window(ui, &self.notes, &mut cmds);
        }
        if let Some(pick) = self.code.menu_pick.take() {
            match pick {
                MenuPick::CallPath {
                    name,
                    file,
                    line,
                    explain,
                } => {
                    cmds.push(Cmd::CallPath {
                        name,
                        file,
                        line,
                        explain,
                    });
                }
                MenuPick::Open {
                    name,
                    file,
                    line,
                    column,
                    new_tab,
                    role,
                    explain,
                } => {
                    let from_diff = self
                        .session
                        .as_ref()
                        .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                    cmds.push(Cmd::Goto {
                        name,
                        file,
                        line,
                        column,
                        from_diff,
                        new_tab,
                        role,
                        explain,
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
            && super::text_view::toolbar_underline_name(Some(&hover.name), true).is_some()
        {
            let segment = super::text_view::anchored_underline(hover.token);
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
        if !cmds.is_empty() {
            ui.ctx().request_repaint();
        }
        for cmd in cmds {
            self.apply(cmd);
        }
        self.sync_tab();
    }
}

#[cfg(test)]
mod resolving_mark_tests {
    use std::time::Duration;

    fn paint(running: bool, note: &str, time: f64) -> (Vec<egui::Pos2>, Duration) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(420.0, 48.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            super::resolving_status(ui, note, running);
        });
        let mut points = Vec::new();
        for clipped in &output.shapes {
            spinner_points(&clipped.shape, &mut points);
        }
        let delay = output
            .viewport_output
            .values()
            .map(|viewport| viewport.repaint_delay)
            .min()
            .unwrap_or(Duration::MAX);
        output.drop_without_applying_deltas();
        (points, delay)
    }

    fn spinner_points(shape: &egui::Shape, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Path(path) if path.points.len() == 10 => {
                out.extend(path.points.iter().copied());
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    spinner_points(shape, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn the_spinner_is_shown_only_while_analysis_is_running() {
        let (running, running_delay) = paint(true, "Resolving names…", 0.2);
        let (idle, idle_delay) = paint(false, "Resolving names…", 0.2);
        let (failed, _) = paint(false, "Name resolution stopped.", 0.2);
        assert_eq!(running.len(), 10, "a running analysis draws the mark");
        assert!(idle.is_empty(), "idle status text has no mark");
        assert!(failed.is_empty(), "a failure has no mark");
        assert_eq!(
            running_delay, idle_delay,
            "the mark must not schedule its own frames"
        );
    }

    #[test]
    fn a_later_frame_advances_the_spinner() {
        let (earlier, _) = paint(true, "Resolving names…", 0.0);
        let (later, _) = paint(true, "Resolving names…", 0.25);
        assert_eq!(earlier.len(), 10);
        assert_eq!(later.len(), 10);
        assert_ne!(earlier, later);
    }
}
