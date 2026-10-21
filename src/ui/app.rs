//! App shell, top bar, column layout, and the open repository.

use super::Center;
use super::Cmd;
use super::CodeState;
use super::CursorInfo;
use super::DiffMode;
use super::FileHighlights;
use super::HighlightDone;
use super::HighlightJob;
use super::HighlightWait;
use super::IndexWait;
use super::JUMP_SECS;
use super::JumpMotion;
use super::MenuPick;
use super::Session;
use super::SideTab;
use super::find::FindMatch;
use super::find::FindModel;
use super::find::FindOut;
use super::find::FindPlace;
use crate::diff::LineKind;
use crate::symbols::NameRole;
use crate::symbols::SymbolIndex;
use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::fonts;
use iconflow::try_icon;
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

pub(super) const LEFT_MIN: f32 = 180.0;
pub(super) const LEFT_MAX: f32 = 520.0;
pub(super) const CENTER_MIN: f32 = 360.0;
pub(super) const EXPLAIN_MIN: f32 = 240.0;
pub(super) const EXPLAIN_COLLAPSED: f32 = 36.0;

pub(super) struct ColumnWidths {
    left: f32,
    center: f32,
    right: f32,
}

pub(super) struct ColumnRects {
    left: egui::Rect,
    center: egui::Rect,
    right: egui::Rect,
}

pub(super) fn empty_cursor(name: &str, file: &str, pending_index: bool) -> CursorInfo {
    CursorInfo {
        query: name.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: file.to_owned(),
        pending_index,
    }
}

pub(super) fn browse_start(text: &str) -> PathBuf {
    let entered = PathBuf::from(text.trim());
    if entered.is_dir() {
        entered
    } else if let Some(parent) = entered.parent().filter(|path| path.is_dir()) {
        parent.to_path_buf()
    } else {
        home_dir()
    }
}

pub(super) fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(super) fn child_dirs(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut dirs = Vec::new();
    let entries = std::fs::read_dir(path).map_err(|err| err.to_string())?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        dirs.push(path);
        if dirs.len() >= 400 {
            break;
        }
    }
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    Ok(dirs)
}

/// Partition the area under the top bar into three columns that share edges and do not overlap.
pub(super) fn column_widths(
    total: f32,
    left_pref: f32,
    explain_pref: f32,
    expanded: bool,
    explain_open: bool,
) -> ColumnWidths {
    let total = total.max(0.0);
    if explain_open && expanded {
        return ColumnWidths {
            left: 0.0,
            center: 0.0,
            right: total,
        };
    }
    let mut left = left_pref.clamp(LEFT_MIN, LEFT_MAX);
    let mut right = if explain_open {
        explain_pref.max(EXPLAIN_MIN)
    } else {
        EXPLAIN_COLLAPSED.min(total)
    };
    let mut center = (total - left - right).max(0.0);
    if explain_open && center < CENTER_MIN {
        let need = CENTER_MIN - center;
        let from_right = need.min((right - EXPLAIN_MIN).max(0.0));
        right -= from_right;
        center += from_right;
        let from_left = (CENTER_MIN - center).min((left - LEFT_MIN).max(0.0));
        left -= from_left;
        center += from_left;
    }
    fit_columns(total, false, &mut left, &mut center, &mut right);
    ColumnWidths {
        left,
        center,
        right,
    }
}

pub(super) fn clamp_width(value: f32, min: f32, max: f32) -> f32 {
    if max < min {
        value.min(min).max(0.0)
    } else {
        value.clamp(min, max)
    }
}

pub(super) fn fit_columns(
    total: f32,
    extra_to_explain: bool,
    left: &mut f32,
    center: &mut f32,
    right: &mut f32,
) {
    *left = left.max(0.0);
    *center = center.max(0.0);
    *right = right.max(0.0);
    let sum = *left + *center + *right;
    if sum > total {
        let mut overflow = sum - total;
        let take = overflow.min(*center);
        *center -= take;
        overflow -= take;
        let take = overflow.min(*right);
        *right -= take;
        overflow -= take;
        *left = (*left - overflow).max(0.0);
    }
    let sum = *left + *center + *right;
    if sum < total {
        if extra_to_explain {
            *right += total - sum;
        } else {
            *center += total - sum;
        }
    }
}

