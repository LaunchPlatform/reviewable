//! Explain panel. Tree-sitter structure only.
//!
//! A diff review keeps two inspections. The current commit is the upper pane,
//! and the structure before the commit is the lower pane. Expand lays those
//! same inspections out left to right.

use super::CursorInfo;
use super::call_path::CallPathEvent;
use super::call_path::CallPathProps;
use super::call_path::CallPathView;
use super::references::ReferencesEvent;
use super::references::ReferencesProps;
use super::references::ReferencesView;
use crate::diff::DiffLine;
use crate::diff::LineKind;
use crate::symbols::SymbolIndex;

/// Padding inside the explain frame, in points. Body text stays off the edge.
pub(super) const EXPLAIN_PAD: i8 = 16;

/// Which inspection a click or a link belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExplainPane {
    /// Current commit. Upper pane, or the right column when expanded.
    Current,
    /// Structure before the commit. Lower pane, or the left column when expanded.
    Before,
}

/// Where a pane is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExplainRegion {
    Upper,
    Lower,
    Left,
    Right,
}

/// Stacked panes, or the expanded before | current columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExplainLayout {
    /// Current commit above the structure before the commit.
    Stacked,
    /// Structure before the commit on the left, current commit on the right.
    Vertical,
}

/// How a commit changed a symbol. The hue is applied to the symbol name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SymbolChange {
    /// The commit introduced the symbol.
    Added,
    /// The commit removed the symbol.
    Deleted,
    /// The symbol exists on both sides, and a line inside it changed.
    Changed,
    /// No hunk touches the symbol.
    Unchanged,
}

/// Green, red, amber, or the normal text color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SymbolTone {
    Green,
    Red,
    Amber,
    Normal,
}

#[derive(Default)]
pub(super) struct ExplainPanes {
    /// Current commit.
    pub(super) current: Option<CursorInfo>,
    /// Structure before the commit.
    pub(super) before: Option<CursorInfo>,
    /// Call path for the current commit. Independent of `before_path`.
    pub(super) current_path: Option<CallPathView>,
    /// Call path for the structure before the commit.
    pub(super) before_path: Option<CallPathView>,
    /// References list for the current commit. Independent of `before_refs`.
    pub(super) current_refs: Option<ReferencesView>,
    /// References list for the structure before the commit.
    pub(super) before_refs: Option<ReferencesView>,
}

/// The symbol a link selected, after expanded mode has been left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExplainTarget {
    pub(super) pane: ExplainPane,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) line: u32,
}

/// Window state for the panel, kept by the host across frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct ExplainUiState {
    pub open: bool,
    /// Kept for the life of the window. Collapse returns to the side column.
    pub expanded: bool,
    /// Share of the stacked height given to the current commit.
    pub stack_ratio: f32,
}

impl Default for ExplainUiState {
    fn default() -> Self {
        Self {
            open: true,
            expanded: false,
            stack_ratio: 0.5,
        }
    }
}

impl ExplainUiState {
    /// Applies the panel's own events. Returns `false` for an event the host handles.
    pub(in crate::ui) fn on_event(&mut self, event: &ExplainEvent) -> bool {
        match event {
            ExplainEvent::Hide => {
                self.open = false;
                self.expanded = false;
            }
            ExplainEvent::Expand => self.expanded = true,
            ExplainEvent::Restore => self.expanded = false,
            ExplainEvent::StackRatio(ratio) => self.stack_ratio = *ratio,
            ExplainEvent::OpenSymbol { .. }
            | ExplainEvent::OpenReference { .. }
            | ExplainEvent::ShowReferences { .. }
            | ExplainEvent::ShowCallPath { .. }
            | ExplainEvent::CycleEdge { .. } => return false,
        }
        true
    }
}

pub(in crate::ui) struct ExplainProps<'a> {
    /// Absent until a repository is open.
    pub repo: Option<ExplainRepo<'a>>,
    /// Name under the pointer in the code view. Its graph box is outlined.
    pub editor_symbol: Option<&'a str>,
}

pub(in crate::ui) struct ExplainRepo<'a> {
    pub panes: &'a ExplainPanes,
    pub index: &'a SymbolIndex,
    /// The index finished building. Until then the status line says so.
    pub index_ready: bool,
    /// Path and lines of the open diff. `None` when a file or nothing is open.
    pub diff: Option<(&'a str, &'a [DiffLine])>,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum ExplainEvent {
    Hide,
    Expand,
    Restore,
    /// The stacked divider moved. The share already holds both pane minimums.
    StackRatio(f32),
    OpenSymbol {
        path: String,
        line: u32,
        name: String,
        address: String,
        pane: ExplainPane,
    },
    OpenReference {
        path: String,
        line: u32,
        start_col: usize,
        end_col: usize,
        name: String,
        address: String,
        pane: ExplainPane,
    },
    ShowReferences {
        name: String,
        file: String,
        line: Option<u32>,
        pane: ExplainPane,
    },
    ShowCallPath {
        name: String,
        file: String,
        line: Option<u32>,
        pane: ExplainPane,
    },
    CycleEdge {
        from: String,
        to: String,
        pane: ExplainPane,
    },
}

#[derive(Default)]
pub(in crate::ui) struct ExplainReport {
    pub events: Vec<ExplainEvent>,
    /// Graph node under the pointer, so the code view can mark its occurrences.
    pub node_hover: Option<String>,
}

struct SpanStats {
    context: u32,
    added: u32,
    removed_inside: u32,
}

#[derive(Clone, Copy)]
pub(super) enum PanelExpansion {
    Normal,
    Expanded,
}

