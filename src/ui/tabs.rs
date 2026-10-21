//! Tabs and the jump history stored on each tab.

use super::Center;
use super::Cmd;
use super::CodeSelection;
use super::DiffMode;
use super::JumpLoad;

/// A jump keeps the whole file, same as selecting the file from the change list.
pub(super) const JUMP_DIFF_CONTEXT: u32 = crate::git::FULL_FILE_CONTEXT;

/// A jump that starts in the diff asks for a diff of the target file.
pub(super) fn jump_load(from_diff: bool, path: &str, line: u32, name: &str) -> JumpLoad {
    if from_diff {
        JumpLoad::Diff {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
            context: JUMP_DIFF_CONTEXT,
        }
    } else {
        JumpLoad::File {
            path: path.to_owned(),
            line,
            name: name.to_owned(),
        }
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
            review: session.review_branch.clone(),
            base: session.base_branch.clone(),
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
        from_diff: bool,
    ) -> crate::shell::ViewSnapshot {
        let mut view = self.capture();
        if view.path != path {
            view.split_ratio = 0.5;
        }
        path.clone_into(&mut view.path);
        view.kind = if from_diff {
            crate::shell::ViewKind::Diff
        } else {
            crate::shell::ViewKind::File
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

    pub(super) fn navigate(&mut self, dest: crate::shell::ViewSnapshot, new_tab: bool) {
        self.sync_tab();
        if new_tab {
            self.tabs.open_new(dest.clone());
            self.selections.push(None);
            self.restore(&dest, None, true);
        } else {
            self.tabs.record_jump(dest.clone());
            self.restore(&dest, None, true);
        }
    }

    /// Record `dest` as the current visit. An exact match of the current entry is left as it is.
    pub(super) fn remember_visit(&mut self, dest: crate::shell::ViewSnapshot) {
        self.sync_tab();
        if self.tabs.active().view.same_place(&dest) {
            return;
        }
        self.navigate(dest, false);
    }

    pub(super) fn restore(
        &mut self,
        view: &crate::shell::ViewSnapshot,
        selection: Option<CodeSelection>,
        force_scroll: bool,
    ) {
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
            self.assign_branches(&view.base, &view.review);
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
                        match jump_load(true, &view.path, line, &view.name) {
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

    pub(super) fn assign_branches(&mut self, base: &str, review: &str) {
        let same = self
            .session
            .as_ref()
            .is_some_and(|session| session.base_branch == base && session.review_branch == review);
        if same {
            return;
        }
        if let Some(session) = &mut self.session {
            base.clone_into(&mut session.base_branch);
            review.clone_into(&mut session.review_branch);
        }
        let (root, base, review) = {
            let Some(session) = &self.session else {
                return;
            };
            (
                session.root.clone(),
                session.base_branch.clone(),
                session.review_branch.clone(),
            )
        };
        match crate::git::compare(&root, &base, &review) {
            Ok(compared) => {
                if let Some(session) = &mut self.session {
                    session.changes = compared.files;
                    session.three_dot = compared.three_dot;
                    session.compare_note = compared.note;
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
        self.restore(&previous, None, true);
    }

    pub(super) fn select_earlier_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_earlier(index) else {
            return;
        };
        self.restore(&view, None, true);
    }

    pub(super) fn select_later_visit(&mut self, index: usize) {
        self.sync_tab();
        let Some(view) = self.tabs.select_later(index) else {
            return;
        };
        self.restore(&view, None, true);
    }

    pub(super) fn go_forward_tab(&mut self) {
        self.sync_tab();
        let Some(next) = self.tabs.go_forward() else {
            return;
        };
        self.restore(&next, None, true);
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
        self.restore(&view, selection, false);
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
        self.restore(&view, selection, false);
    }

    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            self.history_controls(ui, cmds);
            let active = self.tabs.active_index();
            let count = self.tabs.len();
            let labels: Vec<String> = self
                .tabs
                .tabs()
                .iter()
                .map(|tab| crate::shell::tab_label(&tab.view))
                .collect();
            for (index, label) in labels.into_iter().enumerate() {
                ui.push_id(index, |ui| {
                    if ui
                        .selectable_label(index == active, label)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        cmds.push(Cmd::SelectTab(index));
                    }
                    if count > 1 && ui.small_button("×").on_hover_text("Close tab").clicked() {
                        cmds.push(Cmd::CloseTab(index));
                    }
                });
            }
        });
    }

    /// Back and Forward, each painted as one split button. The gap is only between the two groups.
    fn history_controls(&self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let height = ui.spacing().interact_size.y;
        let radius = ui.visuals().widgets.inactive.corner_radius.nw;
        let gap = ui.spacing().item_spacing.x;
        let probe = history_splits(egui::Pos2::ZERO, height, radius, gap);
        let size = probe.back.bounds().union(probe.forward.bounds()).size();
        let (_, rect) = ui.allocate_space(size);
        let row = history_splits(rect.min, height, radius, gap);
        self.show_split(ui, cmds, HistorySide::Back, row.back);
        self.show_split(ui, cmds, HistorySide::Forward, row.forward);
    }

    fn show_split(
        &self,
        ui: &mut egui::Ui,
        cmds: &mut Vec<Cmd>,
        side: HistorySide,
        split: HistorySplit,
    ) {
        let (icon, fallback, step_tip, menu_tip, step_enabled, labels) = match side {
            HistorySide::Back => (
                "arrow-left",
                "Back",
                "Back in this tab",
                "Earlier views",
                self.tabs.can_back(),
                self.tabs
                    .earlier()
                    .iter()
                    .map(crate::shell::history_label)
                    .collect::<Vec<_>>(),
            ),
            HistorySide::Forward => (
                "arrow-right",
                "Forward",
                "Forward in this tab",
                "Later views",
                self.tabs.can_forward(),
                self.tabs
                    .later()
                    .iter()
                    .map(crate::shell::history_label)
                    .collect::<Vec<_>>(),
            ),
        };
        let menu_enabled = !labels.is_empty();
        let step_sense = if step_enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let menu_sense = if menu_enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let key = side_key(side);
        let mut step = ui.interact(split.step, ui.make_persistent_id((key, "step")), step_sense);
        let mut menu = ui.interact(split.menu, ui.make_persistent_id((key, "menu")), menu_sense);
        if step_enabled {
            step = step.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if menu_enabled {
            menu = menu.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        step = step.on_hover_text(step_tip);
        menu = menu.on_hover_text(menu_tip);
        paint_split(
            ui,
            &SplitPaint {
                split,
                step: &step,
                menu: &menu,
                step_enabled,
                menu_enabled,
                icon,
                fallback,
            },
        );
        if step_enabled && step.clicked() {
            cmds.push(match side {
                HistorySide::Back => Cmd::Back,
                HistorySide::Forward => Cmd::Forward,
            });
        }
        egui::Popup::menu(&menu).show(|ui| {
            ui.set_min_width(220.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (index, label) in labels.iter().enumerate() {
                        if ui
                            .button(label)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            cmds.push(match side {
                                HistorySide::Back => Cmd::SelectEarlier(index),
                                HistorySide::Forward => Cmd::SelectLater(index),
                            });
                        }
                    }
                });
        });
    }
}

#[derive(Clone, Copy)]
enum HistorySide {
    Back,
    Forward,
}

fn side_key(side: HistorySide) -> &'static str {
    match side {
        HistorySide::Back => "back",
        HistorySide::Forward => "forward",
    }
}

/// One history group: a wider step segment and a narrower menu segment that share an edge.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HistorySplit {
    step: egui::Rect,
    menu: egui::Rect,
    outer_radius: u8,
    inner_radius: u8,
}