#[cfg(test)]
pub(super) fn areas_overlap(left: egui::Rect, right: egui::Rect) -> bool {
    left.left() < right.right()
        && right.left() < left.right()
        && left.top() < right.bottom()
        && right.top() < left.bottom()
}

pub(super) fn column_rects(area: egui::Rect, widths: ColumnWidths) -> ColumnRects {
    let left_right = (area.left() + widths.left).min(area.right());
    let from_center = (left_right + widths.center).min(area.right());
    let from_right = (area.right() - widths.right).max(left_right);
    let center_right = from_center.min(from_right).max(left_right);
    let left = egui::Rect::from_min_max(area.left_top(), egui::pos2(left_right, area.bottom()));
    let center = egui::Rect::from_min_max(
        egui::pos2(left_right, area.top()),
        egui::pos2(center_right, area.bottom()),
    );
    let right = egui::Rect::from_min_max(egui::pos2(center_right, area.top()), area.right_bottom());
    ColumnRects {
        left,
        center,
        right,
    }
}

pub(super) fn column_ui(
    parent: &mut egui::Ui,
    rect: egui::Rect,
    id: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let mut child = parent.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    body(&mut child);
}

pub(super) fn handle_rect(x: f32, area: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(x - 3.0, area.top()),
        egui::pos2(x + 3.0, area.bottom()),
    )
}

pub(super) fn column_drag(ui: &mut egui::Ui, id: &str, rect: egui::Rect) -> Option<f32> {
    let response = ui.interact(rect, egui::Id::unique(id), egui::Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if response.dragged() {
        response.interact_pointer_pos().map(|pos| pos.x)
    } else {
        None
    }
}

pub(super) fn jump_pulse(jump: Option<&JumpMotion>, now: f64) -> f32 {
    let Some(jump) = jump else {
        return 0.0;
    };
    let duration = f64::from(jump.duration).max(0.001);
    let t = ((now - jump.started) / duration).clamp(0.0, 1.0) as f32;
    (t * std::f32::consts::PI).sin()
}

pub(super) fn install_icon_fonts(ctx: &egui::Context) {
    let mut definitions = egui::FontDefinitions::default();
    let fallback_fonts: Vec<String> = definitions.font_data.keys().cloned().collect();
    for font in fonts() {
        definitions.font_data.insert(
            font.family.to_string(),
            std::sync::Arc::new(egui::FontData::from_static(font.bytes)),
        );
        let family = definitions
            .families
            .entry(egui::FontFamily::Name(font.family.into()))
            .or_default();
        family.insert(0, font.family.to_string());
        for fallback in &fallback_fonts {
            if fallback != font.family {
                family.push(fallback.clone());
            }
        }
    }
    super::file_icons::install_file_icon_font(&mut definitions);
    ctx.set_fonts(definitions);
}

pub(super) fn icon_button(ui: &mut egui::Ui, name: &str, tip: &str) -> egui::Response {
    match phosphor_icon(name) {
        Some((glyph, font)) => ui
            .add(egui::Button::new(
                egui::RichText::new(glyph.to_string()).font(font),
            ))
            .on_hover_text(tip),
        None => ui.button(name).on_hover_text(tip),
    }
}

pub(super) fn phosphor_icon(name: &str) -> Option<(char, egui::FontId)> {
    let icon = try_icon(Pack::Phosphor, name, Style::Regular, Size::Regular).ok()?;
    let glyph = char::from_u32(icon.codepoint)?;
    Some((
        glyph,
        egui::FontId::new(16.0, egui::FontFamily::Name(icon.family.into())),
    ))
}

struct FindSnap<'a> {
    key: String,
    split: bool,
    hits: Vec<super::find::TextHit>,
    labels: Vec<&'a str>,
}

impl super::ReviewApp {
    pub fn new(path: Option<String>) -> Self {
        let path_input = path.unwrap_or_default();
        let mut app = Self {
            path_input,
            session: None,
            error: None,
            side_tab: SideTab::Changes,
            diff_mode: DiffMode::Unified,
            explain_open: true,
            explain_expanded: false,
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
        };
        if !app.path_input.is_empty() {
            app.open_input();
        }
        app
    }

