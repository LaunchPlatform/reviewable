//! Explain panel. Tree-sitter structure only.
//!
//! A diff review keeps two inspections. The current commit is the upper pane,
//! and the structure before the commit is the lower pane. Expand lays those
//! same inspections out left to right.

use super::Center;
use super::Cmd;
use super::CursorInfo;
use crate::diff::DiffLine;
use crate::diff::LineKind;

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
}

/// The symbol a link selected, after expanded mode has been left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExplainTarget {
    pub(super) pane: ExplainPane,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) line: u32,
}

struct SpanStats {
    context: u32,
    added: u32,
    removed_inside: u32,
}

pub(super) fn explain_layout(expanded: bool) -> ExplainLayout {
    if expanded {
        ExplainLayout::Vertical
    } else {
        ExplainLayout::Stacked
    }
}

/// Region that draws `pane` for this layout. The other axis is unused.
pub(super) fn pane_in_region(layout: ExplainLayout, region: ExplainRegion) -> Option<ExplainPane> {
    match (layout, region) {
        (ExplainLayout::Stacked, ExplainRegion::Upper) => Some(ExplainPane::Current),
        (ExplainLayout::Stacked, ExplainRegion::Lower) => Some(ExplainPane::Before),
        (ExplainLayout::Vertical, ExplainRegion::Left) => Some(ExplainPane::Before),
        (ExplainLayout::Vertical, ExplainRegion::Right) => Some(ExplainPane::Current),
        (ExplainLayout::Stacked, ExplainRegion::Left | ExplainRegion::Right)
        | (ExplainLayout::Vertical, ExplainRegion::Upper | ExplainRegion::Lower) => None,
    }
}

