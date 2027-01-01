//! Context panel. Independent source inspections for both sides of a comparison.
use super::{
    dock::{self, Tool},
    widgets::ToolTab,
};
use crate::diff::DiffLine;
use crate::diff::LineKind;
use crate::symbols::ReferenceList;
use crate::symbols::SymbolIndex;
use crate::ui::CursorInfo;
use crate::ui::call_path::CallPathEvent;
use crate::ui::call_path::CallPathProps;
use crate::ui::call_path::CallPathView;
use crate::ui::kit;
use crate::ui::references::ReferenceEvent;
use crate::ui::references::ReferenceProps;
use crate::ui::worker::{Priority, Worker};
use std::sync::{Arc, Weak};

/// Padding inside the context frame, in points. Body text stays off the edge.
pub(in crate::ui) const CONTEXT_PAD: i8 = 16;

/// Which inspection a click or a link belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ContextPane {
    /// Current commit. Upper pane, or the right column when expanded.
    Current,
    /// Structure before the commit. Lower pane, or the left column when expanded.
    Before,
}

/// Where a pane is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ContextRegion {
    Upper,
    Lower,
    Left,
    Right,
}

/// Stacked panes, or the expanded before | current columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ContextLayout {
    /// Current commit above the structure before the commit.
    Stacked,
    /// Structure before the commit on the left, current commit on the right.
    Vertical,
}

/// How a commit changed a symbol. The hue is applied to the symbol name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SymbolChange {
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
pub(in crate::ui) enum SymbolTone {
    Green,
    Red,
    Amber,
    Normal,
}

#[derive(Default)]
pub(in crate::ui) struct ContextPanes {
    pub(in crate::ui) refresh: Option<Worker<Inspection>>,
    pub(in crate::ui) refreshing_path: Option<u64>,
    pub(in crate::ui) requested: std::cell::Cell<Option<ToolTab>>,
    /// Current commit.
    pub(in crate::ui) current: Option<CursorInfo>,
    /// Structure before the commit.
    pub(in crate::ui) before: Option<CursorInfo>,
    /// Call path for the current commit. Independent of `before_path`.
    pub(in crate::ui) current_path: Option<CallPathView>,
    /// Call path for the structure before the commit.
    pub(in crate::ui) before_path: Option<CallPathView>,
    /// References for the current commit. Independent of call paths.
    pub(in crate::ui) current_refs: Option<ReferenceList>,
    /// References for the structure before the commit.
    pub(in crate::ui) before_refs: Option<ReferenceList>,
}

/// The symbol a link selected, after expanded mode has been left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ContextTarget {
    pub(in crate::ui) pane: ContextPane,
    pub(in crate::ui) name: String,
    pub(in crate::ui) path: String,
    pub(in crate::ui) line: u32,
}

/// Window state for the panel, kept by the host across frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::ui) struct ContextUiState {
    pub open: bool,
    /// Kept for the life of the window. Collapse returns to the side column.
    pub expanded: bool,
    /// Share of the stacked height given to the current commit.
    pub stack_ratio: f32,
    /// None shows only the selected tool. Otherwise both tools are visible.
    pub top: Option<Tool>,
    pub dock_ratio: f32,
    pub windows: dock::Windows,
}

impl Default for ContextUiState {
    fn default() -> Self {
        Self {
            open: true,
            expanded: false,
            stack_ratio: 0.5,
            top: None,
            dock_ratio: 0.5,
            windows: dock::Windows::None,
        }
    }
}

impl ContextUiState {
    /// Applies the panel's own events. Returns `false` for an event the host handles.
    pub(in crate::ui) fn on_event(&mut self, event: &ContextEvent) -> bool {
        match event {
            ContextEvent::Hide => {
                self.open = false;
                self.expanded = false;
            }
            ContextEvent::Show(_) => {
                self.open = true;
                self.expanded = false;
                self.top = None;
            }
            ContextEvent::Stack(top) => self.top = Some(*top),
            ContextEvent::DockRatio(ratio) => self.dock_ratio = *ratio,
            ContextEvent::PopOut(tool) => self.pop_out(*tool),
            ContextEvent::DockBack(tool) => self.dock_back(*tool),
            ContextEvent::Expand(_) => self.expanded = true,
            ContextEvent::Restore => self.expanded = false,
            ContextEvent::StackRatio(ratio) => self.stack_ratio = *ratio,
            ContextEvent::CycleEdge { .. } => {
                self.expanded = false;
                return false;
            }
            ContextEvent::OpenSymbol { .. }
            | ContextEvent::RefreshPath
            | ContextEvent::Retarget { .. }
            | ContextEvent::OpenReference { .. } => return false,
        }
        true
    }
}

pub(in crate::ui) struct ContextProps<'a> {
    /// Absent until a repository is open.
    pub repo: Option<ContextRepo<'a>>,
    /// Symbol address under the pointer in the code view. Its graph box is outlined.
    pub editor_symbol: Option<&'a str>,
}