    /// The only Session read for the find bar. Hits and labels borrow the open file.
    fn find_model(&self) -> FindSnap<'_> {
        let split = self.diff_mode == DiffMode::Split;
        let Some(session) = &self.session else {
            return FindSnap {
                key: String::new(),
                split,
                hits: Vec::new(),
                labels: Vec::new(),
            };
        };
        let key = super::text_view::view_key(session, self.diff_mode);
        if !self.find.is_open() {
            return FindSnap {
                key,
                split,
                hits: Vec::new(),
                labels: Vec::new(),
            };
        }
        let place = self.find.bar_place();
        let query = self.find.query_on(place);
        let case_sensitive = self.find.case_on(place);
        let side = super::find::place_side(place);
        let hits =
            super::find::hits_on_side(&session.center, self.diff_mode, query, case_sensitive, side);
        let mode = self.diff_mode;
        let labels = hits
            .iter()
            .map(|hit| super::find::line_at(&session.center, mode, hit.row, hit.side))
            .collect();
        FindSnap {
            key,
            split,
            hits,
            labels,
        }
    }

    fn sync_find_view(&mut self) {
        let (key, split, changed) = {
            let snap = self.find_model();
            let changed = !self.find.same_view(&snap.key);
            (snap.key, snap.split, changed)
        };
        if changed {
            super::find::apply(&mut self.find, &FindOut::View { key, split });
        }
    }

    fn take_find_shortcut(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
                || input.consume_key(egui::Modifiers::CTRL, egui::Key::F)
        });
        if !pressed {
            return;
        }
        let place = if self.diff_mode == DiffMode::Split {
            if self.find.focused() == FindPlace::Right {
                FindPlace::Right
            } else {
                FindPlace::Left
            }
        } else {
            FindPlace::Single
        };
        let selection = self.find_selection_query();
        super::find::apply(&mut self.find, &FindOut::Open { place, selection });
        self.code.focused = false;
    }

    /// Selected code for the find shortcut. A caret with no range leaves the query alone.
    fn find_selection_query(&self) -> Option<String> {
        let selection = self.code.selection?;
        if !super::text_view::selection_nonempty(Some(selection)) {
            return None;
        }
        let session = self.session.as_ref()?;
        let text = super::text_view::selected_text(session, self.diff_mode, selection);
        let line = text.split(['\n', '\r']).next().unwrap_or("");
        if line.is_empty() {
            None
        } else {
            Some(line.to_owned())
        }
    }

    fn collect_find_events(&mut self, ui: &mut egui::Ui) -> Vec<FindOut> {
        let Some(place) = self.find.showing() else {
            self.find.clear_bar_chrome();
            return Vec::new();
        };
        let snap = self.find_model();
        let matches: Vec<FindMatch<'_>> = snap
            .labels
            .iter()
            .copied()
            .map(|label| FindMatch { label })
            .collect();
        let blocked = self.find_keys_blocked(ui.ctx());
        let anchor = self
            .find_frame
            .map(|frame| super::find::find_anchor(frame, super::find::place_side(place)));
        let model = FindModel {
            open: true,
            query: self.find.query_on(place),
            place,
            active: self.find.cursor_on(place),
            matches: &matches,
            anchor,
            case_sensitive: self.find.case_on(place),
            request_focus: self.find.wants_focus(),
            keys_blocked: blocked,
            clear_scrollbar: self.diff_mode != DiffMode::Split || place == FindPlace::Right,
        };
        ui.push_id(place, |ui| super::find::show(ui, &model)).inner
    }

    fn apply_find_events(&mut self, events: &[FindOut]) {
        let closing = events.iter().any(|event| matches!(event, FindOut::Close));
        let mut saw_region = false;
        for event in events {
            if closing && matches!(event, FindOut::Region { .. }) {
                continue;
            }
            if matches!(event, FindOut::Region { .. }) {
                saw_region = true;
            }
            super::find::apply(&mut self.find, event);
        }
        if closing || !saw_region {
            self.find.clear_bar_chrome();
        }
    }

    /// Next and previous update the cursor through `apply`. Scroll uses the row the text view already takes.
    fn find_scroll(&mut self) -> (Vec<super::find::TextHit>, Option<usize>, Option<u32>) {
        let hits = self.find_model().hits;
        let count = hits.len();
        self.find.clamp_cursor(count);
        let active = self.find.paint_active(count);
        let scroll_row = self.find.take_scroll_row(&hits);
        (hits, active, scroll_row)
    }

    fn find_keys_blocked(&self, ctx: &egui::Context) -> bool {
        if ctx.any_popup_open() {
            return true;
        }
        ctx.memory(|mem| {
            self.path_edit_id.is_some_and(|id| mem.has_focus(id))
                || self.note_edit_id.is_some_and(|id| mem.has_focus(id))
        })
    }

    pub(super) fn find_has_focus(&self, ctx: &egui::Context) -> bool {
        self.find.is_open()
            && self
                .find
                .edit_id()
                .is_some_and(|id| ctx.memory(|mem| mem.has_focus(id)))
    }

    pub(super) fn poll_index(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.index_wait else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok((ticket, index))) => {
                self.index_wait = None;
                if ticket == generation
                    && let Some(session) = &mut self.session
                {
                    session.index = index;
                    session.index_ready = true;
                }
            }
            (_, Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            (_, Err(mpsc::TryRecvError::Disconnected)) => {
                self.index_wait = None;
            }
        }
    }

    pub(super) fn poll_highlight(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.highlight_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.highlight_wait = None;
                self.store_highlight(done);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.highlight_wait = None;
            }
        }
    }

    pub(super) fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let path_matches = match &session.center {
            Center::Diff { path, .. } | Center::File { path, .. } => path == &done.path,
            Center::None => false,
        };
        if !path_matches || session.base_branch != done.base || session.review_branch != done.review
        {
            return;
        }
        if let Some(expected) = done.file_hash
            && let Center::File { lines, .. } = &session.center
            && content_hash(&join_lines(lines)) != expected
        {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                new_side: done.new_side,
                old_side: done.old_side,
            });
        }
    }

    pub(super) fn start_highlight(&mut self) {
        let prepared = self.prepare_highlight();
        let Some(mut job) = prepared else {
            if let Some(session) = &mut self.session {
                session.highlights = None;
            }
            self.highlight_wait = None;
            return;
        };
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        self.highlight_generation = self.highlight_generation.saturating_add(1);
        job.generation = self.highlight_generation;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-highlight".to_owned())
            .spawn(move || {
                let _ = tx.send(run_highlight(job));
            }) {
            Ok(_) => {
                self.highlight_wait = Some(HighlightWait { rx });
            }
            Err(err) => {
                self.highlight_wait = None;
                self.error = Some(format!("Could not start highlighting: {err}"));
            }
        }
    }

    pub(super) fn prepare_highlight(&self) -> Option<HighlightJob> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::None => None,
            Center::Diff { path, .. } if crate::highlight::can_highlight(path) => {
                Some(HighlightJob {
                    generation: 0,
                    root: session.root.clone(),
                    path: path.clone(),
                    base: session.base_branch.clone(),
                    review: session.review_branch.clone(),
                    three_dot: session.three_dot,
                    file_text: None,
                })
            }
            Center::File {
                path,
                lines,
                truncated,
            } if !truncated && crate::highlight::can_highlight(path) => Some(HighlightJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.base_branch.clone(),
                review: session.review_branch.clone(),
                three_dot: session.three_dot,
                file_text: Some(join_lines(lines)),
            }),
            Center::Diff { .. } | Center::File { .. } => None,
        }
    }

    pub(super) fn open_input(&mut self) {
        let text = self.path_input.trim();
        if text.is_empty() {
            self.error = Some("Enter a path to a Git working tree.".to_owned());
            return;
        }
        match crate::git::open_repo(Path::new(text)) {
            Ok(repo) => self.install_repo(repo),
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    pub(super) fn install_repo(&mut self, repo: crate::git::Repo) {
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
            self.notes_open = false;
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
            center: Center::None,
            explain: super::explain::ExplainPanes::default(),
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
        self.draft_scroll = false;
        self.draft_focus = false;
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

    pub(super) fn show_diff(&mut self, path: &str) {
        self.open_diff(path, None, "", crate::git::FULL_FILE_CONTEXT);
    }

    pub(super) fn show_diff_at(&mut self, path: &str, line: u32, name: &str, context: u32) {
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
        let three_dot = session.three_dot;
        let loaded = if context == crate::git::FULL_FILE_CONTEXT {
            crate::git::file_diff(&root, &base, &review, path, three_dot)
        } else {
            crate::git::file_diff_with_context(&root, &base, &review, path, three_dot, context)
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
            self.split_path = path.to_owned();
            if !self.restoring {
                self.split_ratio = 0.5;
                self.divider_drag = false;
                self.split_divider = None;
                self.split_track = None;
            }
        }
    }

    pub(super) fn show_file(&mut self, rel: &str, scroll_to: Option<u32>, name: &str) {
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

    pub(super) fn diff_commit_oid(&self, side: u8) -> Option<String> {
        let session = self.session.as_ref()?;
        if !matches!(session.center, super::Center::Diff { .. }) {
            return None;
        }
        let oid = if self.diff_mode == super::DiffMode::Split && side == 0 {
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
            return empty_cursor(name, file, false);
        };
        if !session.index_ready {
            return empty_cursor(name, file, true);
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
            return empty_cursor(name, path, false);
        };
        if !session.index_ready {
            return empty_cursor(name, path, true);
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

    pub(super) fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenPath => self.open_input(),
            Cmd::Browse => {
                self.picker = Some(browse_start(&self.path_input));
            }
            Cmd::Refresh => {
                if self.session.is_some() {
                    self.open_input();
                }
            }
            Cmd::Review(branch) => self.set_review(branch),
            Cmd::Base(branch) => self.set_base(branch),
            Cmd::Change { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", true);
                self.navigate(dest, new_tab);
            }
            Cmd::File { path, new_tab } => {
                let dest = self.jumped_view(&path, 0, "", false);
                self.navigate(dest, new_tab);
            }
            Cmd::Focus {
                name,
                file,
                line,
                column,
                role,
                explain,
            } => {
                let info = self.cursor_from(&name, &file, line, column, role);
                if let Some(session) = &mut self.session {
                    super::explain::place_explain_focus(&mut session.explain, explain, info);
                }
            }
            Cmd::Goto {
                name,
                file,
                line,
                column,
                from_diff,
                new_tab,
                role,
                explain,
            } => {
                self.jump_span = None;
                let info = self.cursor_from(&name, &file, line, column, role);
                let found = info
                    .best
                    .as_ref()
                    .map(|symbol| (symbol.path.clone(), symbol.start_line, symbol.name.clone()));
                if let Some(session) = &mut self.session {
                    super::explain::place_explain_focus(&mut session.explain, explain, info);
                }
                if let Some((path, line, landed)) = found {
                    let dest = self.jumped_view(&path, line, &landed, from_diff);
                    if new_tab {
                        self.navigate(dest, true);
                    } else {
                        self.remember_visit(dest);
                    }
                }
            }
            Cmd::CallPath {
                name,
                file,
                line,
                explain,
            } => self.store_call_path(&name, &file, line, explain),
            Cmd::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            } => {
                self.jump_span = None;
                let info = self.cursor_pinned(&name, &path, line);
                let from_diff = self
                    .session
                    .as_ref()
                    .is_some_and(|session| matches!(session.center, Center::Diff { .. }));
                let mut dest = self.jumped_view(&path, line, &name, from_diff);
                if address.starts_with("reviewable://") {
                    dest.address = address;
                }
                self.remember_visit(dest);
                let mut expanded = self.explain_expanded;
                if let Some(session) = &mut self.session {
                    super::explain::activate_explain_link(
                        &mut expanded,
                        &mut session.explain,
                        pane,
                        info,
                    );
                } else {
                    expanded = false;
                }
                self.explain_expanded = expanded;
            }
            Cmd::CycleEdge { from, to, pane } => self.cycle_edge(&from, &to, pane),
            Cmd::PickerUp => {
                if let Some(path) = &mut self.picker {
                    path.pop();
                }
            }
            Cmd::PickerEnter(path) => self.picker = Some(path),
            Cmd::PickerChoose => {
                if let Some(path) = self.picker.clone() {
                    self.path_input = path.display().to_string();
                    self.open_input();
                }
            }
            Cmd::Back => self.go_back_tab(),
            Cmd::Forward => self.go_forward_tab(),
            Cmd::SelectEarlier(index) => self.select_earlier_visit(index),
            Cmd::SelectLater(index) => self.select_later_visit(index),
            Cmd::SelectTab(index) => self.select_tab(index),
            Cmd::CloseTab(index) => self.close_tab(index),
            Cmd::RevealHunk { line, row, nav } => {
                self.hunk_at = line;
                self.jump_span = None;
                if let Some(session) = &mut self.session {
                    session.highlight_line = nav;
                    session.scroll_row = Some(row);
                    session.scroll_line = None;
                    session.scroll_name.clear();
                    session.land_name.clear();
                }
            }
            Cmd::FileNote => {
                if let Some(path) = self
                    .session
                    .as_ref()
                    .and_then(super::sidebar::selected_path)
                    .map(str::to_owned)
                {
                    let mut draft = crate::shell::NoteDraft::on_file(&path);
                    if let Some(oid) = self.diff_commit_oid(0) {
                        draft.address = crate::symbols::line_note_address(Some(&oid), &path, 0, 0);
                    }
                    self.draft = Some(draft);
                    self.draft_scroll = true;
                    self.draft_focus = true;
                }
            }
            Cmd::ToggleNotes => self.notes_open = !self.notes_open,
        }
    }

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Reviewable").strong());
            let edit = egui::TextEdit::singleline(&mut self.path_input)
                .desired_width(280.0)
                .hint_text("Path to a Git working tree");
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
                let mut review = session.review_branch.clone();
                let mut base = session.base_branch.clone();
                ui.label("Review");
                egui::ComboBox::from_id_salt("review-branch")
                    .selected_text(review.as_str())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for branch in &session.branches {
                            ui.selectable_value(&mut review, branch.clone(), branch);
                        }
                    });
                ui.label("Base")
                    .on_hover_text(format!("Repository default is {}", session.default_branch));
                egui::ComboBox::from_id_salt("base-branch")
                    .selected_text(base.as_str())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for branch in &session.branches {
                            ui.selectable_value(&mut base, branch.clone(), branch);
                        }
                    });
                if review != session.review_branch {
                    cmds.push(Cmd::Review(review));
                }
                if base != session.base_branch {
                    cmds.push(Cmd::Base(base));
                }
            }
        });
    }

    pub(super) fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(error) = &self.error {
                ui.label(egui::RichText::new(error).color(egui::Color32::from_rgb(255, 170, 170)));
            } else if let Some(session) = &self.session {
                ui.label(&session.compare_note);
                if session.tree_truncated {
                    ui.label("File tree truncated.");
                }
            } else {
                ui.label("No repository open.");
            }
        });
    }

    pub(super) fn picker_window(&mut self, ctx: &egui::Context, cmds: &mut Vec<Cmd>) {
        let Some(current) = self.picker.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new("Open folder")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(current.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        cmds.push(Cmd::PickerUp);
                    }
                    if ui.button("Open this folder").clicked() {
                        cmds.push(Cmd::PickerChoose);
                    }
                });
                ui.separator();
                match child_dirs(&current) {
                    Ok(dirs) => {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for dir in dirs {
                                    let name = dir
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| dir.display().to_string());
                                    if ui.button(name).clicked() {
                                        cmds.push(Cmd::PickerEnter(dir));
                                    }
                                }
                            });
                    }
                    Err(err) => {
                        ui.label(err);
                    }
                }
            });
        if !open {
            self.picker = None;
        }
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
}