/// Pane a diff click should fill. `split` is the side-by-side code view.
/// `side` 0 is the left pane. A context line updates the current commit only.
pub(super) fn explain_pane_for_span(
    split: bool,
    side: u8,
    kind: Option<LineKind>,
) -> Option<ExplainPane> {
    if split {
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
            .map(|symbol| symbol.name.clone())
            .unwrap_or_else(|| info.query.clone()),
        path: info
            .best
            .as_ref()
            .map(|symbol| symbol.path.clone())
            .unwrap_or_else(|| info.from_file.clone()),
        line: info
            .best
            .as_ref()
            .map(|symbol| symbol.start_line)
            .unwrap_or(0),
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
pub(super) fn tone_rgb(tone: SymbolTone, dark: bool) -> Option<(u8, u8, u8)> {
    match tone {
        SymbolTone::Normal => None,
        SymbolTone::Green => Some(if dark { (126, 231, 135) } else { (15, 122, 55) }),
        SymbolTone::Red => Some(if dark { (255, 123, 114) } else { (207, 34, 46) }),
        SymbolTone::Amber => Some(if dark { (232, 146, 42) } else { (176, 96, 12) }),
    }
}

pub(super) fn symbol_tone_color(ui: &egui::Ui, tone: SymbolTone) -> Option<egui::Color32> {
    let (red, green, blue) = tone_rgb(tone, ui.visuals().dark_mode)?;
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
        if prev_ok && next_ok && last_word(&line[..start]).is_some_and(is_def_keyword) {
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
                continue;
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
    cmds: &mut Vec<Cmd>,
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
        ui.label(format!(
            "{}:{}-{}",
            best.path, best.start_line, best.end_line
        ));
        ui.label(format!(
            "signature lines {}-{}",
            best.start_line, best.signature_end_line
        ));
        if !best.signature.is_empty() {
            ui.monospace(&best.signature);
        }
        if let Some(enclosing) = &best.enclosing {
            ui.label(format!("enclosing: {enclosing}"));
        }
        if !best.address.is_empty() {
            ui.monospace(&best.address);
        }
        if ui.button("Open definition").clicked() {
            cmds.push(Cmd::OpenSymbol {
                path: best.path.clone(),
                line: best.start_line,
                name: best.name.clone(),
                address: best.address.clone(),
                pane,
            });
        }
    } else {
        ui.label(format!(
            "No definition named {} in the working tree index (looked up from {}).",
            cursor.query, cursor.from_file
        ));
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
                cmds.push(Cmd::OpenSymbol {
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
        ui.label(
            "Other definitions with this name. A jump follows the address in scope, and it does not guess when several remain.",
        );
        for alt in &cursor.alternatives {
            let label = format!(
                "{} {} ({}:{})",
                alt.kind, alt.name, alt.path, alt.start_line
            );
            if ui.button(label).clicked() {
                cmds.push(Cmd::OpenSymbol {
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
pub(super) fn explain_section_titles(has_call_path: bool) -> &'static [&'static str] {
    if has_call_path {
        &[]
    } else {
        &["Under cursor"]
    }
}

fn paint_pane(
    ui: &mut egui::Ui,
    pane: ExplainPane,
    panes: &ExplainPanes,
    file: &str,
    lines: &[DiffLine],
    cmds: &mut Vec<Cmd>,
) {
    ui.label(egui::RichText::new(pane_title(pane)).strong());
    egui::ScrollArea::vertical()
        .id_salt(("explain-pane", pane_title(pane)))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match cursor_in(panes, pane) {
                Some(cursor) => show_cursor(ui, cursor, pane, file, lines, cmds),
                None => {
                    ui.label(empty_pane(pane));
                }
            }
        });
}

fn paint_paired(
    ui: &mut egui::Ui,
    layout: ExplainLayout,
    panes: &ExplainPanes,
    file: &str,
    lines: &[DiffLine],
    cmds: &mut Vec<Cmd>,
) {
    let regions = match layout {
        ExplainLayout::Vertical => [ExplainRegion::Left, ExplainRegion::Right],
        ExplainLayout::Stacked => [ExplainRegion::Upper, ExplainRegion::Lower],
    };
    let gap = 12.0;
    if layout == ExplainLayout::Vertical {
        let height = ui.available_height().max(1.0);
        let width = ((ui.available_width() - gap) * 0.5).max(1.0);
        ui.horizontal(|ui| {
            for (index, region) in regions.iter().enumerate() {
                if index == 1 {
                    ui.separator();
                }
                let Some(pane) = pane_in_region(layout, *region) else {
                    continue;
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| paint_pane(ui, pane, panes, file, lines, cmds),
                );
            }
        });
        return;
    }
    let height = ui.available_height().max(1.0);
    let half = ((height - gap) * 0.5).max(1.0);
    for (index, region) in regions.iter().enumerate() {
        if index == 1 {
            ui.separator();
        }
        let Some(pane) = pane_in_region(layout, *region) else {
            continue;
        };
        let pane_height = if index == 0 {
            half
        } else {
            ui.available_height().max(1.0)
        };
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), pane_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| paint_pane(ui, pane, panes, file, lines, cmds),
        );
    }
}

impl super::ReviewApp {
    pub(super) fn explain(
        &mut self,
        ui: &mut egui::Ui,
        cmds: &mut Vec<Cmd>,
        editor_symbol: Option<&str>,
    ) -> Option<String> {
        let framed = egui::Frame::new()
            .inner_margin(egui::Margin::same(EXPLAIN_PAD))
            .show(ui, |ui| self.explain_frame(ui, cmds, editor_symbol));
        framed.inner
    }

    fn explain_frame(
        &mut self,
        ui: &mut egui::Ui,
        cmds: &mut Vec<Cmd>,
        editor_symbol: Option<&str>,
    ) -> Option<String> {
        ui.set_width(ui.available_width());
        let show_path = self
            .session
            .as_ref()
            .is_some_and(|session| session.call_path.is_some());
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Explain").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if super::app::icon_button(ui, "x", "Hide")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.explain_open = false;
                    self.explain_expanded = false;
                }
                if self.explain_expanded {
                    if super::app::icon_button(ui, "corners-in", "Restore the three columns")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.explain_expanded = false;
                    }
                } else if super::app::icon_button(
                    ui,
                    "corners-out",
                    "Show before and after side by side",
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
                {
                    self.explain_expanded = true;
                }
            });
        });
        ui.label("Local structure from Tree-sitter. Not an LLM.");
        let mut node_hover = None;
        let Some(session) = &self.session else {
            ui.label("Open a repository to see structure.");
            return None;
        };
        if show_path && let Some(path) = &session.call_path {
            node_hover =
                super::call_path::show_call_path(ui, path, &session.index, cmds, editor_symbol);
            match &session.explain.current {
                Some(cursor) => show_cursor_line(ui, cursor),
                None => {
                    ui.label(egui::RichText::new("Under cursor").small().weak());
                }
            }
            ui.separator();
        }
        let reviewing_diff = matches!(session.center, Center::Diff { .. });
        let (file, lines) = match &session.center {
            Center::Diff { path, parsed, .. } => (path.as_str(), parsed.lines.as_slice()),
            _ => ("", &[][..]),
        };
        if self.explain_expanded || reviewing_diff {
            if !show_path {
                paint_index_status(ui, session);
                ui.separator();
            }
            let layout = explain_layout(self.explain_expanded);
            paint_paired(ui, layout, &session.explain, file, lines, cmds);
            return node_hover;
        }
        egui::ScrollArea::vertical()
            .id_salt("explain-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !show_path {
                    paint_index_status(ui, session);
                    ui.separator();
                }
                for title in explain_section_titles(show_path) {
                    ui.label(egui::RichText::new(*title).strong());
                    if *title == "Under cursor" {
                        match &session.explain.current {
                            None => {
                                ui.label(
                                    "Hover an identifier. Hold Ctrl or Cmd to underline the symbol under the pointer, then click to jump.",
                                );
                            }
                            Some(cursor) if cursor.pending_index => {
                                ui.label("Indexing the working tree…");
                            }
                            Some(cursor) => {
                                show_cursor(ui, cursor, ExplainPane::Current, file, lines, cmds);
                            }
                        }
                    }
                }
            });
        node_hover
    }
}