#[derive(Clone, Copy)]
pub(super) enum ColorMode {
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub(super) enum CallPathPresence {
    Absent,
    Present,
}

pub(super) fn explain_layout(expansion: PanelExpansion) -> ExplainLayout {
    match expansion {
        PanelExpansion::Expanded => ExplainLayout::Vertical,
        PanelExpansion::Normal => ExplainLayout::Stacked,
    }
}

/// Region that draws `pane` for this layout. The other axis is unused.
pub(super) fn pane_in_region(layout: ExplainLayout, region: ExplainRegion) -> Option<ExplainPane> {
    match (layout, region) {
        (ExplainLayout::Stacked, ExplainRegion::Upper)
        | (ExplainLayout::Vertical, ExplainRegion::Right) => Some(ExplainPane::Current),
        (ExplainLayout::Stacked, ExplainRegion::Lower)
        | (ExplainLayout::Vertical, ExplainRegion::Left) => Some(ExplainPane::Before),
        (ExplainLayout::Stacked, ExplainRegion::Left | ExplainRegion::Right)
        | (ExplainLayout::Vertical, ExplainRegion::Upper | ExplainRegion::Lower) => None,
    }
}

/// Pane a diff click should fill. `layout` distinguishes side-by-side from unified view.
/// `side` 0 is the left pane. A context line updates the current commit only.
pub(super) fn explain_pane_for_span(
    layout: crate::diff::DiffLayout,
    side: u8,
    kind: Option<LineKind>,
) -> Option<ExplainPane> {
    if layout == crate::diff::DiffLayout::Split {
        return match side {
            0 => Some(ExplainPane::Before),
            1 => Some(ExplainPane::Current),
            _ => None,
        };
    }
    match kind {
        Some(LineKind::Added | LineKind::Context) => Some(ExplainPane::Current),
        Some(LineKind::Removed) => Some(ExplainPane::Before),
        Some(LineKind::Hunk) | None => None,
    }
}

/// Write one pane. The other pane is left as it was.
pub(super) fn place_explain_click(panes: &mut ExplainPanes, pane: ExplainPane, info: CursorInfo) {
    match pane {
        ExplainPane::Current => panes.current = Some(info),
        ExplainPane::Before => panes.before = Some(info),
    }
}

pub(super) fn place_explain_focus(
    panes: &mut ExplainPanes,
    pane: Option<ExplainPane>,
    info: CursorInfo,
) {
    place_explain_click(panes, pane.unwrap_or(ExplainPane::Current), info);
}

/// Write one side's call path. The other side's view stays.
pub(super) fn place_call_path(panes: &mut ExplainPanes, pane: ExplainPane, path: CallPathView) {
    match pane {
        ExplainPane::Current => {
            panes.current_path = Some(path);
            panes.current_refs = None;
        }
        ExplainPane::Before => {
            panes.before_path = Some(path);
            panes.before_refs = None;
        }
    }
}

pub(super) fn call_path_in(panes: &ExplainPanes, pane: ExplainPane) -> Option<&CallPathView> {
    match pane {
        ExplainPane::Current => panes.current_path.as_ref(),
        ExplainPane::Before => panes.before_path.as_ref(),
    }
}

/// Write one side's references list. The other side's view stays.
pub(super) fn place_references(panes: &mut ExplainPanes, pane: ExplainPane, refs: ReferencesView) {
    match pane {
        ExplainPane::Current => {
            panes.current_refs = Some(refs);
            panes.current_path = None;
        }
        ExplainPane::Before => {
            panes.before_refs = Some(refs);
            panes.before_path = None;
        }
    }
}

pub(super) fn references_in(panes: &ExplainPanes, pane: ExplainPane) -> Option<&ReferencesView> {
    match pane {
        ExplainPane::Current => panes.current_refs.as_ref(),
        ExplainPane::Before => panes.before_refs.as_ref(),
    }
}

/// Salt for a pane's widgets, so two graphs of the same function can both be clicked.
pub(super) fn pane_salt(pane: ExplainPane) -> &'static str {
    match pane {
        ExplainPane::Current => "current",
        ExplainPane::Before => "before",
    }
}

/// Least height of a stacked pane: the title and a few lines of structure.
const STACK_PANE_MIN: f32 = 96.0;
/// Height of the draggable divider between the stacked panes.
const STACK_GAP: f32 = 12.0;
const STACK_DIVIDER_ID: &str = "explain-stack-divider";

/// Upper pane height for `ratio` of `total`, the height both panes share.
///
/// Each pane keeps [`STACK_PANE_MIN`]. A panel too short for two minimums is
/// split evenly, so neither pane collapses to zero while the other keeps a
/// stored share.
fn stacked_upper_height(total: f32, ratio: f32) -> f32 {
    let total = total.max(0.0);
    if total < 2.0 * STACK_PANE_MIN {
        return total * 0.5;
    }
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    (total * ratio).clamp(STACK_PANE_MIN, total - STACK_PANE_MIN)
}

/// Upper pane, divider, and lower pane. They share edges and fill `area`.
fn stacked_rects(area: egui::Rect, ratio: f32) -> [egui::Rect; 3] {
    let height = area.height().max(0.0);
    let gap = height.min(STACK_GAP);
    let split = area.top() + stacked_upper_height(height - gap, ratio);
    let upper = egui::Rect::from_min_max(area.left_top(), egui::pos2(area.right(), split));
    let divider = egui::Rect::from_min_max(
        egui::pos2(area.left(), split),
        egui::pos2(area.right(), split + gap),
    );
    let lower = egui::Rect::from_min_max(
        egui::pos2(area.left(), split + gap),
        egui::pos2(area.right(), area.bottom().max(split + gap)),
    );
    [upper, divider, lower]
}

/// Share for the upper pane after the divider is dragged to `pointer_y`.
///
/// The result is what the panes show, so it already holds both minimums. A
/// panel too short to honor them keeps `current`.
fn dragged_stack_ratio(area: egui::Rect, pointer_y: f32, current: f32) -> f32 {
    let total = area.height() - STACK_GAP;
    if total < 2.0 * STACK_PANE_MIN {
        return current;
    }
    let wanted = (pointer_y - STACK_GAP * 0.5 - area.top()) / total;
    stacked_upper_height(total, wanted) / total
}

/// Height of the graph strip inside a pane, leaving room for the structure text.
fn graph_strip_height(available: f32) -> f32 {
    let reserve = 120.0;
    if available <= reserve + 80.0 {
        (available * 0.62).max(48.0)
    } else {
        (available - reserve).max(48.0)
    }
}

/// Leave the vertical split and select `info` in the pane the link was drawn in.
pub(super) fn activate_explain_link(
    expanded: &mut bool,
    panes: &mut ExplainPanes,
    pane: ExplainPane,
    info: CursorInfo,
) -> ExplainTarget {
    *expanded = false;
    let target = ExplainTarget {
        pane,
        name: info
            .best
            .as_ref()
            .map_or_else(|| info.query.clone(), |symbol| symbol.name.clone()),
        path: info
            .best
            .as_ref()
            .map_or_else(|| info.from_file.clone(), |symbol| symbol.path.clone()),
        line: info.best.as_ref().map_or(0, |symbol| symbol.start_line),
    };
    place_explain_click(panes, pane, info);
    target
}

pub(super) fn symbol_tone(change: SymbolChange) -> SymbolTone {
    match change {
        SymbolChange::Added => SymbolTone::Green,
        SymbolChange::Deleted => SymbolTone::Red,
        SymbolChange::Changed => SymbolTone::Amber,
        SymbolChange::Unchanged => SymbolTone::Normal,
    }
}

/// RGB for a tone. Amber stays orange: red leads, then green, then blue.
pub(super) fn tone_rgb(tone: SymbolTone, mode: ColorMode) -> Option<(u8, u8, u8)> {
    let dark = matches!(mode, ColorMode::Dark);
    match tone {
        SymbolTone::Normal => None,
        SymbolTone::Green => Some(if dark { (126, 231, 135) } else { (15, 122, 55) }),
        SymbolTone::Red => Some(if dark { (255, 123, 114) } else { (207, 34, 46) }),
        SymbolTone::Amber => Some(if dark { (232, 146, 42) } else { (176, 96, 12) }),
    }
}

pub(super) fn symbol_tone_color(ui: &egui::Ui, tone: SymbolTone) -> Option<egui::Color32> {
    let mode = if ui.visuals().dark_mode {
        ColorMode::Dark
    } else {
        ColorMode::Light
    };
    let (red, green, blue) = tone_rgb(tone, mode)?;
    Some(egui::Color32::from_rgb(red, green, blue))
}