pub(in crate::ui) struct ContextRepo<'a> {
    pub panes: &'a ContextPanes,
    pub index: &'a SymbolIndex,
    /// The index finished building. Until then the status line says so.
    pub index_ready: bool,
    pub before_index: Option<&'a SymbolIndex>,
    pub indexing: bool,
    pub processing_paths: bool,
    /// Path and lines of the open diff. `None` when a file or nothing is open.
    pub diff: Option<(&'a str, &'a [DiffLine])>,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum ContextEvent {
    Hide,
    PopOut(Tool),
    DockBack(Tool),
    Show(Tool),
    Stack(Tool),
    DockRatio(f32),
    Expand(Tool),
    Restore,
    /// The stacked divider moved. The share already holds both pane minimums.
    StackRatio(f32),
    OpenSymbol {
        path: String,
        line: u32,
        name: String,
        address: String,
        pane: ContextPane,
    },
    RefreshPath,
    Retarget {
        address: String,
        pane: ContextPane,
    },
    CycleEdge {
        from: String,
        to: String,
        pane: ContextPane,
    },
    /// A row in the references list. `start` and `end` are char columns.
    OpenReference {
        pane: ContextPane,
        path: String,
        line: u32,
        name: String,
        start: usize,
        end: usize,
    },
}

#[derive(Default)]
pub(in crate::ui) struct ContextReport {
    pub tab: ToolTab,
    pub events: Vec<ContextEvent>,
    /// Graph node under the pointer, so the code view can mark its occurrences.
    pub node_hover: Option<String>,
}

struct SpanStats {
    context: u32,
    added: u32,
    removed_inside: u32,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum PanelExpansion {
    Normal,
    Expanded,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ColorMode {
    Light,
    Dark,
}

pub(in crate::ui) fn context_layout(expansion: PanelExpansion) -> ContextLayout {
    match expansion {
        PanelExpansion::Expanded => ContextLayout::Vertical,
        PanelExpansion::Normal => ContextLayout::Stacked,
    }
}

/// Region that draws `pane` for this layout. The other axis is unused.
pub(in crate::ui) fn pane_in_region(
    layout: ContextLayout,
    region: ContextRegion,
) -> Option<ContextPane> {
    match (layout, region) {
        (ContextLayout::Stacked, ContextRegion::Upper)
        | (ContextLayout::Vertical, ContextRegion::Right) => Some(ContextPane::Current),
        (ContextLayout::Stacked, ContextRegion::Lower)
        | (ContextLayout::Vertical, ContextRegion::Left) => Some(ContextPane::Before),
        (ContextLayout::Stacked, ContextRegion::Left | ContextRegion::Right)
        | (ContextLayout::Vertical, ContextRegion::Upper | ContextRegion::Lower) => None,
    }
}

/// Pane a diff click should fill. `layout` distinguishes side-by-side from unified view.
/// `side` 0 is the left pane. A context line updates the current commit only.
pub(in crate::ui) fn context_pane_for_span(
    layout: crate::diff::DiffLayout,
    side: u8,
    kind: Option<LineKind>,
) -> Option<ContextPane> {
    if layout == crate::diff::DiffLayout::Split {
        return match side {
            0 => Some(ContextPane::Before),
            1 => Some(ContextPane::Current),
            _ => None,
        };
    }
    match kind {
        Some(LineKind::Added | LineKind::Context) => Some(ContextPane::Current),
        Some(LineKind::Removed) => Some(ContextPane::Before),
        Some(LineKind::HunkHeader) | None => None,
    }
}

/// Write one pane. The other pane is left as it was.
pub(in crate::ui) fn place_context_click(
    panes: &mut ContextPanes,
    pane: ContextPane,
    info: CursorInfo,
) {
    match pane {
        ContextPane::Current => panes.current = Some(info),
        ContextPane::Before => panes.before = Some(info),
    }
}

pub(in crate::ui) fn place_context_focus(
    panes: &mut ContextPanes,
    pane: Option<ContextPane>,
    info: CursorInfo,
) {
    place_context_click(panes, pane.unwrap_or(ContextPane::Current), info);
}

pub(in crate::ui) fn place_indexed_path(
    panes: &mut ContextPanes,
    pane: ContextPane,
    mut view: CallPathView,
    current: &Arc<SymbolIndex>,
) {
    if pane == ContextPane::Current {
        view.source = Some(Arc::clone(current));
    }
    place_call_path(panes, pane, view);
}

/// Explicit inspections select a tab without replacing the other result.
pub(in crate::ui) fn place_call_path(
    panes: &mut ContextPanes,
    pane: ContextPane,
    path: CallPathView,
) {
    panes.requested.set(Some(ToolTab::CallPaths));
    match pane {
        ContextPane::Current => panes.current_path = Some(path),
        ContextPane::Before => panes.before_path = Some(path),
    }
}
pub(in crate::ui) fn place_references(
    panes: &mut ContextPanes,
    pane: ContextPane,
    list: ReferenceList,
) {
    panes.requested.set(Some(ToolTab::References));
    match pane {
        ContextPane::Current => panes.current_refs = Some(list),
        ContextPane::Before => panes.before_refs = Some(list),
    }
}

pub(in crate::ui) struct Inspection {
    source: Weak<SymbolIndex>,
    path: Option<CallPathView>,
    refs: Option<(String, Option<ReferenceList>)>,
}

impl ContextPanes {
    pub(in crate::ui) fn edge_index<'a>(
        &'a self,
        pane: ContextPane,
        index: &'a SymbolIndex,
    ) -> &'a SymbolIndex {
        call_path_in(self, pane)
            .and_then(|view| view.source.as_deref())
            .unwrap_or(index)
    }

    pub(in crate::ui) fn refresh_path(&mut self) {
        if let Some(view) = &mut self.current_path {
            view.apply_update();
        }
    }