impl HistorySplit {
    fn bounds(self) -> egui::Rect {
        self.step.union(self.menu)
    }
}

/// Back, then a gap, then Forward. Nothing is inserted inside either pair.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HistorySplitRow {
    back: HistorySplit,
    forward: HistorySplit,
    gap: f32,
}

fn segment_widths(height: f32) -> (f32, f32) {
    let step = height + 10.0;
    let menu = (height * 0.75).min(step * 0.6);
    (step, menu)
}

fn split_pair(origin: egui::Pos2, height: f32, outer_radius: u8) -> HistorySplit {
    let (step_w, menu_w) = segment_widths(height);
    let step = egui::Rect::from_min_size(origin, egui::vec2(step_w, height));
    let menu =
        egui::Rect::from_min_size(egui::pos2(step.max.x, origin.y), egui::vec2(menu_w, height));
    let limit = (height / 2.0).min(menu_w / 2.0).floor().max(0.0) as u8;
    HistorySplit {
        step,
        menu,
        outer_radius: outer_radius.min(limit),
        inner_radius: 0,
    }
}

fn history_splits(origin: egui::Pos2, height: f32, outer_radius: u8, gap: f32) -> HistorySplitRow {
    let back = split_pair(origin, height, outer_radius);
    let forward = split_pair(
        egui::pos2(back.menu.max.x + gap, origin.y),
        height,
        outer_radius,
    );
    HistorySplitRow { back, forward, gap }
}

fn segment_corners(split: HistorySplit, left: bool) -> egui::CornerRadius {
    if left {
        egui::CornerRadius {
            nw: split.outer_radius,
            ne: split.inner_radius,
            sw: split.outer_radius,
            se: split.inner_radius,
        }
    } else {
        egui::CornerRadius {
            nw: split.inner_radius,
            ne: split.outer_radius,
            sw: split.inner_radius,
            se: split.outer_radius,
        }
    }
}