/// Classify `name` over new-file lines `start..=end` using hunk lines.
///
/// A symbol is added only when its span is new and the commit did not remove
/// a definition of that same name immediately before the span. A name that
/// merely sits on an added line is not enough.
pub(super) fn classify_symbol(
    lines: &[DiffLine],
    name: &str,
    start: u32,
    end: u32,
) -> SymbolChange {
    if end < start {
        return SymbolChange::Unchanged;
    }
    let stats = span_stats(lines, start, end);
    if stats.added == 0 && stats.removed_inside == 0 {
        return SymbolChange::Unchanged;
    }
    if stats.context > 0 || stats.removed_inside > 0 {
        return SymbolChange::Changed;
    }
    if replaced_same_definition(lines, name, start) {
        return SymbolChange::Changed;
    }
    SymbolChange::Added
}

/// Color for the inspection in `cursor`, using the open file's hunks.
pub(super) fn classify_cursor(cursor: &CursorInfo, file: &str, lines: &[DiffLine]) -> SymbolChange {
    if let Some(best) = &cursor.best {
        if best.path != file {
            return SymbolChange::Unchanged;
        }
        return classify_symbol(lines, &best.name, best.start_line, best.end_line);
    }
    if cursor.from_file == file && symbol_was_deleted(lines, &cursor.query) {
        return SymbolChange::Deleted;
    }
    SymbolChange::Unchanged
}

fn span_stats(lines: &[DiffLine], start: u32, end: u32) -> SpanStats {
    let mut stats = SpanStats {
        context: 0,
        added: 0,
        removed_inside: 0,
    };
    let mut in_span = false;
    let mut seen_end = false;
    for line in lines {
        match line.kind {
            LineKind::Hunk => {}
            LineKind::Removed => {
                if in_span && !seen_end {
                    stats.removed_inside += 1;
                }
            }
            LineKind::Added | LineKind::Context => {
                let Some(number) = line.new_no else {
                    continue;
                };
                if number > end {
                    in_span = false;
                    seen_end = true;
                    continue;
                }
                if number < start {
                    continue;
                }
                if number == end {
                    seen_end = true;
                }
                in_span = true;
                if line.kind == LineKind::Added {
                    stats.added += 1;
                } else {
                    stats.context += 1;
                }
            }
        }
    }
    stats
}

/// The added span at `start` replaces a removed definition of `name`.
fn replaced_same_definition(lines: &[DiffLine], name: &str, start: u32) -> bool {
    let Some(index) = lines.iter().position(|line| line.new_no == Some(start)) else {
        return false;
    };
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        match lines[cursor].kind {
            LineKind::Removed => {
                if defines_name(&lines[cursor].text, name) {
                    return true;
                }
            }
            LineKind::Hunk | LineKind::Added | LineKind::Context => break,
        }
    }
    false
}

fn symbol_was_deleted(lines: &[DiffLine], name: &str) -> bool {
    let mut removed = false;
    let mut added = false;
    for line in lines {
        if !defines_name(&line.text, name) {
            continue;
        }
        match line.kind {
            LineKind::Removed => removed = true,
            LineKind::Added => added = true,
            LineKind::Context => return false,
            LineKind::Hunk => {}
        }
    }
    removed && !added
}

fn defines_name(line: &str, name: &str) -> bool {
    preceded_by(line, name, is_def_keyword)
}

fn defines_fn(line: &str, name: &str) -> bool {
    preceded_by(line, name, |word| matches!(word, "fn" | "function"))
}

/// A removed line can name a callable the review index no longer has.
///
/// The hovered line is enough when it is the definition. A call on another
/// removed line still counts when the base text of this diff defines that
/// function once. A name the review index can resolve does not need the old
/// line number, which is not a byte in the review file.
pub(super) fn removed_line_offers_toolbar(
    index: &crate::symbols::SymbolIndex,
    file: &str,
    name: &str,
    line_text: &str,
    diff_lines: &[DiffLine],
) -> bool {
    if matches!(name, "crate" | "self" | "super") {
        return false;
    }
    if defines_fn(line_text, name) {
        return true;
    }
    if index.shows_toolbar_named(name, file) {
        return true;
    }
    let mut defs = 0usize;
    for line in diff_lines {
        if !matches!(line.kind, LineKind::Removed | LineKind::Context) {
            continue;
        }
        if defines_fn(&line.text, name) {
            defs += 1;
            if defs > 1 {
                return false;
            }
        }
    }
    defs == 1
}

fn preceded_by(line: &str, name: &str, keyword: impl Fn(&str) -> bool) -> bool {
    if name.is_empty() {
        return false;
    }
    let bytes = line.as_bytes();
    let mut search = 0usize;
    while search < bytes.len() {
        let Some(at) = line[search..].find(name) else {
            return false;
        };
        let start = search + at;
        let end = start + name.len();
        let prev_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let next_ok = end >= bytes.len() || !is_ident_byte(bytes[end]);
        if prev_ok && next_ok && last_word(&line[..start]).is_some_and(&keyword) {
            return true;
        }
        search = start + name.len().max(1);
    }
    false
}

/// Name a deleted line should explain. A definition keyword wins over a call.
pub(super) fn deleted_line_query(text: &str) -> Option<String> {
    defined_ident(text).or_else(|| first_ident(text))
}

fn defined_ident(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ident_byte(bytes[index]) && (index == 0 || !is_ident_byte(bytes[index - 1])) {
            let start = index;
            while index < bytes.len() && is_ident_byte(bytes[index]) {
                index += 1;
            }
            if is_def_keyword(&text[start..index]) {
                while index < bytes.len() && !is_ident_byte(bytes[index]) {
                    index += 1;
                }
                let name_start = index;
                while index < bytes.len() && is_ident_byte(bytes[index]) {
                    index += 1;
                }
                if name_start < index {
                    let name = &text[name_start..index];
                    if !is_def_keyword(name) && !name.starts_with(|ch: char| ch.is_ascii_digit()) {
                        return Some(name.to_owned());
                    }
                }
            }
        } else {
            index += 1;
        }
    }
    None
}

fn first_ident(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if is_ident_byte(bytes[index]) && (index == 0 || !is_ident_byte(bytes[index - 1])) {
            let start = index;
            while index < bytes.len() && is_ident_byte(bytes[index]) {
                index += 1;
            }
            let word = &text[start..index];
            if !is_def_keyword(word) && !word.starts_with(|ch: char| ch.is_ascii_digit()) {
                return Some(word.to_owned());
            }
        } else {
            index += 1;
        }
    }
    None
}

fn last_word(prefix: &str) -> Option<&str> {
    let bytes = prefix.as_bytes();
    let mut end = bytes.len();
    while end > 0 && !is_ident_byte(bytes[end - 1]) {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == end {
        None
    } else {
        std::str::from_utf8(&bytes[start..end]).ok()
    }
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_def_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "function"
            | "func"
            | "def"
            | "class"
            | "struct"
            | "enum"
            | "trait"
            | "type"
            | "interface"
            | "const"
            | "let"
            | "var"
            | "impl"
            | "mod"
            | "union"
            | "macro"
            | "namespace"
            | "module"
    )
}