fn paint_index_status(ui: &mut egui::Ui, session: &super::Session) {
    if session.index_ready {
        let mut status = format!(
            "Indexed {} files, {} symbols.",
            session.index.files_indexed,
            session.index.symbols.len()
        );
        if session.index.truncated {
            status.push_str(" Scan stopped early so a large tree stays responsive.");
        }
        if session.index.files_skipped > 0 {
            status.push_str(&format!(" Skipped {} files.", session.index.files_skipped));
        }
        ui.label(status);
    } else {
        ui.label("Indexing the working tree…");
    }
}

#[cfg(test)]
fn sample_symbol(name: &str, path: &str, start: u32, end: u32) -> crate::symbols::Symbol {
    use crate::symbols::Symbol;
    Symbol {
        name: name.to_owned(),
        kind: "function".to_owned(),
        path: path.to_owned(),
        start_line: start,
        end_line: end,
        signature_end_line: start,
        signature: format!("fn {name}()"),
        enclosing: None,
        body: String::new(),
        body_start: 0,
        address: format!("reviewable://commit/abc/{path}#sym/fn:{name}@b1"),
    }
}

#[cfg(test)]
fn cursor_named(query: &str) -> CursorInfo {
    CursorInfo {
        query: query.to_owned(),
        best: None,
        alternatives: Vec::new(),
        enclosing: None,
        from_file: "src/lib.rs".to_owned(),
        pending_index: false,
    }
}

#[cfg(test)]
fn cursor_symbol(symbol: crate::symbols::Symbol) -> CursorInfo {
    CursorInfo {
        query: symbol.name.clone(),
        from_file: symbol.path.clone(),
        best: Some(symbol),
        alternatives: Vec::new(),
        enclosing: None,
        pending_index: false,
    }
}

#[cfg(test)]
mod tests {
    use super::ExplainLayout;
    use super::ExplainPane;
    use super::ExplainRegion;
    use super::SymbolChange;
    use super::SymbolTone;
    use super::activate_explain_link;
    use super::classify_cursor;
    use super::classify_symbol;
    use super::cursor_named;
    use super::cursor_symbol;
    use super::explain_layout;
    use super::explain_pane_for_span;
    use super::pane_in_region;
    use super::place_explain_click;
    use super::sample_symbol;
    use super::symbol_tone;
    use super::tone_rgb;
    use crate::diff::LineKind;
    use crate::diff::parse_unified;

    #[test]
    fn explain_has_no_symbols_in_this_file_section() {
        for has_path in [false, true] {
            let titles = super::explain_section_titles(has_path);
            assert!(titles.iter().all(|title| *title != "Symbols in this file"));
        }
    }