impl eframe::App for super::ReviewApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.styled {
            ui.ctx().set_visuals(egui::Visuals::dark());
            install_icon_fonts(ui.ctx());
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
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        let area = ui.available_rect_before_wrap();
        let widths = column_widths(
            area.width(),
            self.sidebar_width,
            self.explain_width,
            self.explain_expanded,
            self.explain_open,
        );
        let rects = column_rects(area, widths);
        self.left_handle_x = rects.left.right();
        self.explain_handle_x = if self.explain_open && !self.explain_expanded {
            Some(rects.right.left())
        } else {
            None
        };
        column_ui(ui, rects.left, "col-files", |ui| {
            self.sidebar(ui, &mut cmds);
        });
        let mut mode = self.diff_mode;
        let mut hit = None;
        let mut divider = None;
        let mut track = None;
        let ratio = self.split_ratio;
        let occurrence = self.occurrence.clone();
        let open_path = self
            .session
            .as_ref()
            .and_then(super::sidebar::selected_path)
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
        let find_events = self.collect_find_events(ui);
        self.apply_find_events(&find_events);
        let (find_hits, find_active, find_scroll) = self.find_scroll();
        let scroll_line = scroll_line.or(find_scroll);
        column_ui(ui, rects.center, "col-center", |ui| {
            self.tab_bar(ui, &mut cmds);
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
                },
            );
            editor_symbol = hit.as_ref().map(|hit| hit.name.clone());
        });
        let mut node_hover = None;
        column_ui(ui, rects.right, "col-explain", |ui| {
            if self.explain_open {
                node_hover = self.explain(ui, &mut cmds, editor_symbol.as_deref());
            } else if ui.button("›").on_hover_text("Show explain").clicked() {
                self.explain_open = true;
            }
        });
        self.occurrence = node_hover
            .as_deref()
            .map(crate::shell::symbol_name_from_node)
            .map(str::to_owned);
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        if !self.explain_expanded {
            ui.painter()
                .vline(rects.left.right(), area.y_range(), stroke);
            ui.painter()
                .vline(rects.right.left(), area.y_range(), stroke);
        }
        if !self.explain_expanded
            && let Some(x) = column_drag(ui, "handle-left", handle_rect(rects.left.right(), area))
        {
            self.sidebar_width = (x - area.left()).clamp(LEFT_MIN, LEFT_MAX);
        }
        if self.explain_open
            && !self.explain_expanded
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
                session.index_ready
                    && session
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
            self.toolbar(ui.ctx(), &mut cmds)
        };
        self.hover = super::text_view::finish_hover(self.hover.take(), pointer, toolbar, scrolled);
        self.picker_window(ui.ctx(), &mut cmds);
        self.notes_window(ui.ctx());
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
        for cmd in cmds {
            self.apply(cmd);
        }
        self.sync_tab();
    }
}