impl ExplainEvent {
    fn from_call_path(pane: ExplainPane, event: CallPathEvent) -> Self {
        match event {
            CallPathEvent::Open {
                path,
                line,
                name,
                address,
            } => Self::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            },
            CallPathEvent::CycleEdge { from, to } => Self::CycleEdge { from, to, pane },
        }
    }

    fn from_references(pane: ExplainPane, event: ReferencesEvent) -> Self {
        match event {
            ReferencesEvent::Reference {
                path,
                line,
                start_col,
                end_col,
                name,
                address,
            } => Self::OpenReference {
                path,
                line,
                start_col,
                end_col,
                name,
                address,
                pane,
            },
            ReferencesEvent::Definition {
                path,
                line,
                name,
                address,
            } => Self::OpenSymbol {
                path,
                line,
                name,
                address,
                pane,
            },
            ReferencesEvent::CallPath { path, line, name } => Self::ShowCallPath {
                name,
                file: path,
                line: Some(line),
                pane,
            },
        }
    }
}

/// One pane's references list.
fn show_references(
    ui: &mut egui::Ui,
    view: &ReferencesView,
    pane: ExplainPane,
    events: &mut Vec<ExplainEvent>,
) {
    let props = ReferencesProps { view };
    let report = ui
        .push_id(pane_salt(pane), |ui| super::references::show(ui, &props))
        .inner;
    events.extend(
        report
            .events
            .into_iter()
            .map(|event| ExplainEvent::from_references(pane, event)),
    );
}

/// One pane's diagram. Returns the box under the pointer.
fn show_call_path(
    ui: &mut egui::Ui,
    view: &CallPathView,
    pane: ExplainPane,
    editor_symbol: Option<&str>,
    events: &mut Vec<ExplainEvent>,
) -> Option<String> {
    let props = CallPathProps {
        view,
        editor_symbol,
    };
    let report = ui
        .push_id(pane_salt(pane), |ui| super::call_path::show(ui, &props))
        .inner;
    events.extend(
        report
            .events
            .into_iter()
            .map(|event| ExplainEvent::from_call_path(pane, event)),
    );
    report.node_hover
}

fn pane_title(pane: ExplainPane) -> &'static str {
    match pane {
        ExplainPane::Current => "Current commit",
        ExplainPane::Before => "Before this commit",
    }
}

fn empty_pane(pane: ExplainPane) -> &'static str {
    match pane {
        ExplainPane::Current => "Click a line from the current commit.",
        ExplainPane::Before => "Click a line from before this commit.",
    }
}

fn cursor_in(panes: &ExplainPanes, pane: ExplainPane) -> Option<&CursorInfo> {
    match pane {
        ExplainPane::Current => panes.current.as_ref(),
        ExplainPane::Before => panes.before.as_ref(),
    }
}

pub(super) fn show_cursor(
    ui: &mut egui::Ui,
    cursor: &CursorInfo,
    pane: ExplainPane,
    file: &str,
    lines: &[DiffLine],
    events: &mut Vec<ExplainEvent>,
) {
    let tone = symbol_tone(classify_cursor(cursor, file, lines));
    let name_color = symbol_tone_color(ui, tone);
    let mut query = egui::RichText::new(&cursor.query).monospace().strong();
    if let Some(color) = name_color {
        query = query.color(color);
    }
    ui.label(query);
    if let Some(best) = &cursor.best {
        let mut heading = egui::RichText::new(format!("{} {}", best.kind, best.name));
        if let Some(color) = name_color {
            heading = heading.color(color);
        }
        ui.label(heading);
        ui.label(format!("{}:{}", best.path, best.start_line));
        if !best.signature.is_empty() {
            ui.monospace(&best.signature);
        }
        if let Some(enclosing) = &best.enclosing {
            ui.label(format!("Inside {enclosing}"));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open definition").clicked() {
                events.push(ExplainEvent::OpenSymbol {
                    path: best.path.clone(),
                    line: best.start_line,
                    name: best.name.clone(),
                    address: best.address.clone(),
                    pane,
                });
            }
            if !best.address.is_empty() && ui.button("References").clicked() {
                events.push(ExplainEvent::ShowReferences {
                    name: best.name.clone(),
                    file: best.path.clone(),
                    line: Some(best.start_line),
                    pane,
                });
            }
            if best.is_function() && !best.address.is_empty() && ui.button("Call path").clicked() {
                events.push(ExplainEvent::ShowCallPath {
                    name: best.name.clone(),
                    file: best.path.clone(),
                    line: Some(best.start_line),
                    pane,
                });
            }
        });
    } else {
        ui.label(format!("No definition named {}.", cursor.query));
    }
    if let Some(enclosing) = &cursor.enclosing {
        let same = cursor
            .best
            .as_ref()
            .is_some_and(|best| best.name == enclosing.name);
        if !same {
            ui.label(format!(
                "Enclosing function: {} ({}:{})",
                enclosing.name, enclosing.path, enclosing.start_line
            ));
            if ui.button("Open enclosing function").clicked() {
                events.push(ExplainEvent::OpenSymbol {
                    path: enclosing.path.clone(),
                    line: enclosing.start_line,
                    name: enclosing.name.clone(),
                    address: enclosing.address.clone(),
                    pane,
                });
            }
        }
    }
    if !cursor.alternatives.is_empty() {
        ui.label("Other definitions with this name.");
        for alt in &cursor.alternatives {
            let label = format!(
                "{} {} ({}:{})",
                alt.kind, alt.name, alt.path, alt.start_line
            );
            if ui.button(label).clicked() {
                events.push(ExplainEvent::OpenSymbol {
                    path: alt.path.clone(),
                    line: alt.start_line,
                    name: alt.name.clone(),
                    address: alt.address.clone(),
                    pane,
                });
            }
        }
    }
}

pub(super) fn show_cursor_line(ui: &mut egui::Ui, cursor: &CursorInfo) {
    let detail = cursor.best.as_ref().map_or_else(
        || cursor.query.clone(),
        |best| {
            format!(
                "{} {}  {}:{}",
                best.kind, best.name, best.path, best.start_line
            )
        },
    );
    ui.label(egui::RichText::new(format!("Under cursor: {detail}")).small());
}

/// Headings Explain draws for a file that is not a diff. The symbol list is not one of them.
pub(super) fn explain_section_titles(call_path: CallPathPresence) -> &'static [&'static str] {
    match call_path {
        CallPathPresence::Present => &[],
        CallPathPresence::Absent => &["Under cursor"],
    }
}

struct ExplainPaint<'a> {
    panes: &'a ExplainPanes,
    file: &'a str,
    lines: &'a [DiffLine],
    editor_symbol: Option<&'a str>,
}