fn segment_fill(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> egui::Color32 {
    if enabled {
        ui.style().interact(response).weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    }
}

fn mark_color(ui: &egui::Ui, response: &egui::Response, enabled: bool) -> egui::Color32 {
    if enabled {
        ui.style().interact(response).fg_stroke.color
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    }
}

fn split_stroke(ui: &egui::Ui, hot: bool) -> egui::Stroke {
    let color = if hot {
        ui.visuals().widgets.hovered.bg_stroke.color
    } else {
        let fill = ui.visuals().widgets.inactive.weak_bg_fill;
        let quiet = ui.visuals().widgets.noninteractive.fg_stroke.color;
        egui::Color32::from_rgb(
            u16::midpoint(u16::from(fill.r()), u16::from(quiet.r())) as u8,
            u16::midpoint(u16::from(fill.g()), u16::from(quiet.g())) as u8,
            u16::midpoint(u16::from(fill.b()), u16::from(quiet.b())) as u8,
        )
    };
    egui::Stroke::new(1.0, color)
}

struct SplitPaint<'a> {
    split: HistorySplit,
    step: &'a egui::Response,
    menu: &'a egui::Response,
    step_enabled: bool,
    menu_enabled: bool,
    icon: &'a str,
    fallback: &'a str,
}

/// Stock buttons each own a rounded frame, so this pair is one rect with two click regions.
fn paint_split(ui: &egui::Ui, paint: &SplitPaint<'_>) {
    let split = paint.split;
    let step = paint.step;
    let menu = paint.menu;
    let step_enabled = paint.step_enabled;
    let menu_enabled = paint.menu_enabled;
    let icon = paint.icon;
    let fallback = paint.fallback;
    let painter = ui.painter();
    let bounds = split.bounds();
    let outline = egui::CornerRadius::same(split.outer_radius);
    painter.rect(
        bounds,
        outline,
        ui.visuals().widgets.inactive.weak_bg_fill,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    if step_enabled && (step.hovered() || step.is_pointer_button_down_on()) {
        painter.rect(
            split.step,
            segment_corners(split, true),
            segment_fill(ui, step, true),
            egui::Stroke::NONE,
            egui::StrokeKind::Inside,
        );
    }
    if menu_enabled && (menu.hovered() || menu.is_pointer_button_down_on()) {
        painter.rect(
            split.menu,
            segment_corners(split, false),
            segment_fill(ui, menu, true),
            egui::Stroke::NONE,
            egui::StrokeKind::Inside,
        );
    }
    let hot = (step_enabled && step.hovered()) || (menu_enabled && menu.hovered());
    let stroke = split_stroke(ui, hot);
    let seam = split.step.max.x;
    let inset = stroke.width;
    painter.line_segment(
        [
            egui::pos2(seam, bounds.min.y + inset),
            egui::pos2(seam, bounds.max.y - inset),
        ],
        stroke,
    );
    painter.rect(
        bounds,
        outline,
        egui::Color32::TRANSPARENT,
        stroke,
        egui::StrokeKind::Inside,
    );
    paint_mark(
        ui,
        split.step,
        icon,
        fallback,
        16.0,
        mark_color(ui, step, step_enabled),
    );
    paint_mark(
        ui,
        split.menu,
        "caret-down",
        "",
        11.0,
        mark_color(ui, menu, menu_enabled),
    );
}

fn paint_mark(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: &str,
    fallback: &str,
    size: f32,
    color: egui::Color32,
) {
    let painter = ui.painter();
    match super::app::phosphor_icon(icon) {
        Some((glyph, mut font)) => {
            font.size = size;
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                font,
                color,
            );
        }
        None if icon == "caret-down" => {
            let tri = egui::Rect::from_center_size(rect.center(), egui::vec2(8.0, 5.0));
            painter.add(egui::Shape::rotated_triangle(tri, 0.0, color));
        }
        None => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                fallback,
                egui::FontId::proportional(size),
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn diff_origin_jump_asks_for_a_diff() {
        match super::jump_load(true, "src/lib.rs", 12, "added") {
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
        match super::jump_load(false, "src/lib.rs", 4, "kept") {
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

    #[test]
    fn history_controls_are_two_split_groups() {
        let row = super::history_splits(egui::pos2(4.0, 8.0), 20.0, 6, 8.0);
        assert!(row.gap > 0.0);
        for split in [row.back, row.forward] {
            assert!(split.menu.width() < split.step.width());
            assert_eq!(split.step.height(), split.menu.height());
            assert_eq!(split.step.max.x, split.menu.min.x);
            assert_eq!(split.inner_radius, 0);
            assert!(split.outer_radius > 0);
            let left = super::segment_corners(split, true);
            let right = super::segment_corners(split, false);
            assert_eq!(left.ne, 0);
            assert_eq!(left.se, 0);
            assert_eq!(left.nw, split.outer_radius);
            assert_eq!(right.nw, 0);
            assert_eq!(right.sw, 0);
            assert_eq!(right.ne, split.outer_radius);
        }
        assert_eq!(row.forward.step.min.x - row.back.menu.max.x, row.gap);
        assert!(row.back.bounds().max.x < row.forward.bounds().min.x);
    }
}