    /// One job per displayed comparison. Replacing the slot cancels its
    /// previous worker. Never install a result into a different inspection.
    pub(in crate::ui) fn refresh_async(&mut self, ctx: &egui::Context, index: &Arc<SymbolIndex>) {
        self.refresh = None;
        self.current = None;
        // Supersede the staged snapshot before cloning the visible map.
        if let Some(view) = &mut self.current_path {
            view.discard_update();
        }
        let mut path = self
            .current_path
            .clone()
            .filter(|v| !v.path.address.is_empty());
        self.refreshing_path = path.as_ref().map(|view| view.generation);
        let address = self
            .current_refs
            .as_ref()
            .map(|v| v.address.clone())
            .filter(|a| !a.is_empty());
        if path.is_none() && address.is_none() {
            return;
        }
        let index = Arc::clone(index);
        self.refresh = Worker::queued(Priority::Inspect, ctx.clone(), move |cancel| {
            if let Some(view) = &mut path {
                view.prepare_update(&index);
            }
            let refs = address
                .filter(|_| !cancel.load(std::sync::atomic::Ordering::Relaxed))
                .map(|a| {
                    let list = index.references_for_address(&a);
                    (a, list)
                });
            Inspection {
                source: Arc::downgrade(&index),
                path,
                refs,
            }
        })
        .ok();
    }

    pub(in crate::ui) fn poll_refresh(&mut self, index: &Arc<SymbolIndex>) {
        let Some(Ok(update)) = Worker::poll(&mut self.refresh) else {
            return;
        };
        if !update.source.ptr_eq(&Arc::downgrade(index)) {
            return;
        }
        if let Some(mut path) = update.path
            && self
                .current_path
                .as_ref()
                .is_some_and(|v| v.same_view(&path))
        {
            path.bind_update(index);
            self.current_path = Some(path);
        }
        if let Some((address, refs)) = update.refs
            && self
                .current_refs
                .as_ref()
                .is_some_and(|v| v.address == address)
        {
            self.current_refs = refs;
        }
    }
}

/// Checkout-backed providers only enrich the current index. Preserve the
/// independent inspection of the original side.
pub(in crate::ui) fn refresh_current(panes: &mut ContextPanes, index: &Arc<SymbolIndex>) {
    panes.refresh = None;
    // CursorInfo stores resolved declarations, but not the original query
    // coordinates needed to recompute them under different provider links.
    panes.current = None;
    if let Some(list) = &panes.current_refs
        && !list.address.is_empty()
    {
        panes.current_refs = index.references_for_address(&list.address);
    }
    if let Some(view) = &mut panes.current_path
        && !view.path.address.is_empty()
    {
        view.refresh(index);
        view.source = Some(Arc::clone(index));
    }
}

pub(in crate::ui) fn call_path_in(
    panes: &ContextPanes,
    pane: ContextPane,
) -> Option<&CallPathView> {
    match pane {
        ContextPane::Current => panes.current_path.as_ref(),
        ContextPane::Before => panes.before_path.as_ref(),
    }
}

pub(in crate::ui) fn refs_in(panes: &ContextPanes, pane: ContextPane) -> Option<&ReferenceList> {
    match pane {
        ContextPane::Current => panes.current_refs.as_ref(),
        ContextPane::Before => panes.before_refs.as_ref(),
    }
}

/// Salt for a pane's widgets, so two graphs of the same function can both be clicked.
pub(in crate::ui) fn pane_salt(pane: ContextPane) -> &'static str {
    match pane {
        ContextPane::Current => "current",
        ContextPane::Before => "before",
    }
}

/// Least height of a stacked pane: the title and a few lines of structure.
const STACK_PANE_MIN: f32 = 96.0;
/// Height of the draggable divider between the stacked panes.
const STACK_GAP: f32 = 12.0;
const STACK_DIVIDER_ID: &str = "context-stack-divider";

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