fn paint_pane(
    ui: &mut egui::Ui,
    pane: ExplainPane,
    paint: &ExplainPaint<'_>,
    events: &mut Vec<ExplainEvent>,
) -> Option<String> {
    ui.label(egui::RichText::new(pane_title(pane)).strong());
    let mut node_hover = None;
    if let Some(path) = call_path_in(paint.panes, pane) {
        let strip = graph_strip_height(ui.available_height());
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), strip),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                node_hover = show_call_path(ui, path, pane, paint.editor_symbol, events);
            },
        );
    }
    egui::ScrollArea::vertical()
        .id_salt(("explain-pane", pane_salt(pane)))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(refs) = references_in(paint.panes, pane) {
                show_references(ui, refs, pane, events);
                if let Some(cursor) = cursor_in(paint.panes, pane) {
                    ui.separator();
                    show_cursor_line(ui, cursor);
                }
                return;
            }
            match cursor_in(paint.panes, pane) {
                Some(cursor) => show_cursor(ui, cursor, pane, paint.file, paint.lines, events),
                None => {
                    ui.label(empty_pane(pane));
                }
            }
        });
    node_hover
}

fn paint_paired(
    ui: &mut egui::Ui,
    layout: ExplainLayout,
    paint: &ExplainPaint<'_>,
    stack_ratio: f32,
    events: &mut Vec<ExplainEvent>,
) -> Option<String> {
    let regions = match layout {
        ExplainLayout::Vertical => [ExplainRegion::Left, ExplainRegion::Right],
        ExplainLayout::Stacked => [ExplainRegion::Upper, ExplainRegion::Lower],
    };
    let gap = 12.0;
    let mut node_hover = None;
    if layout == ExplainLayout::Vertical {
        let height = ui.available_height().max(1.0);
        let width = ((ui.available_width() - gap) * 0.5).max(1.0);
        ui.horizontal(|ui| {
            for (index_n, region) in regions.iter().enumerate() {
                if index_n == 1 {
                    ui.separator();
                }
                let Some(pane) = pane_in_region(layout, *region) else {
                    continue;
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        if let Some(id) = paint_pane(ui, pane, paint, events) {
                            node_hover = Some(id);
                        }
                    },
                );
            }
        });
        return node_hover;
    }
    let area = ui.available_rect_before_wrap();
    let [upper, divider, lower] = stacked_rects(area, stack_ratio);
    for (region, rect, salt) in [
        (regions[0], upper, "explain-upper"),
        (regions[1], lower, "explain-lower"),
    ] {
        let Some(pane) = pane_in_region(layout, region) else {
            continue;
        };
        super::kit::column_ui(ui, rect, salt, |ui| {
            if let Some(id) = paint_pane(ui, pane, paint, events) {
                node_hover = Some(id);
            }
        });
    }
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .hline(divider.x_range(), divider.center().y, stroke);
    if let Some(pos) = super::kit::drag_handle(
        ui,
        STACK_DIVIDER_ID,
        divider,
        egui::CursorIcon::ResizeVertical,
    ) {
        events.push(ExplainEvent::StackRatio(dragged_stack_ratio(
            area,
            pos.y,
            stack_ratio,
        )));
    }
    ui.advance_cursor_after_rect(area);
    node_hover
}

/// The panel: header buttons, the index status, and one or two inspections.
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    state: ExplainUiState,
    props: &ExplainProps<'_>,
) -> ExplainReport {
    let mut report = ExplainReport::default();
    egui::Frame::new()
        .inner_margin(egui::Margin::same(EXPLAIN_PAD))
        .show(ui, |ui| {
            report.node_hover = show_frame(ui, state, props, &mut report.events);
        });
    report
}

fn show_header(ui: &mut egui::Ui, expansion: PanelExpansion, events: &mut Vec<ExplainEvent>) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Explain").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if super::kit::icon_button(ui, "x", "Hide")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                events.push(ExplainEvent::Hide);
            }
            if matches!(expansion, PanelExpansion::Expanded) {
                if super::kit::icon_button(ui, "corners-in", "Restore the three columns")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    events.push(ExplainEvent::Restore);
                }
            } else if super::kit::icon_button(
                ui,
                "corners-out",
                "Show before and after side by side",
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            {
                events.push(ExplainEvent::Expand);
            }
        });
    });
}

fn show_frame(
    ui: &mut egui::Ui,
    state: ExplainUiState,
    props: &ExplainProps<'_>,
    events: &mut Vec<ExplainEvent>,
) -> Option<String> {
    ui.set_width(ui.available_width());
    let expansion = if state.expanded {
        PanelExpansion::Expanded
    } else {
        PanelExpansion::Normal
    };
    show_header(ui, expansion, events);
    let mut node_hover = None;
    let Some(repo) = &props.repo else {
        ui.label("Open a repository to see structure.");
        return None;
    };
    let panes = repo.panes;
    let has_inspection = panes.current_path.is_some()
        || panes.before_path.is_some()
        || panes.current_refs.is_some()
        || panes.before_refs.is_some();
    let (file, lines) = repo.diff.unwrap_or(("", &[]));
    if state.expanded || repo.diff.is_some() {
        if !has_inspection && paint_index_status(ui, repo) {
            ui.separator();
        }
        let layout = explain_layout(expansion);
        return paint_paired(
            ui,
            layout,
            &ExplainPaint {
                panes,
                file,
                lines,
                editor_symbol: props.editor_symbol,
            },
            state.stack_ratio,
            events,
        );
    }
    let show_current_inspection = panes.current_path.is_some() || panes.current_refs.is_some();
    egui::ScrollArea::vertical()
        .id_salt("explain-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !has_inspection && paint_index_status(ui, repo) {
                ui.separator();
            }
            if let Some(path) = &panes.current_path {
                node_hover =
                    show_call_path(ui, path, ExplainPane::Current, props.editor_symbol, events);
                match &panes.current {
                    Some(cursor) => show_cursor_line(ui, cursor),
                    None => {
                        ui.label(egui::RichText::new("Under cursor").small().weak());
                    }
                }
            } else if let Some(refs) = &panes.current_refs {
                show_references(ui, refs, ExplainPane::Current, events);
                if let Some(cursor) = &panes.current {
                    ui.separator();
                    show_cursor_line(ui, cursor);
                }
            }
            let presence = if show_current_inspection {
                CallPathPresence::Present
            } else {
                CallPathPresence::Absent
            };
            for title in explain_section_titles(presence) {
                ui.label(egui::RichText::new(*title).strong());
                if *title == "Under cursor" {
                    match &panes.current {
                        None => {
                            ui.label(
                                "Hover an identifier. Hold Ctrl or Cmd to underline the symbol under the pointer, then click to jump.",
                            );
                        }
                        Some(cursor) if cursor.pending_index => {
                            ui.label("Indexing…");
                        }
                        Some(cursor) => {
                            show_cursor(ui, cursor, ExplainPane::Current, file, lines, events);
                        }
                    }
                }
            }
        });
    node_hover
}