    #[test]
    fn current_click_fills_the_upper_pane_and_before_click_fills_the_lower() {
        let mut panes = super::ExplainPanes::default();
        let right = explain_pane_for_span(true, 1, Some(LineKind::Context)).unwrap();
        let left = explain_pane_for_span(true, 0, Some(LineKind::Removed)).unwrap();
        place_explain_click(&mut panes, right, cursor_named("right_fn"));
        place_explain_click(&mut panes, left, cursor_named("left_fn"));

        let stacked = explain_layout(false);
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

        let added = explain_pane_for_span(false, 0, Some(LineKind::Added)).unwrap();
        place_explain_click(&mut panes, added, cursor_named("added_line"));
        assert_eq!(added, ExplainPane::Current);
        assert_eq!(panes.current.as_ref().unwrap().query, "added_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let context = explain_pane_for_span(false, 0, Some(LineKind::Context)).unwrap();
        place_explain_click(&mut panes, context, cursor_named("context_line"));
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
        assert_eq!(panes.before.as_ref().unwrap().query, "left_fn");

        let removed = explain_pane_for_span(false, 0, Some(LineKind::Removed)).unwrap();
        place_explain_click(&mut panes, removed, cursor_named("deleted_line"));
        assert_eq!(removed, ExplainPane::Before);
        assert_eq!(panes.before.as_ref().unwrap().query, "deleted_line");
        assert_eq!(panes.current.as_ref().unwrap().query, "context_line");
    }

    #[test]
    fn expand_switches_to_a_vertical_before_current_layout() {
        let stacked = explain_layout(false);
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Upper),
            Some(ExplainPane::Current)
        );
        assert_eq!(
            pane_in_region(stacked, ExplainRegion::Lower),
            Some(ExplainPane::Before)
        );
        assert!(pane_in_region(stacked, ExplainRegion::Left).is_none());

        let expanded = explain_layout(true);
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
        let stay = cursor_symbol(sample_symbol("stay", "src/lib.rs", 1, 3));
        assert_eq!(
            classify_cursor(&stay, "src/lib.rs", &removed.lines),
            SymbolChange::Unchanged
        );

        for dark in [true, false] {
            let (red, green, blue) = tone_rgb(SymbolTone::Amber, dark).unwrap();
            assert!(red > green && green > blue);
            assert!(red - green > 40);
            let (red, green, blue) = tone_rgb(SymbolTone::Green, dark).unwrap();
            assert!(green > red && green > blue);
            let (red, green, blue) = tone_rgb(SymbolTone::Red, dark).unwrap();
            assert!(red > green && red > blue);
        }
    }

    #[test]
    fn a_link_while_expanded_leaves_the_split_and_selects_that_target() {
        let mut expanded = true;
        let mut panes = super::ExplainPanes {
            current: Some(cursor_named("current_fn")),
            before: Some(cursor_named("before_fn")),
        };
        let parse = sample_symbol("parse", "src/lib.rs", 40, 48);
        let selected = activate_explain_link(
            &mut expanded,
            &mut panes,
            ExplainPane::Current,
            cursor_symbol(parse),
        );
        assert!(!expanded);
        assert_eq!(explain_layout(expanded), ExplainLayout::Stacked);
        assert_eq!(selected.name, "parse");
        assert_eq!(selected.path, "src/lib.rs");
        assert_eq!(selected.line, 40);
        assert_eq!(selected.pane, ExplainPane::Current);
        assert_eq!(
            pane_in_region(explain_layout(expanded), ExplainRegion::Upper),
            Some(ExplainPane::Current)
        );
        let current = panes.current.as_ref().unwrap();
        assert_eq!(current.best.as_ref().unwrap().name, "parse");
        assert_eq!(current.best.as_ref().unwrap().path, "src/lib.rs");
        assert_eq!(current.best.as_ref().unwrap().start_line, 40);
        assert_eq!(panes.before.as_ref().unwrap().query, "before_fn");

        expanded = true;
        let old = sample_symbol("old_parse", "src/lib.rs", 10, 18);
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
            pane_in_region(explain_layout(expanded), ExplainRegion::Lower),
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
}