/// Leave the vertical split and select `info` in the pane the link was drawn in.
pub(in crate::ui) fn activate_context_link(
    expanded: &mut bool,
    panes: &mut ContextPanes,
    pane: ContextPane,
    info: CursorInfo,
) -> ContextTarget {
    *expanded = false;
    let target = ContextTarget {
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
    place_context_click(panes, pane, info);
    target
}

pub(in crate::ui) fn symbol_tone(change: SymbolChange) -> SymbolTone {
    match change {
        SymbolChange::Added => SymbolTone::Green,
        SymbolChange::Deleted => SymbolTone::Red,
        SymbolChange::Changed => SymbolTone::Amber,
        SymbolChange::Unchanged => SymbolTone::Normal,
    }
}

/// RGB for a tone. Amber stays orange: red leads, then green, then blue.
pub(in crate::ui) fn tone_rgb(tone: SymbolTone, mode: ColorMode) -> Option<(u8, u8, u8)> {
    let dark = matches!(mode, ColorMode::Dark);
    match tone {
        SymbolTone::Normal => None,
        SymbolTone::Green => Some(if dark { (126, 231, 135) } else { (15, 122, 55) }),
        SymbolTone::Red => Some(if dark { (255, 123, 114) } else { (207, 34, 46) }),
        SymbolTone::Amber => Some(if dark { (232, 146, 42) } else { (176, 96, 12) }),
    }
}

pub(in crate::ui) fn symbol_tone_color(ui: &egui::Ui, tone: SymbolTone) -> Option<egui::Color32> {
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
pub(in crate::ui) fn classify_symbol(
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
pub(in crate::ui) fn classify_cursor(
    cursor: &CursorInfo,
    file: &str,
    lines: &[DiffLine],
) -> SymbolChange {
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
            LineKind::HunkHeader => {}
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
            LineKind::HunkHeader | LineKind::Added | LineKind::Context => break,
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
            LineKind::HunkHeader => {}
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

/// A removed line can name a callable the After index no longer has.
///
/// The hovered line is enough when it is the definition. A call on another
/// removed line still counts when the base text of this diff defines that
/// function once. A name the After index can resolve does not need the old
/// line number, which is not a byte in the review file.
pub(in crate::ui) fn removed_line_offers_toolbar(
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

/// Symbol name to inspect on a deleted line. A definition keyword wins over a call.
pub(in crate::ui) fn deleted_line_query(text: &str) -> Option<String> {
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

impl ContextEvent {
    fn from_call_path(pane: ContextPane, event: CallPathEvent) -> Self {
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
            CallPathEvent::Retarget(address) => Self::Retarget { address, pane },
            CallPathEvent::CycleEdge { from, to } => Self::CycleEdge { from, to, pane },
        }
    }

    fn from_reference(pane: ContextPane, event: ReferenceEvent) -> Self {
        match event {
            ReferenceEvent::OpenDefinition {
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
            ReferenceEvent::OpenSite {
                path,
                line,
                name,
                start,
                end,
            } => Self::OpenReference {
                pane,
                path,
                line,
                name,
                start,
                end,
            },
        }
    }
}

/// One pane's diagram. Returns the box under the pointer.
fn show_call_path(
    ui: &mut egui::Ui,
    view: &CallPathView,
    processing: crate::ui::kit::Toggle,
    pane: ContextPane,
    editor_symbol: Option<&str>,
    events: &mut Vec<ContextEvent>,
) -> Option<String> {
    let props = CallPathProps {
        view,
        editor_symbol,
    };
    // Keep both revisions usable when the divider leaves only enough
    // room for the controls. The scrollbar also works over a zoomable map.
    let height = ui.available_height();
    let report = egui::ScrollArea::vertical()
        .id_salt(("call-path-scroll", pane_salt(pane)))
        .min_scrolled_height(0.)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_height(height.max(300.));
            ui.push_id(pane_salt(pane), |ui| {
                crate::ui::call_path::show(ui, &props, processing)
            })
            .inner
        })
        .inner;
    if report.refresh {
        events.push(ContextEvent::RefreshPath);
    }
    events.extend(
        report
            .events
            .into_iter()
            .map(|event| ContextEvent::from_call_path(pane, event)),
    );
    report.node_hover
}

fn show_references(
    ui: &mut egui::Ui,
    list: &ReferenceList,
    pane: ContextPane,
    events: &mut Vec<ContextEvent>,
) {
    let props = ReferenceProps { list };
    let report = ui
        .push_id(("references", pane_salt(pane)), |ui| {
            crate::ui::references::show(ui, &props)
        })
        .inner;
    events.extend(
        report
            .events
            .into_iter()
            .map(|event| ContextEvent::from_reference(pane, event)),
    );
}

fn pane_title(pane: ContextPane) -> &'static str {
    match pane {
        ContextPane::Current => "Current commit",
        ContextPane::Before => "Before this commit",
    }
}

fn cursor_in(panes: &ContextPanes, pane: ContextPane) -> Option<&CursorInfo> {
    match pane {
        ContextPane::Current => panes.current.as_ref(),
        ContextPane::Before => panes.before.as_ref(),
    }
}

pub(in crate::ui) fn show_cursor(
    ui: &mut egui::Ui,
    cursor: &CursorInfo,
    pane: ContextPane,
    file: &str,
    lines: &[DiffLine],
    events: &mut Vec<ContextEvent>,
) {
    if cursor.pending_index {
        ui.weak("Indexing…");
        return;
    }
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
        if ui.add(kit::button("Open definition")).clicked() {
            events.push(ContextEvent::OpenSymbol {
                path: best.path.clone(),
                line: best.start_line,
                name: best.name.clone(),
                address: best.address.clone(),
                pane,
            });
        }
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
            if ui.add(kit::button("Open enclosing function")).clicked() {
                events.push(ContextEvent::OpenSymbol {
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
            if ui.add(kit::button(label)).clicked() {
                events.push(ContextEvent::OpenSymbol {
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

struct ContextPaint<'a> {
    processing_paths: bool,
    panes: &'a ContextPanes,
    tab: ToolTab,
    editor_symbol: Option<&'a str>,
}
impl ContextPaint<'_> {
    fn path_progress(&self, ui: &egui::Ui, pane: ContextPane, path: &CallPathView) -> kit::Toggle {
        if pane == ContextPane::Before {
            return kit::Toggle::Off;
        }
        let key = ui.make_persistent_id("path-progress");
        let waiting =
            self.panes.refresh.is_some() && self.panes.refreshing_path == Some(path.generation);
        if !waiting && !self.processing_paths {
            ui.data_mut(|data| data.remove::<(u64, f64)>(key));
            return kit::Toggle::Off;
        }

        // Indexing has already passed its grace period. Carry its visible state
        // through the last inspection, but debounce an inspection starting alone.
        let now = ui.input(|input| input.time);
        let reveal = ui.data_mut(|data| {
            let delay = crate::ui::app::PROGRESS_SHOW_DELAY.as_secs_f64();
            let (generation, at) =
                data.get_temp_mut_or_insert_with(key, || (path.generation, now + delay));
            if self.processing_paths || *generation != path.generation {
                *generation = path.generation;
                *at = if self.processing_paths {
                    now
                } else {
                    now + delay
                };
            }
            *at
        });
        if reveal > now {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(reveal - now));
        }
        (reveal <= now).into()
    }
}

fn paint_pane(
    ui: &mut egui::Ui,
    pane: ContextPane,
    paint: &ContextPaint<'_>,
    events: &mut Vec<ContextEvent>,
) -> Option<String> {
    ui.strong(pane_title(pane));
    paint_result(ui, pane, paint, events)
}
fn paint_result(
    ui: &mut egui::Ui,
    pane: ContextPane,
    paint: &ContextPaint<'_>,
    events: &mut Vec<ContextEvent>,
) -> Option<String> {
    if paint.tab == ToolTab::CallPaths {
        if let Some(path) = call_path_in(paint.panes, pane) {
            return show_call_path(
                ui,
                path,
                paint.path_progress(ui, pane, path),
                pane,
                paint.editor_symbol,
                events,
            );
        }
    } else if let Some(list) = refs_in(paint.panes, pane) {
        egui::ScrollArea::vertical()
            .id_salt(("refs", pane_salt(pane)))
            .show(ui, |ui| show_references(ui, list, pane, events));
    }
    None
}
fn paint_paired(
    ui: &mut egui::Ui,
    layout: ContextLayout,
    paint: &ContextPaint<'_>,
    stack_ratio: f32,
    events: &mut Vec<ContextEvent>,
) -> Option<String> {
    let regions = match layout {
        ContextLayout::Vertical => [ContextRegion::Left, ContextRegion::Right],
        ContextLayout::Stacked => [ContextRegion::Upper, ContextRegion::Lower],
    };
    let gap = 12.0;
    let mut node_hover = None;
    if layout == ContextLayout::Vertical {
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
        (regions[0], upper, "context-upper"),
        (regions[1], lower, "context-lower"),
    ] {
        let Some(pane) = pane_in_region(layout, region) else {
            continue;
        };
        crate::ui::kit::column_ui(ui, rect, salt, |ui| {
            if let Some(id) = paint_pane(ui, pane, paint, events) {
                node_hover = Some(id);
            }
        });
    }
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .hline(divider.x_range(), divider.center().y, stroke);
    if let Some(pos) = crate::ui::kit::drag_handle(
        ui,
        STACK_DIVIDER_ID,
        divider,
        egui::CursorIcon::ResizeVertical,
    ) {
        events.push(ContextEvent::StackRatio(dragged_stack_ratio(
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
    state: ContextUiState,
    props: &ContextProps<'_>,
) -> ContextReport {
    super::widgets::style(ui);
    let mut report = ContextReport::default();
    let selected = super::with(ui.ctx(), |s| {
        if (state.open || state.windows.contains(Tool::Context))
            && let Some(tab) = props.repo.as_ref().and_then(|r| r.panes.requested.take())
        {
            s.chat_and_notes.tool_tabs.select(tab);
            if state.windows.contains(Tool::Context) {
                Tool::Context.focus(ui.ctx());
            }
        }
        s.chat_and_notes.tool_tabs.tool()
    });
    let event = dock::show(ui, state, selected, |ui, tool| {
        let mut actions = Vec::new();
        let tab = super::header(ui, state, Some(tool), &mut actions);
        if tool == Tool::Context
            || ((state.top.is_none() || state.expanded) && state.windows == dock::Windows::None)
        {
            report.tab = tab;
        }
        if tool == Tool::Context {
            let mut inspection = state;
            inspection.expanded &= !state.windows.contains(Tool::Context);
            report.node_hover = show_frame(ui, inspection, props, &mut report);
        } else if !matches!(tab, ToolTab::Chat(_)) && state.top.is_some() {
            return Some(ContextEvent::Hide);
        }
        actions.pop()
    });
    if let Some(event) = event {
        if matches!(
            event,
            ContextEvent::Expand(_)
                | ContextEvent::Show(_)
                | ContextEvent::Stack(_)
                | ContextEvent::DockBack(_)
        ) {
            super::with(ui.ctx(), |s| {
                let tool_tabs = &mut s.chat_and_notes.tool_tabs;
                let first = tool_tabs.chats.len();
                tool_tabs.dock_event(&event);
                if let Some(chat) = tool_tabs.chats.get_mut(first) {
                    chat.input.model = s.chat_and_notes.models.new_chat_model();
                }
                s.dirty = true;
            });
        }
        report.events.push(event);
    }
    if state.open
        && state.expanded
        && !state.windows.contains(Tool::Context)
        && report.tab == ToolTab::CallPaths
        && let Some(repo) = &props.repo
    {
        defer_map_jump(ui, repo.panes, &mut report.events);
    }
    report
}

#[derive(Clone)]
struct PendingCall {
    frame: u64,
    generation: u64,
    deadline: f64,
    event: ContextEvent,
}

// Leaving expanded Context moves the call row out from under the pointer.
// Pin immediately, but let a second press cancel navigation and zoom instead.
fn defer_map_jump(ui: &egui::Ui, panes: &ContextPanes, events: &mut Vec<ContextEvent>) {
    let key = ui.make_persistent_id("expanded-call-jump");
    let frame = ui.ctx().cumulative_frame_nr();
    let now = ui.input(|i| i.time);
    let pending = ui.data_mut(|d| d.remove_temp::<Option<PendingCall>>(key).flatten());
    let jump = if let [ContextEvent::CycleEdge { pane, .. }] = events.as_slice()
        && let Some(view) = call_path_in(panes, *pane)
    {
        PendingCall {
            frame,
            generation: view.generation,
            deadline: now + ui.ctx().options(|o| o.input_options.max_double_click_delay),
            event: events.remove(0),
        }
    } else if let Some(jump) = pending
        && let ContextEvent::CycleEdge { pane, .. } = &jump.event
        && call_path_in(panes, *pane).is_some_and(|v| v.generation == jump.generation)
        && frame <= jump.frame + 1
        && events.is_empty()
        && !ui.input(|i| i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape))
    {
        PendingCall { frame, ..jump }
    } else {
        return;
    };
    if now >= jump.deadline {
        events.push(jump.event);
    } else {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(jump.deadline - now));
        ui.data_mut(|d| d.insert_temp(key, Some(jump)));
    }
}

fn show_frame(
    ui: &mut egui::Ui,
    state: ContextUiState,
    props: &ContextProps<'_>,
    report: &mut ContextReport,
) -> Option<String> {
    let events = &mut report.events;
    ui.set_width(ui.available_width());
    ui.spacing_mut().button_padding = egui::vec2(8., 5.);
    ui.spacing_mut().item_spacing.y = 5.;
    let tab = report.tab;
    let Some(repo) = &props.repo else {
        ui.weak("Open a repository to see structure.");
        return None;
    };
    let panes = repo.panes;
    let paint = ContextPaint {
        processing_paths: repo.processing_paths,
        panes,
        tab,
        editor_symbol: props.editor_symbol,
    };
    let has = |pane| {
        if tab == ToolTab::CallPaths {
            call_path_in(panes, pane).is_some()
        } else {
            refs_in(panes, pane).is_some()
        }
    };
    match (has(ContextPane::Current), has(ContextPane::Before)) {
        (true, true) => paint_paired(
            ui,
            context_layout(if state.expanded {
                PanelExpansion::Expanded
            } else {
                PanelExpansion::Normal
            }),
            &paint,
            state.stack_ratio,
            events,
        ),
        (true, false) => paint_result(ui, ContextPane::Current, &paint, events),
        (false, true) => paint_pane(ui, ContextPane::Before, &paint, events),
        _ => {
            egui::ScrollArea::vertical()
                .id_salt("symbol-details")
                .show(ui, |ui| {
                    paint_index_status(ui, repo);
                    ui.weak(if tab == ToolTab::CallPaths {
                        "Choose Call path to here on a function."
                    } else {
                        "Choose References on a symbol."
                    })
                    .on_hover_text(
                        crate::ui::shortcut::CommandKey::current(ui.ctx()).hold_to_jump(),
                    );
                    let (file, lines) = repo.diff.unwrap_or(("", &[]));
                    for pane in [ContextPane::Current, ContextPane::Before] {
                        if let Some(cursor) = cursor_in(panes, pane) {
                            ui.separator();
                            show_cursor(ui, cursor, pane, file, lines, events);
                        }
                    }
                });
            None
        }
    }
}
fn paint_index_status(ui: &mut egui::Ui, repo: &ContextRepo<'_>) -> bool {
    let partial = |index: &SymbolIndex| index.truncated || index.files_skipped > 0;
    let message = if !repo.index_ready {
        if repo.indexing {
            "Indexing…"
        } else {
            "Index unavailable. Refresh the repository."
        }
    } else if repo.diff.is_some() && repo.before_index.is_none() {
        if repo.indexing {
            "Indexing the original revision…"
        } else {
            "Original revision index unavailable."
        }
    } else if partial(repo.index) || repo.before_index.is_some_and(partial) {
        "Some files were not indexed."
    } else {
        return false;
    };
    ui.label(message);
    true
}

#[cfg(test)]
mod tests {

    use super::ColorMode;
    use super::ContextLayout;
    use super::ContextPane;
    use super::ContextRegion;
    use super::PanelExpansion;
    use super::SymbolChange;
    use super::SymbolTone;
    use super::activate_context_link;
    use super::call_path_in;
    use super::classify_cursor;
    use super::classify_symbol;
    use super::context_layout;
    use super::context_pane_for_span;
    use super::pane_in_region;
    use super::place_call_path;
    use super::place_context_click;
    use super::symbol_tone;
    use super::tone_rgb;
    use crate::diff::DiffLayout;
    use crate::diff::LineKind;
    use crate::diff::parse_unified;
    use crate::ui::fixtures::cursor_named;
    use crate::ui::fixtures::cursor_symbol;
    use crate::ui::fixtures::symbol;

    #[test]
    fn current_click_fills_the_upper_pane_and_before_click_fills_the_lower() {
        let mut panes = super::ContextPanes::default();
        let right = context_pane_for_span(DiffLayout::Split, 1, Some(LineKind::Context)).unwrap();
        let left = context_pane_for_span(DiffLayout::Split, 0, Some(LineKind::Removed)).unwrap();
        place_context_click(&mut panes, right, cursor_named("right_fn"));
        place_context_click(&mut panes, left, cursor_named("left_fn"));

        let stacked = context_layout(PanelExpansion::Normal);
        assert_eq!(stacked, ContextLayout::Stacked);
        assert_eq!(
            pane_in_region(stacked, ContextRegion::Upper),
            Some(ContextPane::Current)
        );
        assert_eq!(
            pane_in_region(stacked, ContextRegion::Lower),
            Some(ContextPane::Before)
        );
        assert_eq!(panes.current.as_ref().unwrap().query, "right_fn");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let added = context_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Added)).unwrap();
        place_context_click(&mut panes, added, cursor_named("added_line"));
        assert_eq!(added, ContextPane::Current);
        assert_eq!(panes.current.as_ref().unwrap().query, "added_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let context =
            context_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Context)).unwrap();
        place_context_click(&mut panes, context, cursor_named("context_line"));
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let removed =
            context_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Removed)).unwrap();
        place_context_click(&mut panes, removed, cursor_named("deleted_line"));
        assert_eq!(removed, ContextPane::Before);
        assert_eq!(panes.before.as_ref().unwrap().query, "deleted_line");
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
    }

    #[test]
    fn expand_switches_to_a_vertical_before_current_layout() {
        let stacked = context_layout(PanelExpansion::Normal);
        assert_eq!(
            pane_in_region(stacked, ContextRegion::Upper),
            Some(ContextPane::Current)
        );
        assert_eq!(
            pane_in_region(stacked, ContextRegion::Lower),
            Some(ContextPane::Before)
        );
        assert!(pane_in_region(stacked, ContextRegion::Left).is_none());

        let expanded = context_layout(PanelExpansion::Expanded);
        assert_eq!(expanded, ContextLayout::Vertical);
        assert_eq!(
            pane_in_region(expanded, ContextRegion::Left),
            Some(ContextPane::Before)
        );
        assert_eq!(
            pane_in_region(expanded, ContextRegion::Right),
            Some(ContextPane::Current)
        );
        assert!(pane_in_region(expanded, ContextRegion::Upper).is_none());
        assert_ne!(
            pane_in_region(expanded, ContextRegion::Left),
            pane_in_region(expanded, ContextRegion::Right)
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
        let mut panes = super::ContextPanes {
            current: Some(cursor_named("current_fn")),
            before: Some(cursor_named("before_fn")),
            ..Default::default()
        };
        let parse = symbol("parse", "src/lib.rs", 40, 48);
        let selected = activate_context_link(
            &mut expanded,
            &mut panes,
            ContextPane::Current,
            cursor_symbol(parse),
        );
        assert!(!expanded);
        let layout = context_layout(PanelExpansion::Normal);
        assert_eq!(layout, ContextLayout::Stacked);
        assert_eq!(selected.name, "parse");
        assert_eq!(selected.path, "src/lib.rs");
        assert_eq!(selected.line, 40);
        assert_eq!(selected.pane, ContextPane::Current);
        assert_eq!(
            pane_in_region(layout, ContextRegion::Upper),
            Some(ContextPane::Current)
        );
        let current = panes.current.as_ref().unwrap();
        assert_eq!(current.best.as_ref().unwrap().name, "parse");
        assert_eq!(current.best.as_ref().unwrap().path, "src/lib.rs");
        assert_eq!(current.best.as_ref().unwrap().start_line, 40);
        assert_eq!(panes.before.as_ref().unwrap().query, "before_fn");

        expanded = true;
        let old = symbol("old_parse", "src/lib.rs", 10, 18);
        let selected = activate_context_link(
            &mut expanded,
            &mut panes,
            ContextPane::Before,
            cursor_symbol(old),
        );
        assert!(!expanded);
        assert_eq!(selected.name, "old_parse");
        assert_eq!(selected.line, 10);
        assert_eq!(
            pane_in_region(context_layout(PanelExpansion::Normal), ContextRegion::Lower),
            Some(ContextPane::Before)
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

    #[test]
    fn new_callers_wait_for_refresh() {
        let dir = crate::test_support::TempDir::with_files(
            "preview-callers",
            &[("lib.rs", "fn target() {}\n")],
        );
        let index = crate::symbols::index_repo(&dir);
        let target = index.symbol_at("lib.rs", 1, "target").unwrap();
        let view = super::CallPathView::retarget(&index, &target.address).unwrap();
        let mut panes = super::ContextPanes::default();
        place_call_path(&mut panes, ContextPane::Current, view);
        dir.write("lib.rs", "fn target() {}\nfn caller() { target(); }\n");
        let updated = std::sync::Arc::new(crate::symbols::index_repo(&dir));
        assert_eq!(
            updated.call_path_for(&target.address).chains[0][0].name,
            "caller"
        );
        let ctx = egui::Context::default();
        panes.refresh_async(&ctx, &updated);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while panes.refresh.is_some() {
            assert!(std::time::Instant::now() < deadline);
            panes.poll_refresh(&updated);
            std::thread::yield_now();
        }
        assert!(
            panes.current_path.as_ref().unwrap().path.chains.is_empty(),
            "a background update replaced the map before Refresh"
        );
    }

    #[test]
    fn expanded_map_stays_open_after_single_and_double_curve_clicks() {
        use super::{ContextEvent, ContextProps, ContextRepo, ContextUiState};
        use egui::{Event, PointerButton};
        let ctx = egui::Context::default();
        let mut panes = super::ContextPanes::default();
        place_call_path(
            &mut panes,
            super::ContextPane::Current,
            crate::ui::fixtures::shared_edge_view(),
        );
        let index = crate::symbols::SymbolIndex::default();
        let mut state = ContextUiState {
            expanded: true,
            ..Default::default()
        };
        let mut frame = |time, events| {
            let mut jumps = 0;
            let output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let report = super::show(
                        ui,
                        state,
                        &ContextProps {
                            repo: Some(ContextRepo {
                                panes: &panes,
                                index: &index,
                                index_ready: true,
                                before_index: None,
                                indexing: false,
                                processing_paths: false,
                                diff: None,
                            }),
                            editor_symbol: None,
                        },
                    );
                    for event in report.events {
                        if !state.on_event(&event)
                            && matches!(event, ContextEvent::CycleEdge { .. })
                        {
                            jumps += 1;
                        }
                    }
                },
            );
            let point = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Path(path) if !path.closed && path.points.len() > 3 => {
                        Some(&path.points)
                    }
                    _ => None,
                })
                .max_by_key(|points| points.len())
                .map(|points| points[points.len() / 2]);
            output.drop_without_applying_deltas();
            (point, jumps, state.expanded)
        };
        let pos = frame(0., vec![]).0.expect("caller curve");
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(0.1, vec![Event::PointerMoved(pos), button(pos, true)]);
        let (_, jumps, expanded) = frame(0.12, vec![button(pos, false)]);
        assert!(
            expanded && jumps == 0,
            "first click must leave the map in place for zoom"
        );
        frame(0.2, vec![button(pos, true)]);
        let (_, jumps, expanded) = frame(0.22, vec![button(pos, false)]);
        assert!(expanded && jumps == 0);
        let (point, jumps, expanded) = frame(0.55, vec![]);
        assert!(expanded && jumps == 0, "zoom must cancel the pending jump");
        let pos = point.expect("zoomed caller curve");
        frame(0.7, vec![Event::PointerMoved(pos), button(pos, true)]);
        frame(0.72, vec![button(pos, false)]);
        let (_, jumps, expanded) = frame(1.2, vec![]);
        assert!(
            expanded && jumps == 0,
            "a curve click must not queue a jump"
        );
    }

    #[test]
    fn short_call_path_pane_scrolls_to_map_controls() {
        let ctx = egui::Context::default();
        let view = path_for("target", "caller");
        let mut visible = false;
        for tick in 0..12 {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(30., 15.))];
            if tick == 2 {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -300.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 110.),
                    )),
                    events,
                    time: Some(f64::from(tick) * 0.05),
                    ..Default::default()
                },
                |ui| {
                    super::show_call_path(
                        ui,
                        &view,
                        crate::ui::kit::Toggle::Off,
                        super::ContextPane::Current,
                        None,
                        &mut Vec::new(),
                    );
                },
            );
            visible |= output.shapes.iter().any(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return false;
                };
                text.galley.text().contains("Click a curve")
                    && text.visual_bounding_rect().center().y < 110.
                    && shape
                        .clip_rect
                        .contains(text.visual_bounding_rect().center())
            });
            output.drop_without_applying_deltas();
        }
        assert!(visible, "cannot scroll to the route strip");
    }
    fn caller_name(view: &super::CallPathView) -> &str {
        view.path.chains[0][0].name.as_str()
    }

    #[test]
    fn call_path_from_each_side_keeps_its_own_graph() {
        let mut panes = super::ContextPanes::default();
        let before = context_pane_for_span(DiffLayout::Split, 0, Some(LineKind::Removed)).unwrap();
        let current = context_pane_for_span(DiffLayout::Split, 1, Some(LineKind::Context)).unwrap();
        place_call_path(&mut panes, before, path_for("resolve_role", "from_left"));
        place_call_path(&mut panes, current, path_for("resolve_role", "from_right"));

        let stacked = context_layout(PanelExpansion::Normal);
        let upper = pane_in_region(stacked, ContextRegion::Upper).unwrap();
        let lower = pane_in_region(stacked, ContextRegion::Lower).unwrap();
        let upper_path = call_path_in(&panes, upper).unwrap();
        let lower_path = call_path_in(&panes, lower).unwrap();
        assert_eq!(upper_path.path.target, "resolve_role");
        assert_eq!(lower_path.path.target, "resolve_role");
        assert_eq!(caller_name(upper_path), "from_right");
        assert_eq!(caller_name(lower_path), "from_left");
        assert_ne!(caller_name(upper_path), caller_name(lower_path));

        place_call_path(&mut panes, current, path_for("resolve_role", "later_right"));
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Current).unwrap()),
            "later_right"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Before).unwrap()),
            "from_left"
        );

        let mut panes = super::ContextPanes::default();
        let added = context_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Added)).unwrap();
        place_call_path(&mut panes, added, path_for("resolve_role", "from_added"));
        let removed =
            context_pane_for_span(DiffLayout::Unified, 0, Some(LineKind::Removed)).unwrap();
        place_call_path(
            &mut panes,
            removed,
            path_for("resolve_role", "from_deleted"),
        );
        assert_eq!(added, ContextPane::Current);
        assert_eq!(removed, ContextPane::Before);
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Current).unwrap()),
            "from_added"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Before).unwrap()),
            "from_deleted"
        );

        place_call_path(&mut panes, before, path_for("resolve_role", "later_left"));
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Before).unwrap()),
            "later_left"
        );
        assert_eq!(
            caller_name(call_path_in(&panes, ContextPane::Current).unwrap()),
            "from_added"
        );

        let expanded = context_layout(PanelExpansion::Expanded);
        let left = pane_in_region(expanded, ContextRegion::Left).unwrap();
        let right = pane_in_region(expanded, ContextRegion::Right).unwrap();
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
        let panes = super::ContextPanes::default();
        let mut area = egui::Rect::NOTHING;
        let output = ctx.run_ui(input, |ui| {
            area = ui.available_rect_before_wrap();
            let paint = super::ContextPaint {
                processing_paths: false,
                panes: &panes,
                tab: super::ToolTab::CallPaths,
                editor_symbol: None,
            };
            let mut events = Vec::new();
            let _ = super::paint_paired(ui, ContextLayout::Stacked, &paint, *ratio, &mut events);
            for event in &events {
                if let super::ContextEvent::StackRatio(next) = event {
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
            "the After index does not contain the deleted function"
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
}