fn paint_index_status(ui: &mut egui::Ui, repo: &ExplainRepo<'_>) -> bool {
    if !repo.index_ready {
        ui.label("Indexing…");
        return true;
    }
    if repo.index.truncated || repo.index.files_skipped > 0 {
        ui.label("Some files were not indexed.");
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::CallPathPresence;
    use super::ColorMode;
    use super::ExplainLayout;
    use super::ExplainPane;
    use super::ExplainRegion;
    use super::PanelExpansion;
    use super::SymbolChange;
    use super::SymbolTone;
    use super::activate_explain_link;
    use super::call_path_in;
    use super::classify_cursor;
    use super::classify_symbol;
    use super::explain_layout;
    use super::explain_pane_for_span;
    use super::pane_in_region;
    use super::place_call_path;
    use super::place_explain_click;
    use super::symbol_tone;
    use super::tone_rgb;
    use crate::diff::DiffLayout;
    use crate::diff::LineKind;
    use crate::diff::parse_unified;
    use crate::ui::fixtures::cursor_named;
    use crate::ui::fixtures::cursor_symbol;
    use crate::ui::fixtures::symbol;

    #[test]
    fn explain_has_no_symbols_in_this_file_section() {
        for presence in [CallPathPresence::Absent, CallPathPresence::Present] {
            let titles = super::explain_section_titles(presence);
            assert!(titles.iter().all(|title| *title != "Symbols in this file"));
        }
    }

    #[test]
    fn current_click_fills_the_upper_pane_and_before_click_fills_the_lower() {
        let mut panes = super::ExplainPanes::default();
        let right = explain_pane_for_span(DiffLayout::Split, 1, Some(LineKind::Context)).unwrap();
        let left = explain_pane_for_span(DiffLayout::Split, 0, Some(LineKind::Removed)).unwrap();
        place_explain_click(&mut panes, right, cursor_named("right_fn"));
        place_explain_click(&mut panes, left, cursor_named("left_fn"));

        let stacked = explain_layout(PanelExpansion::Normal);
        assert_eq!(stacked, ExplainLayout::Stacked);
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Upper),
            Some(ExplainPane::Current)
        );
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Lower),
            Some(ExplainPane::Before)
        );
        assert_eq!(panes.current.as_ref().unwrap().query, "right_fn");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let added = explain_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Added)).unwrap();
        place_explain_click(&mut panes, added, cursor_named("added_line"));
        assert_eq!(added, ExplainPane::Current);
        assert_eq!(panes.current.as_ref().unwrap().query, "added_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let context =
            explain_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Context)).unwrap();
        place_explain_click(&mut panes, context, cursor_named("context_line"));
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let removed =
            explain_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Removed)).unwrap();
        place_explain_click(&mut panes, removed, cursor_named("deleted_line"));
        assert_eq!(removed, ExplainPane::Before);
        assert_eq!(panes.before.as_ref().unwrap().query, "deleted_line");
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
    }

    #[test]
    fn expand_switches_to_a_vertical_before_current_layout() {
        let stacked = explain_layout(PanelExpansion::Normal);
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Upper),
            Some(ExplainPane::Current)
        );
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Lower),
            Some(ExplainPane::Before)
        );
        assert!(pane_in_region(stacked, ExplainRegion::Left).is_none());

        let expanded = explain_layout(PanelExpansion::Expanded);
        assert_eq!(expanded, ExplainLayout::Vertical);
        assert_eq!(
            pane_in_region(expanded, ExplainRegion::Left),
            Some(ExplainPane::Before)
        );
        assert_eq!(
            pane_in_region(expanded, ExplainRegion::Right),
            Some(ExplainPane::Current)
        );
        assert!(pane_in_region(expanded, ExplainRegion::Upper).is_none());
        assert_ne!(
            pane_in_region(expanded, ExplainRegion::Left),
            pane_in_region(expanded, ExplainRegion::Right)
        );
    }

    #[test]
    fn added_deleted_and_edited_symbols_take_green_red_and_amber() {
        let rewritten = parse_unified(
            "\
@@ -1,3 +1,6 @@
-fn foo(a: i32) {
-    old();
-}
+fn foo(a: i32, b: i32) {
+    new();
+}
+fn bar() {
+    fresh();
+}
",
        );
        let foo = classify_symbol(&rewritten.lines, "foo", 1, 3);
        let bar = classify_symbol(&rewritten.lines, "bar", 4, 6);
        assert_eq!(foo, SymbolChange::Changed);
        assert_eq!(symbol_tone(foo), SymbolTone::Amber);
        assert_ne!(symbol_tone(foo), SymbolTone::Green);
        assert_eq!(bar, SymbolChange::Added);
        assert_eq!(symbol_tone(bar), SymbolTone::Green);

        let edited = parse_unified(
            "\
@@ -1,4 +1,4 @@
 fn edited() {
-    old();
+    new();
 }
 fn kept() {
     same();
 }
",
        );
        let edited_change = classify_symbol(&edited.lines, "edited", 1, 3);
        let kept = classify_symbol(&edited.lines, "kept", 4, 6);
        assert_eq!(edited_change, SymbolChange::Changed);
        assert_eq!(symbol_tone(edited_change), SymbolTone::Amber);
        assert_eq!(kept, SymbolChange::Unchanged);
        assert_eq!(symbol_tone(kept), SymbolTone::Normal);

        let removed = parse_unified(
            "\
@@ -1,6 +1,3 @@
 fn stay() {
     same();
 }
-fn gone() {
-    x();
-}
",
        );
        let mut gone = cursor_named("gone");
        gone.from_file = "src/lib.rs".to_owned();
        assert_eq!(
            classify_cursor(&gone, "src/lib.rs", &removed.lines),
            SymbolChange::Deleted
        );
        assert_eq!(
            symbol_tone(classify_cursor(&gone, "src/lib.rs", &removed.lines)),
            SymbolTone::Red
        );
        let stay = cursor_symbol(symbol("stay", "src/lib.rs", 1, 3));
        assert_eq!(
            classify_cursor(&stay, "src/lib.rs", &removed.lines),
            SymbolChange::Unchanged
        );

        for mode in [ColorMode::Dark, ColorMode::Light] {
            let (red, green, blue) = tone_rgb(SymbolTone::Amber, mode).unwrap();
            assert!(red > green && green > blue);
            assert!(red - green > 40);
            let (red, green, blue) = tone_rgb(SymbolTone::Green, mode).unwrap();
            assert!(green > red && green > blue);
            let (red, green, blue) = tone_rgb(SymbolTone::Red, mode).unwrap();
            assert!(red > green && red > blue);
        }
    }

    #[test]
    fn a_link_while_expanded_leaves_the_split_and_selects_that_target() {
        let mut expanded = true;
        let mut panes = super::ExplainPanes {
            current: Some(cursor_named("current_fn")),
            before: Some(cursor_named("before_fn")),
            ..Default::default()
        };
        let parse = symbol("parse", "src/lib.rs", 40, 48);
        let selected = activate_explain_link(
            &mut expanded,
            &mut panes,
            ExplainPane::Current,
            cursor_symbol(parse),
        );
        assert!(!expanded);
        let layout = explain_layout(PanelExpansion::Normal);
        assert_eq!(layout, ExplainLayout::Stacked);
        assert_eq!(selected.name, "parse");
        assert_eq!(selected.path, "src/lib.rs");
        assert_eq!(selected.line, 40);
        assert_eq!(selected.pane, ExplainPane::Current);
        assert_eq!(
            pane_in_region(layout, ExplainRegion::Upper),
            Some(ExplainPane::Current)
        );
        let current = panes.current.as_ref().unwrap();
        assert_eq!(current.best.as_ref().unwrap().name, "parse");
        assert_eq!(current.best.as_ref().unwrap().path, "src/lib.rs");
        assert_eq!(current.best.as_ref().unwrap().start_line, 40);
        assert_eq!(panes.before.as_ref().unwrap().query, "before_fn");

        expanded = true;
        let old = symbol("old_parse", "src/lib.rs", 10, 18);
        let selected = activate_explain_link(
            &mut expanded,
            &mut panes,
            ExplainPane::Before,
            cursor_symbol(old),
        );
        assert!(!expanded);
        assert_eq!(selected.name, "old_parse");
        assert_eq!(selected.line, 10);
        assert_eq!(
            pane_in_region(explain_layout(PanelExpansion::Normal), ExplainRegion::Lower),
            Some(ExplainPane::Before)
        );
        assert_eq!(
            panes.before.as_ref().unwrap().best.as_ref().unwrap().name,
            "old_parse"
        );
        assert_eq!(
            panes.current.as_ref().unwrap().best.as_ref().unwrap().name,
            "parse"
        );
    }

    fn path_for(target: &str, caller: &str) -> super::CallPathView {
        crate::ui::fixtures::call_path_view(target, &[&[caller]])
    }

    fn caller_name(view: &super::CallPathView) -> &str {
        view.path.chains[0][0].name.as_str()
    }

    #[test]
    fn call_path_from_each_side_keeps_its_own_graph() {
        let mut panes = super::ExplainPanes::default();
        let before = explain_pane_for_span(DiffLayout::Split, 0, Some(LineKind::Removed)).unwrap();
        let current = explain_pane_for_span(DiffLayout::Split, 1, Some(LineKind::Context)).unwrap();
        place_call_path(&mut panes, before, path_for("resolve_role", "from_left"));
        place_call_path(&mut panes, current, path_for("resolve_role", "from_right"));

        let stacked = explain_layout(PanelExpansion::Normal);
        let upper = pane_in_region(stacked, ExplainRegion::Upper).unwrap();
        let lower = pane_in_region(stacked, ExplainRegion::Lower).unwrap();
        let upper_path = call_path_in(&panes, upper).unwrap();
        let lower_path = call_path_in(&panes, lower).unwrap();
        assert_eq!(upper_path.path.target, "resolve_role");
        assert_eq!(lower_path.path.target, "resolve_role");
        assert_eq!(caller_name(upper_path), "from_right");
        assert_eq!(caller_name(lower_path), "from_left");
        assert_ne!(caller_name(upper_path), caller_name(lower_path));

        place_call_path(&mut panes, current, path_for("resolve_role", "later_right"));
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Current).unwrap()),
            "later_right"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Before).unwrap()),
            "from_left"
        );

        let mut panes = super::ExplainPanes::default();
        let added = explain_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Added)).unwrap();
        place_call_path(&mut panes, added, path_for("resolve_role", "from_added"));
        let removed =
            explain_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Removed)).unwrap();
        place_call_path(
            &mut panes,
            removed,
            path_for("resolve_role", "from_deleted"),
        );
        assert_eq!(added, ExplainPane::Current);
        assert_eq!(removed, ExplainPane::Before);
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Current).unwrap()),
            "from_added"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Before).unwrap()),
            "from_deleted"
        );

        place_call_path(&mut panes, before, path_for("resolve_role", "later_left"));
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Before).unwrap()),
            "later_left"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ExplainPane::Current).unwrap()),
            "from_added"
        );

        let expanded = explain_layout(PanelExpansion::Expanded);
        let left = pane_in_region(expanded, ExplainRegion::Left).unwrap();
        let right = pane_in_region(expanded, ExplainRegion::Right).unwrap();
        assert_eq!(
            caller_name(call_path_in(&panes, left).unwrap()),
            "later_left"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, right).unwrap()),
            "from_added"
        );
    }

    #[test]
    fn stacked_panes_keep_their_minimums_fill_the_panel_and_never_collapse() {
        let fits = 2.0 * super::STACK_PANE_MIN + super::STACK_GAP;
        for height in [0.0, 40.0, 150.0, fits - 1.0, fits, 400.0, 900.0, 2400.0] {
            for ratio in [-1.0, 0.0, 0.1, 0.5, 0.9, 1.0, 5.0, f32::NAN] {
                let area =
                    egui::Rect::from_min_size(egui::pos2(10.0, 30.0), egui::vec2(320.0, height));
                let [upper, divider, lower] = super::stacked_rects(area, ratio);
                let case = format!("height {height} ratio {ratio}");
                assert!(upper.height() >= 0.0 && lower.height() >= 0.0, "{case}");
                assert!((upper.top() - area.top()).abs() < 0.01, "{case}");
                assert!((upper.bottom() - divider.top()).abs() < 0.01, "{case}");
                assert!((divider.bottom() - lower.top()).abs() < 0.01, "{case}");
                assert!((lower.bottom() - area.bottom()).abs() < 0.01, "{case}");
                if height >= fits {
                    assert!(upper.height() >= super::STACK_PANE_MIN - 0.01, "{case}");
                    assert!(lower.height() >= super::STACK_PANE_MIN - 0.01, "{case}");
                } else {
                    assert!(
                        (upper.height() - lower.height()).abs() < 0.01,
                        "{case}: a short panel splits evenly"
                    );
                }
            }
        }
    }

    #[test]
    fn a_stored_share_survives_a_resize_and_a_drag_clamps_at_each_minimum() {
        let area = |height: f32| {
            egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(300.0, height))
        };
        let tall = area(800.0);
        let total = tall.height() - super::STACK_GAP;
        let pointer = tall.top() + total * 0.7 + super::STACK_GAP * 0.5;
        let ratio = super::dragged_stack_ratio(tall, pointer, 0.5);
        assert!((ratio - 0.7).abs() < 0.001, "got {ratio}");
        for height in [500.0, 800.0, 1600.0] {
            let [upper, _, lower] = super::stacked_rects(area(height), ratio);
            let share = upper.height() / (upper.height() + lower.height());
            assert!(
                (share - 0.7).abs() < 0.001,
                "height {height}: share {share}"
            );
        }

        let bottom = super::dragged_stack_ratio(tall, tall.bottom() + 400.0, 0.5);
        let [_, _, lower] = super::stacked_rects(tall, bottom);
        assert!((lower.height() - super::STACK_PANE_MIN).abs() < 0.01);
        let top = super::dragged_stack_ratio(tall, tall.top() - 400.0, 0.5);
        let [upper, _, _] = super::stacked_rects(tall, top);
        assert!((upper.height() - super::STACK_PANE_MIN).abs() < 0.01);
        // Once the window grows, the dragged-down share gives the lower pane more than its minimum.
        let [_, _, grown] = super::stacked_rects(area(1600.0), bottom);
        assert!(grown.height() > super::STACK_PANE_MIN + 50.0);

        let short = area(150.0);
        assert!(
            (super::dragged_stack_ratio(short, short.bottom(), 0.4) - 0.4).abs() < f32::EPSILON
        );
    }

    /// One real frame of the stacked panes. Returns the area they filled and the cursor.
    fn run_stack_frame(
        ctx: &egui::Context,
        ratio: &mut f32,
        time: f64,
        pos: Option<egui::Pos2>,
        press: Option<bool>,
    ) -> (egui::Rect, egui::CursorIcon) {
        let mut events = Vec::new();
        if let Some(pos) = pos {
            events.push(egui::Event::PointerMoved(pos));
            if let Some(pressed) = press {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 700.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let panes = super::ExplainPanes::default();
        let mut area = egui::Rect::NOTHING;
        let output = ctx.run_ui(input, |ui| {
            area = ui.available_rect_before_wrap();
            let paint = super::ExplainPaint {
                panes: &panes,
                file: "",
                lines: &[],
                editor_symbol: None,
            };
            let mut events = Vec::new();
            let _ = super::paint_paired(ui, ExplainLayout::Stacked, &paint, *ratio, &mut events);
            for event in &events {
                if let super::ExplainEvent::StackRatio(next) = event {
                    *ratio = *next;
                }
            }
        });
        let cursor = output.platform_output.cursor_icon;
        output.drop_without_applying_deltas();
        (area, cursor)
    }

    #[test]
    fn dragging_the_stack_divider_grows_the_current_pane() {
        let ctx = egui::Context::default();
        let mut ratio = 0.5;
        let (area, _) = run_stack_frame(&ctx, &mut ratio, 0.1, None, None);
        let [before, divider, _] = super::stacked_rects(area, ratio);
        let grab = divider.center();
        let (_, cursor) = run_stack_frame(&ctx, &mut ratio, 0.2, Some(grab), None);
        assert_eq!(cursor, egui::CursorIcon::ResizeVertical);
        run_stack_frame(&ctx, &mut ratio, 0.3, Some(grab), Some(true));
        let mut at = grab;
        for (step, time) in [0.4, 0.5, 0.6].into_iter().enumerate() {
            at = egui::pos2(grab.x, grab.y + 60.0 * (crate::count_f32(step) + 1.0));
            run_stack_frame(&ctx, &mut ratio, time, Some(at), None);
        }
        run_stack_frame(&ctx, &mut ratio, 0.7, Some(at), Some(false));
        let [after, divider_after, lower] = super::stacked_rects(area, ratio);
        assert!(
            (after.height() - before.height() - 180.0).abs() < 1.0,
            "upper pane went from {} to {}",
            before.height(),
            after.height()
        );
        assert!((divider_after.center().y - at.y).abs() < 1.0);
        assert!(lower.height() >= super::STACK_PANE_MIN - 0.01);

        let away = egui::pos2(grab.x, area.top() + 20.0);
        let (_, cursor) = run_stack_frame(&ctx, &mut ratio, 0.8, Some(away), None);
        assert_ne!(cursor, egui::CursorIcon::ResizeVertical);
        let kept = ratio;
        run_stack_frame(&ctx, &mut ratio, 0.9, Some(away), Some(true));
        run_stack_frame(
            &ctx,
            &mut ratio,
            1.0,
            Some(egui::pos2(away.x, away.y + 200.0)),
            None,
        );
        run_stack_frame(
            &ctx,
            &mut ratio,
            1.1,
            Some(egui::pos2(away.x, away.y + 200.0)),
            Some(false),
        );
        assert!(
            (ratio - kept).abs() < f32::EPSILON,
            "a drag inside the current pane moved the divider"
        );
    }

    #[test]
    fn a_deleted_function_on_the_base_side_still_offers_the_toolbar() {
        let temp = crate::test_support::TempDir::new("deleted-fn");
        let source = "fn first_line() {}\nfn clip_line(line: &str) -> &str { line }\n";
        std::fs::write(temp.join("lib.rs"), source).unwrap();
        let index = crate::symbols::index_repo(&temp);
        let parsed = parse_unified(
            "\
@@ -1,4 +1,2 @@
 fn first_line() {}
-fn last_line(text: &str) -> Option<&str> {
-    last_line(text)
-}
 fn clip_line(line: &str) -> &str { line }
",
        );
        let definition = "fn last_line(text: &str) -> Option<&str> {";
        let call = "    last_line(text)";
        assert!(
            !index.shows_toolbar(
                "last_line",
                "lib.rs",
                Some(2),
                Some(3),
                crate::symbols::NameRole::Value
            ),
            "the review index does not contain the deleted function"
        );
        assert!(super::removed_line_offers_toolbar(
            &index,
            "lib.rs",
            "last_line",
            definition,
            &parsed.lines
        ));
        assert!(super::removed_line_offers_toolbar(
            &index,
            "lib.rs",
            "last_line",
            call,
            &parsed.lines
        ));
        assert!(!super::removed_line_offers_toolbar(
            &index,
            "lib.rs",
            "missing",
            "    missing()",
            &parsed.lines
        ));
        assert!(super::removed_line_offers_toolbar(
            &index,
            "lib.rs",
            "first_line",
            "    first_line()",
            &[]
        ));
        assert!(!super::removed_line_offers_toolbar(
            &index,
            "lib.rs",
            "crate",
            "pub(crate) fn first_line() {}",
            &parsed.lines
        ));
    }

    #[test]
    fn references_and_call_path_replace_only_their_own_pane() {
        let mut panes = super::ExplainPanes::default();
        let path_current = crate::ui::fixtures::call_path_view("parse", &[&["run"]]);
        let path_before = crate::ui::fixtures::call_path_view("old_parse", &[&["legacy"]]);
        let refs_current = crate::ui::fixtures::variable_references_view();

        super::place_call_path(&mut panes, ExplainPane::Current, path_current);
        super::place_call_path(&mut panes, ExplainPane::Before, path_before);
        assert!(super::call_path_in(&panes, ExplainPane::Current).is_some());
        assert!(super::call_path_in(&panes, ExplainPane::Before).is_some());

        super::place_references(&mut panes, ExplainPane::Current, refs_current);
        assert!(super::call_path_in(&panes, ExplainPane::Current).is_none());
        assert_eq!(
            super::references_in(&panes, ExplainPane::Current).map(|v| v.list.target.as_str()),
            Some("total")
        );
        assert_eq!(
            super::call_path_in(&panes, ExplainPane::Before).map(|v| v.path.target.as_str()),
            Some("old_parse")
        );

        let refs_before = crate::ui::fixtures::function_references_view();
        super::place_references(&mut panes, ExplainPane::Before, refs_before);
        assert!(super::call_path_in(&panes, ExplainPane::Before).is_none());
        assert_eq!(
            super::references_in(&panes, ExplainPane::Before).map(|v| v.list.target.as_str()),
            Some("parse")
        );
        assert_eq!(
            super::references_in(&panes, ExplainPane::Current).map(|v| v.list.target.as_str()),
            Some("total")
        );
    }
}