pub(super) fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

pub(super) fn content_hash(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hash;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn run_highlight(job: HighlightJob) -> HighlightDone {
    if let Some(text) = &job.file_text {
        let file_hash = content_hash(text);
        let new_side = crate::highlight::highlight_source(&job.path, text);
        return HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_hash: Some(file_hash),
            new_side,
            old_side: None,
        };
    }
    let new_side = crate::git::show_blob(&job.root, &job.review, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    let old_side = crate::git::show_blob(&job.root, &old_rev, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_hash: None,
        new_side,
        old_side,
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

#[cfg(test)]
mod tests {
    #[test]
    fn fullscreen_covers_the_file_column() {
        let total = 1680.0;
        let full = super::column_widths(total, 280.0, 360.0, true, true);
        assert!(full.left < 1.0);
        assert!(full.center < 1.0);
        assert!((full.right - total).abs() < 1.0);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(total, 800.0));
        let rects = super::column_rects(area, full);
        assert!(rects.right.left() <= area.left() + 0.5);
        assert!(rects.right.right() >= area.right() - 0.5);
        assert!(!super::areas_overlap(rects.left, rects.right));
        let normal = super::column_widths(total, 280.0, 900.0, false, true);
        assert!(normal.right > 420.0);
        assert!(normal.center >= super::CENTER_MIN - 0.5);
        assert!(normal.left > 1.0);
    }
}
