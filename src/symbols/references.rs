//! Every use of one symbol.
//!
//! A row is a name the index already tied to that symbol: a read, a write, a
//! call, a function passed by value, a type mention, or an import. The
//! definition itself is not a row. A binding, a field, or a const keeps the
//! read or write the grammar recorded. Two locals that share a spelling stay
//! apart because each use points at one symbol address. A field without a resolved owner, const, or
//! type use in another file is included only when the repository has one
//! symbol of that kind and name. Several stay unresolved rather than guessing.
//! A type mention stays with a type. It does not attach to a function that
//! shares the spelling. A pattern `Nav { field: local }` reads `field`. A
//! shorthand `Nav { field }` is one token, so it stays the local and is not
//! also a field write or a field read. `(local) = 1` writes `local`.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use crate::highlight::Highlighted;
use crate::highlight::TokenSpan;
use crate::highlight::highlight_indexed;

use reviewable_model::NONE;
use reviewable_model::model::PackedSite;
use reviewable_model::model::REF_CALL;
use reviewable_model::model::REF_IMPORT;
use reviewable_model::model::REF_READ;
use reviewable_model::model::REF_TYPE;
use reviewable_model::model::REF_VALUE;
use reviewable_model::model::REF_WRITE;

use super::NameRole;
use super::Symbol;
use super::SymbolIndex;
use super::modules::ResolvedCall;
use super::modules::SpanHit;
use super::modules::SpanTarget;
use super::packed::SpanIndex;
use super::packed::byte_for;
use super::packed::line_of_byte;
use super::packed::line_start;
use super::packed::span_hit;

/// Uses kept on one symbol. The rest are counted in [`ReferenceList::omitted`].
const REFERENCE_CAP: usize = 500;

/// How a use names the symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReferenceAccess {
    Read,
    Write,
    Call,
    Value,
    Type,
    Import,
}

impl ReferenceAccess {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Call => "call",
            Self::Value => "value",
            Self::Type => "type",
            Self::Import => "import",
        }
    }

    fn from_kind(kind: u8) -> Self {
        match kind {
            REF_WRITE => Self::Write,
            REF_CALL => Self::Call,
            REF_VALUE => Self::Value,
            REF_TYPE => Self::Type,
            REF_IMPORT => Self::Import,
            _ => Self::Read,
        }
    }
}

/// One use, in char columns on a 1-based line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReferenceSite {
    /// Whether the use is inside a recognized test function.
    pub(crate) test: bool,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) access: ReferenceAccess,
    /// Function that contains the use. Empty at file scope.
    pub(crate) enclosing: String,
    pub(crate) preview: String,
    /// Character column of this use within the trimmed, possibly elided preview.
    pub(crate) preview_start: usize,
    /// Syntax colors for [`Self::preview`], byte offsets into that string.
    /// Empty when the file has no highlight query.
    pub(crate) colors: Vec<TokenSpan>,
}

/// One use stored on the index. Colors are computed with the index.
#[derive(Clone, Debug)]
pub(super) struct StoredRef {
    file_id: u32,
    site_id: u32,
    macro_call: bool,
    colors: Vec<TokenSpan>,
}

/// A type position must never fall through to a value lookup, even if unresolved.
#[derive(Clone, Copy, Debug)]
pub(super) struct TypeSite {
    pub(super) constrained: bool,
    pub(super) overloaded: bool,
    pub(super) start: u32,
    end: u32,
    pub(super) target: Option<usize>,
}

/// The symbol and the uses that point at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReferenceList {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) address: String,
    /// Union of the first page for each visibility, in source order.
    pub(crate) sites: Vec<ReferenceSite>,
    /// Uses past [`REFERENCE_CAP`], after sorting by path and line.
    pub(crate) omitted: usize,
    pub(crate) production_omitted: usize,
}

impl ReferenceList {
    pub(crate) fn visible_sites(
        &self,
        visibility: super::TestVisibility,
    ) -> impl Iterator<Item = (usize, &ReferenceSite)> + Clone {
        self.sites
            .iter()
            .enumerate()
            .filter(move |(_, site)| {
                visibility == super::TestVisibility::IncludeTests || !site.test
            })
            .take(REFERENCE_CAP)
    }

    pub(crate) fn omitted_for(&self, visibility: super::TestVisibility) -> usize {
        match visibility {
            super::TestVisibility::IncludeTests => self.omitted,
            super::TestVisibility::ProductionOnly => self.production_omitted,
        }
    }

    /// A binding, field, or const. The list labels each use read or write.
    pub(crate) fn tracks_access(&self) -> bool {
        matches!(self.kind.as_str(), "binding" | "field" | "const")
    }
}

/// What a click on a name can list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReferenceLookup {
    Ready(ReferenceList),
    /// More than one symbol could be this name.
    Ambiguous,
    /// A string, a comment, or a name the index does not know.
    Missing,
}

#[derive(Clone, Copy)]
enum Pick {
    One(usize),
    Ambiguous,
    Missing,
}

/// Reuse Rust trees before releasing them. Semantic updates keep the same
/// source colors and only rebuild the reference targets.
pub(super) fn highlights(
    files: &[std::sync::Arc<super::IndexedSource>],
    trees: Vec<(&str, &str, tree_sitter::Tree)>,
    cancel: &AtomicBool,
) -> HashMap<String, Highlighted> {
    let mut prepared = std::collections::HashSet::new();
    for file in files {
        if cancel.load(Ordering::Relaxed) {
            return HashMap::new();
        }
        if prepared.insert(&file.grammar) {
            crate::highlight::prepare_queries(&file.path);
        }
    }
    let mut rust: HashMap<_, _> = trees
        .into_iter()
        .map(|(path, _, tree)| (path, tree))
        .collect();
    let inputs = files
        .iter()
        .map(|file| (file, rust.remove(file.path.as_str())));
    crate::parallel::map(
        inputs,
        cancel,
        |(): &mut (), (file, tree)| {
            let painted = highlight_indexed(&file.path, &file.source, tree.as_ref(), &mut || {
                !cancel.load(Ordering::Relaxed)
            })
            .unwrap_or(Highlighted {
                lines: Vec::new(),
                source_lines: None,
            });
            (file.path.clone(), painted)
        },
        |_| {},
    )
    .unwrap_or_default()
    .into_iter()
    .collect()
}

impl SymbolIndex {
    pub(super) fn rebuild_references(&mut self, cancel: &AtomicBool) {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let mut type_sites = vec![Vec::new(); self.files.len()];
        let refs = {
            let locators = locator_index(&self.symbols);
            let fields = sole_names(&self.symbols, Symbol::is_field);
            let consts = sole_names(&self.symbols, is_const_symbol);
            let types = sole_names(&self.symbols, is_type_symbol);
            let named = sole_names(&self.symbols, |symbol| {
                symbol.kind != "binding" && symbol.kind != "field"
            });
            let calls = call_targets(self, &locators);
            let mut semantic = spans_by_file(self.semantic_spans());
            let maps = TargetMaps {
                fields: &fields,
                consts: &consts,
                types: &types,
                named: &named,
                calls: &calls,
                module_targets: self.module_targets(),
            };
            let mut refs = vec![Vec::new(); self.symbols.len()];
            for (file_index, file) in self.files.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(file_id) = u32::try_from(file_index) else {
                    continue;
                };
                let spans = semantic.remove(file.path.as_str()).map(|hits| {
                    SpanIndex::new(hits.into_iter().map(|hit| (hit.start, hit.end, hit.target)))
                });
                let painted = self.highlights.get(file.path.as_str());
                for (site_index, site) in file.model.sites.iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let target =
                        site_target(self, file_id, &file.path, site, spans.as_ref(), &maps);
                    if site.ref_kind == REF_TYPE || site.constrained() {
                        type_sites[file_index].push(TypeSite {
                            constrained: site.constrained(),
                            overloaded: site.overloaded(),
                            start: site.start,
                            end: site.end,
                            target,
                        });
                    }
                    let Some(target) = target else {
                        continue;
                    };
                    let Some(bucket) = refs.get_mut(target) else {
                        continue;
                    };
                    let Ok(site_id) = u32::try_from(site_index) else {
                        continue;
                    };
                    bucket.push(StoredRef {
                        file_id,
                        site_id,
                        macro_call: site.ref_kind == REF_READ
                            && calls.get(&(file.path.as_str(), site.start)) == Some(&target),
                        colors: site_colors(file, painted, site),
                    });
                }
                type_sites[file_index].sort_unstable_by_key(|site| site.start);
            }
            refs
        };
        self.type_sites = type_sites.into();
        self.ref_sites = refs.into();
    }

    pub(super) fn type_site_at(
        &self,
        file_index: usize,
        byte: u32,
        name: &str,
    ) -> Option<TypeSite> {
        let sites = self.type_sites.get(file_index)?;
        let at = sites.partition_point(|site| site.start <= byte);
        let site = *sites.get(at.checked_sub(1)?)?;
        let range = crate::idx(site.start)..crate::idx(site.end);
        (byte < site.end && self.files[file_index].source.get(range) == Some(name)).then_some(site)
    }

    /// The hover toolbar can list references for this name.
    pub(crate) fn offers_references(
        &self,
        name: &str,
        path: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> bool {
        matches!(
            self.pick_symbol(name, path, line, column, role),
            Pick::One(_)
        )
    }

    /// Uses of the name at this column. `column` is the byte offset on `line`.
    pub(crate) fn references_at(
        &self,
        name: &str,
        path: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> ReferenceLookup {
        match self.pick_symbol(name, path, line, column, role) {
            Pick::One(index) => ReferenceLookup::Ready(self.list_for(index)),
            Pick::Ambiguous => ReferenceLookup::Ambiguous,
            Pick::Missing => ReferenceLookup::Missing,
        }
    }

    /// Uses of the symbol at `address`. `None` when that address is not indexed.
    pub(crate) fn references_for_address(&self, address: &str) -> Option<ReferenceList> {
        let index = self.symbol_index_by_address(address)?;
        Some(self.list_for(index))
    }

    fn reference_records(&self, symbol_index: usize) -> &[StoredRef] {
        self.ref_sites.get(symbol_index).map_or(&[], Vec::as_slice)
    }

    /// The same resolved sites as References, before preview generation and truncation.
    /// Rebuild appends in file order, so painting need only visit the open file.
    pub(super) fn reference_site_ids(
        &self,
        symbol_index: usize,
        file_index: usize,
    ) -> impl Iterator<Item = usize> {
        let records = self.reference_records(symbol_index);
        let first = records.partition_point(|record| crate::idx(record.file_id) < file_index);
        records[first..]
            .iter()
            .take_while(move |record| crate::idx(record.file_id) == file_index)
            .map(|record| crate::idx(record.site_id))
    }

    fn list_for(&self, symbol_index: usize) -> ReferenceList {
        let symbol = &self.symbols[symbol_index];
        let mut sites = Vec::new();
        for record in self.reference_records(symbol_index) {
            if let Some(site) = self.site_row(record, symbol) {
                sites.push(site);
            }
        }
        sites.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then(left.line.cmp(&right.line))
                .then(left.start.cmp(&right.start))
                .then(left.access.label().cmp(right.access.label()))
        });
        sites.dedup();
        let omitted = sites.len().saturating_sub(REFERENCE_CAP);
        // A run of tests at the start must not displace production uses.
        let mut production = 0;
        let mut total = 0;
        sites.retain(|site| {
            total += 1;
            production += usize::from(!site.test);
            total <= REFERENCE_CAP || (!site.test && production <= REFERENCE_CAP)
        });
        ReferenceList {
            name: symbol.name.clone(),
            kind: symbol.kind.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            address: symbol.address.clone(),
            sites,
            omitted,
            production_omitted: production.saturating_sub(REFERENCE_CAP),
        }
    }

    fn site_row(&self, record: &StoredRef, target: &Symbol) -> Option<ReferenceSite> {
        let file_index = crate::idx(record.file_id);
        let file = self.files.get(file_index)?;
        let site = file.model.sites.get(crate::idx(record.site_id))?;
        let line = line_of_byte(&file.model, site.start);
        let line_at = line_start(&file.model, line);
        let source_line = self.line_text(&file.path, line).unwrap_or("");
        let rel_start = site.start.saturating_sub(line_at);
        let rel_end = site.end.saturating_sub(line_at);
        let (start, end) = char_columns(source_line, rel_start, rel_end);
        let body = preview_body(source_line, site, crate::idx(line_at));
        let snippet = &source_line[body.range.clone()];
        let at = floor_boundary(source_line, rel_start)
            .min(body.range.end)
            .saturating_sub(body.range.start);
        Some(ReferenceSite {
            test: self
                .symbol_position(record.file_id, site.origin)
                .is_some_and(|id| self.name_byte_is_test(id)),
            path: file.path.clone(),
            line,
            start,
            end,
            access: if record.macro_call {
                ReferenceAccess::Call
            } else if site.ref_kind == REF_READ && target.kind == "enum" && file.grammar == "rust" {
                ReferenceAccess::Type
            } else if site.ref_kind == REF_VALUE && !target.is_function() {
                // A qualified argument such as Some(Event::Retry) can turn
                // out to be a unit variant once the module tree is known.
                ReferenceAccess::Read
            } else {
                ReferenceAccess::from_kind(site.ref_kind)
            },
            enclosing: self.enclosing_name(file_index, site.origin),
            preview_start: body.prefix.chars().count() + snippet[..at].chars().count(),
            preview: format!("{}{snippet}{}", body.prefix, body.suffix),
            colors: record.colors.clone(),
        })
    }

    fn enclosing_name(&self, file_index: usize, origin: u32) -> String {
        if origin == NONE {
            return String::new();
        }
        let Some(symbol) = self.symbol_in(file_index, origin) else {
            return String::new();
        };
        if symbol.is_function() {
            return symbol.name.clone();
        }
        symbol.enclosing.clone().unwrap_or_default()
    }

    fn pick_symbol(
        &self,
        name: &str,
        path: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Pick {
        if super::modules::is_path_keyword(name) {
            return Pick::Missing;
        }
        if let Some(line) = line
            && let Some(pick) = self.pick_at(name, path, line, column, role)
        {
            return pick;
        }
        self.pick_named(name, path, line, column, role)
    }

    /// `Some` when this byte decides the symbol. `None` to try the name alone.
    fn pick_at(
        &self,
        name: &str,
        path: &str,
        line: u32,
        column: Option<u32>,
        role: NameRole,
    ) -> Option<Pick> {
        let file_index = self.file_at.get(path).copied()?;
        let file = self.files.get(file_index)?;
        let byte_col = column.unwrap_or_else(|| {
            let byte = byte_for(&file.model, Some(line), None);
            byte.saturating_sub(line_start(&file.model, line))
        });
        let absolute = byte_for(&file.model, Some(line), Some(byte_col));
        if column.is_some() && !super::packed::identifier_at(&file.model, absolute) {
            return Some(
                self.doc_binding(file_index, absolute, name)
                    .map_or(Pick::Missing, Pick::One),
            );
        }
        if let Some(site) = self.type_site_at(file_index, absolute, name) {
            if site.constrained {
                return Some(site.target.map_or(Pick::Missing, Pick::One));
            }
            return Some(
                site.target
                    .map_or_else(|| self.sole_symbol(name, is_type_symbol), Pick::One),
            );
        }
        if let Some(index) = self.hovered_symbol(path, line, byte_col, name) {
            return Some(Pick::One(index));
        }
        if role == NameRole::Field || span_hit(&file.model.field_spans, absolute) {
            return Some(self.sole_symbol(name, Symbol::is_field));
        }
        match self.resolve_at_column(name, path, Some(line), Some(byte_col), role) {
            Some(resolved) if resolved.unique => self
                .symbol_index_by_address(&resolved.best.address)
                .map(Pick::One)
                .or(Some(Pick::Missing)),
            Some(_) => Some(Pick::Ambiguous),
            None => None,
        }
    }

    fn pick_named(
        &self,
        name: &str,
        path: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Pick {
        if role == NameRole::Field {
            return self.sole_symbol(name, Symbol::is_field);
        }
        match self.resolve_at_column(name, path, line, column, role) {
            Some(resolved) if resolved.unique => self
                .symbol_index_by_address(&resolved.best.address)
                .map_or(Pick::Missing, Pick::One),
            Some(_) => Pick::Ambiguous,
            None => Pick::Missing,
        }
    }

    fn sole_symbol(&self, name: &str, pred: impl Fn(&Symbol) -> bool) -> Pick {
        let Some(hits) = self.by_name.get(name) else {
            return Pick::Missing;
        };
        let mut found = None;
        for index in hits {
            if !self.symbols.get(*index).is_some_and(&pred) {
                continue;
            }
            if found.is_some() {
                return Pick::Ambiguous;
            }
            found = Some(*index);
        }
        found.map_or(Pick::Missing, Pick::One)
    }
}

struct TargetMaps<'a> {
    module_targets: HashMap<(&'a str, u32), usize>,
    fields: &'a HashMap<&'a str, usize>,
    consts: &'a HashMap<&'a str, usize>,
    types: &'a HashMap<&'a str, usize>,
    named: &'a HashMap<&'a str, usize>,
    calls: &'a HashMap<(&'a str, u32), usize>,
}

fn site_target(
    index: &SymbolIndex,
    file_id: u32,
    path: &str,
    site: &PackedSite,
    spans: Option<&SpanIndex<SpanTarget>>,
    maps: &TargetMaps<'_>,
) -> Option<usize> {
    if let Some(spans) = spans {
        match spans.tightest(site.start) {
            Some(SpanTarget::Indexed(target)) => return Some(target),
            Some(SpanTarget::Module(_)) => return None,
            None => {}
        }
    }
    if let Some(target) = maps.module_targets.get(&(path, site.start)) {
        return Some(*target);
    }
    if site.constrained() {
        return index.symbol_position(file_id, site.target);
    }
    if matches!(site.ref_kind, REF_CALL | REF_VALUE) {
        return maps.calls.get(&(path, site.start)).copied();
    }
    if site.target != NONE {
        let position = index.symbol_position(file_id, site.target);
        let kept = site.ref_kind != REF_TYPE
            || position.is_some_and(|at| index.symbols.get(at).is_some_and(is_type_symbol));
        if kept {
            return position;
        }
    }
    let name = index
        .files
        .get(crate::idx(file_id))?
        .model
        .strings
        .get(crate::idx(site.name))?;
    let file = index.files.get(crate::idx(file_id))?;
    if matches!(site.ref_kind, REF_READ | REF_WRITE) {
        if span_hit(&file.model.field_spans, site.start) {
            return maps.fields.get(name.as_str()).copied();
        }
        return maps.consts.get(name.as_str()).copied();
    }
    if site.ref_kind == REF_TYPE {
        return maps.types.get(name.as_str()).copied();
    }
    if site.ref_kind == REF_IMPORT {
        return maps.named.get(name.as_str()).copied();
    }
    None
}

fn is_const_symbol(symbol: &Symbol) -> bool {
    symbol.kind == "const"
}

pub(super) fn is_type_symbol(symbol: &Symbol) -> bool {
    matches!(
        symbol.kind.as_str(),
        "struct" | "enum" | "union" | "trait" | "type" | "class" | "interface" | "iface"
    )
}

fn spans_by_file(spans: &[SpanHit]) -> HashMap<&str, Vec<&SpanHit>> {
    let mut by_file: HashMap<&str, Vec<&SpanHit>> = HashMap::new();
    for span in spans {
        by_file.entry(span.file.as_str()).or_default().push(span);
    }
    by_file
}

fn locator_index(symbols: &[Symbol]) -> HashMap<(&str, &str), usize> {
    let mut map = HashMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        let Some((_, fragment)) = symbol.address.rsplit_once('#') else {
            continue;
        };
        map.entry((symbol.path.as_str(), fragment)).or_insert(index);
    }
    map
}

fn sole_names(symbols: &[Symbol], pred: impl Fn(&Symbol) -> bool) -> HashMap<&str, usize> {
    let mut grouped: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if pred(symbol) {
            grouped.entry(symbol.name.as_str()).or_default().push(index);
        }
    }
    grouped
        .into_iter()
        .filter_map(|(name, ids)| (ids.len() == 1).then_some((name, ids[0])))
        .collect()
}

fn call_targets<'a>(
    index: &'a SymbolIndex,
    locators: &HashMap<(&str, &str), usize>,
) -> HashMap<(&'a str, u32), usize> {
    let mut calls = HashMap::new();
    for call in &index.tree.calls {
        let Some(path) = index.tree.paths.get(crate::idx(call.path_index)) else {
            continue;
        };
        let Some(target) = call_symbol(locators, &call.target) else {
            continue;
        };
        calls.insert((path.as_str(), call.start), target);
    }
    for call in index.syntax_calls() {
        insert_call(&mut calls, call);
    }
    for call in index.semantic_calls() {
        insert_call(&mut calls, call);
    }
    calls
}

fn insert_call<'a>(calls: &mut HashMap<(&'a str, u32), usize>, call: &'a ResolvedCall) {
    calls.insert((call.path.as_str(), call.start), call.target_index);
}

fn call_symbol(locators: &HashMap<(&str, &str), usize>, target: &str) -> Option<usize> {
    let (path, fragment) = target.rsplit_once('#')?;
    locators.get(&(path, fragment)).copied()
}

fn char_columns(line: &str, start: u32, end: u32) -> (usize, usize) {
    let start = floor_boundary(line, start);
    let end = floor_boundary(line, end).max(start);
    let start_chars = line[..start].chars().count();
    let end_chars = line[..end].chars().count();
    (start_chars, end_chars)
}

fn floor_boundary(line: &str, byte: u32) -> usize {
    let mut at = usize::try_from(byte).unwrap_or(0).min(line.len());
    while at > 0 && !line.is_char_boundary(at) {
        at -= 1;
    }
    at
}

struct PreviewBody {
    /// Original byte interval represented by the preview, excluding ellipses.
    range: std::ops::Range<usize>,
    prefix: &'static str,
    suffix: &'static str,
}

/// Use the same source window for syntax spans at index time and text at display time.
/// Limit surrounding context, never the referenced identifier itself.
fn preview_body(line: &str, site: &PackedSite, line_at: usize) -> PreviewBody {
    const CONTEXT: usize = 60;
    let trimmed = line.trim();
    let indent = line.len() - line.trim_start().len();
    let mut lead = 0;
    let mut end = trimmed.len();
    if trimmed.chars().nth(2 * CONTEXT).is_some() {
        let offset =
            |byte| trimmed.floor_char_boundary(crate::idx(byte).saturating_sub(line_at + indent));
        let start = offset(site.start);
        let stop = offset(site.end).max(start);
        lead = trimmed[..start]
            .char_indices()
            .rev()
            .nth(CONTEXT - 1)
            .map_or(0, |(i, _)| i);
        if let Some((len, _)) = trimmed[stop..].char_indices().nth(CONTEXT) {
            end = stop + len;
        }
    }
    PreviewBody {
        range: indent + lead..indent + end,
        prefix: if lead > 0 { "…" } else { "" },
        suffix: if end < trimmed.len() { "…" } else { "" },
    }
}

/// Highlight spans for the preview, in preview bytes.
fn site_colors(
    file: &super::index_files::IndexedSource,
    painted: Option<&Highlighted>,
    site: &PackedSite,
) -> Vec<TokenSpan> {
    let Some(painted) = painted else {
        return Vec::new();
    };
    let line = line_of_byte(&file.model, site.start);
    let line_at = usize::try_from(line_start(&file.model, line)).unwrap_or(0);
    let mut line_end =
        usize::try_from(super::packed::line_limit(&file.model, line)).unwrap_or(file.source.len());
    line_end = line_end.min(file.source.len());
    if line_at > line_end || !file.source.is_char_boundary(line_at) {
        return Vec::new();
    }
    while line_end > line_at && !file.source.is_char_boundary(line_end) {
        line_end -= 1;
    }
    let source_line = file.source[line_at..line_end].trim_end_matches(['\r', '\n']);
    let body = preview_body(source_line, site, line_at);
    let Some(tokens) = usize::try_from(line.saturating_sub(1))
        .ok()
        .and_then(|index| painted.lines.get(index))
    else {
        return Vec::new();
    };
    let mut colors = Vec::new();
    for token in tokens {
        let start = crate::idx(token.start);
        let end = crate::idx(token.end);
        let start = start.max(body.range.start);
        let end = end.min(body.range.end);
        if end <= start {
            continue;
        }
        let start = start - body.range.start + body.prefix.len();
        let end = end - body.range.start + body.prefix.len();
        let Ok(start) = u32::try_from(start) else {
            continue;
        };
        let Ok(end) = u32::try_from(end) else {
            continue;
        };
        colors.push(TokenSpan {
            start,
            end,
            kind: token.kind,
        });
    }
    colors
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::ReferenceAccess;
    use super::ReferenceLookup;
    use crate::symbols::NameRole;
    use crate::symbols::index_repo;
    use crate::test_support::TempDir;

    fn accesses(lookup: ReferenceLookup) -> Vec<ReferenceAccess> {
        match lookup {
            ReferenceLookup::Ready(list) => {
                list.sites.into_iter().map(|site| site.access).collect()
            }
            ReferenceLookup::Ambiguous => panic!("ambiguous"),
            ReferenceLookup::Missing => panic!("missing"),
        }
    }

    fn at(
        index: &crate::symbols::SymbolIndex,
        path: &str,
        needle: &str,
        role: NameRole,
    ) -> ReferenceLookup {
        let symbol = index
            .symbols
            .iter()
            .find(|symbol| symbol.path == path && symbol.name == needle)
            .unwrap_or_else(|| panic!("missing {needle} in {path}"));
        let text = index
            .line_text(&symbol.path, symbol.start_line)
            .unwrap_or_else(|| panic!("missing line for {needle}"));
        let column = u32::try_from(text.find(needle).unwrap_or_else(|| panic!("name {needle}")))
            .unwrap_or(0);
        index.references_at(
            needle,
            &symbol.path,
            Some(symbol.start_line),
            Some(column),
            role,
        )
    }

    #[test]
    fn long_reference_names_take_priority_over_context() {
        let temp = TempDir::new("refs-long-name");
        let name = "long_name_".repeat(7);
        let source = format!(
            "fn {name}() {{}}\nfn caller() {{ /* {} */ {name}(); }}",
            "x".repeat(80)
        );
        fs::write(temp.join("lib.rs"), source).unwrap();
        let index = index_repo(&temp);
        let ReferenceLookup::Ready(list) = at(&index, "lib.rs", &name, NameRole::Value) else {
            panic!("missing function");
        };
        let site = &list.sites[0];
        assert!(site.preview.contains(&name), "{}", site.preview);
        assert!(
            site.colors.iter().any(|span| {
                site.preview
                    .get(crate::idx(span.start)..crate::idx(span.end))
                    == Some(name.as_str())
            }),
            "the complete name should retain its syntax color"
        );
    }

    #[test]
    fn locals_keep_their_own_reads_and_writes() {
        let temp = TempDir::new("refs-local");
        fs::write(
            temp.join("lib.rs"),
            "\
fn locals() -> i32 {
    let mut local = 1;
    let shown = local;
    local = 2;
    local += 3;
    let local = 9;
    let inner = local;
    shown + inner
}
",
        )
        .unwrap();
        let index = index_repo(&temp);
        let locals: Vec<_> = index
            .symbols
            .iter()
            .filter(|symbol| symbol.name == "local" && symbol.kind == "binding")
            .collect();
        assert_eq!(locals.len(), 2, "{locals:?}");
        let outer = at(&index, "lib.rs", "local", NameRole::Value);
        let ReferenceLookup::Ready(outer) = outer else {
            panic!("outer local {outer:?}");
        };
        assert!(outer.tracks_access());
        assert_eq!(
            outer
                .sites
                .iter()
                .map(|site| site.access)
                .collect::<Vec<_>>(),
            vec![
                ReferenceAccess::Read,
                ReferenceAccess::Write,
                ReferenceAccess::Write,
            ]
        );
        let inner = index
            .symbols
            .iter()
            .filter(|symbol| symbol.name == "local")
            .max_by_key(|symbol| symbol.start_line)
            .expect("inner");
        let text = index.line_text(&inner.path, inner.start_line).unwrap();
        let column = u32::try_from(text.find("local").unwrap()).unwrap();
        let inner_uses = index.references_at(
            "local",
            &inner.path,
            Some(inner.start_line),
            Some(column),
            NameRole::Value,
        );
        assert_eq!(
            accesses(inner_uses),
            vec![ReferenceAccess::Read],
            "the inner binding is only read"
        );
    }

    #[test]
    fn a_field_lists_reads_writes_and_a_unique_use_in_another_file() {
        let temp = TempDir::new("refs-field");
        fs::write(
            temp.join("lib.rs"),
            "\
struct Nav { deferred_nav: u8 }
fn read_field(nav: &Nav) -> u8 { nav.deferred_nav }
fn write_field(nav: &mut Nav) {
    nav.deferred_nav = 1;
    nav.deferred_nav += 2;
}
fn build() -> Nav { Nav { deferred_nav: 3 } }
fn destructure(nav: Nav) -> u8 {
    let Nav { deferred_nav: pulled } = nav;
    pulled
}
",
        )
        .unwrap();
        fs::write(
            temp.join("other.rs"),
            "fn peek(nav: &crate::Nav) -> u8 { nav.deferred_nav }\n",
        )
        .unwrap();
        let index = index_repo(&temp);
        let list = at(&index, "lib.rs", "deferred_nav", NameRole::Field);
        let ReferenceLookup::Ready(list) = list else {
            panic!("{list:?}");
        };
        assert!(list.tracks_access());
        assert_eq!(list.kind, "field");
        let mut kinds: Vec<_> = list.sites.iter().map(|site| site.access).collect();
        kinds.sort_by_key(|access| access.label());
        assert_eq!(
            kinds,
            vec![
                ReferenceAccess::Read,
                ReferenceAccess::Read,
                ReferenceAccess::Read,
                ReferenceAccess::Write,
                ReferenceAccess::Write,
                ReferenceAccess::Write,
            ],
            "{:?}",
            list.sites
        );
        assert!(
            list.sites
                .iter()
                .any(|site| site.path == "other.rs" && site.access == ReferenceAccess::Read),
            "the other file's only field of this name is included, {:?}",
            list.sites
        );
        assert!(
            list.sites.iter().any(|site| {
                site.access == ReferenceAccess::Write
                    && site.colors.iter().any(|color| {
                        matches!(
                            color.kind,
                            crate::highlight::TokenKind::Punct
                                | crate::highlight::TokenKind::Number
                        )
                    })
            }),
            "a write keeps the line's syntax color, {:?}",
            list.sites
        );
        let peek = index.line_text("other.rs", 1).unwrap();
        let column = u32::try_from(peek.find("deferred_nav").unwrap()).unwrap();
        assert!(index.offers_references(
            "deferred_nav",
            "other.rs",
            Some(1),
            Some(column),
            NameRole::Field,
        ));
    }

    #[test]
    fn self_field_navigation_uses_the_impl_owner_across_files() {
        let temp = TempDir::new("refs-self-field");
        temp.write(
            "src/lib.rs",
            "mod commands;\nstruct View { nav_line_pulse: bool }\nstruct ReviewApp { nav_line_pulse: bool }\n",
        );
        let path = "src/commands.rs";
        temp.write(
            path,
            r"impl crate::ReviewApp {
    fn jump(&mut self) {
        self.nav_line_pulse = true;
    }
    fn active(&self) -> bool {
        let read = || self.nav_line_pulse;
        read()
    }
}
impl crate::View {
    fn active(&self) -> bool { self.nav_line_pulse }
}
",
        );
        let index = index_repo(&temp);
        let name = "nav_line_pulse";
        let byte_col = 13;
        let jump = index.resolve_at_byte(name, path, 3, byte_col).unwrap();
        assert!(jump.unique);
        assert_eq!(
            (jump.best.path.as_str(), jump.best.start_line),
            ("src/lib.rs", 3)
        );
        assert!(index.offers_references(name, path, Some(3), Some(byte_col), NameRole::Field));
        let lookup = index.references_at(name, path, Some(3), Some(byte_col), NameRole::Field);
        let ReferenceLookup::Ready(list) = lookup else {
            panic!("{lookup:?}");
        };
        assert_eq!(
            list.sites
                .iter()
                .map(|site| (site.line, site.access))
                .collect::<Vec<_>>(),
            [(3, ReferenceAccess::Write), (6, ReferenceAccess::Read)]
        );
    }

    #[test]
    fn self_field_navigation_preserves_same_named_method_calls() {
        let temp = TempDir::new("refs-self-method");
        let path = "src/lib.rs";
        temp.write(
            path,
            r"struct Other { active: bool }
struct View<T> { active: T }
impl<T> View<T> {
    fn active(&self) -> &T { &self.active }
    fn check(&self) { self.active(); }
}
",
        );
        let index = index_repo(&temp);
        for (line, target) in [(4, 2), (5, 4)] {
            let text = index.line_text(path, line).unwrap();
            let byte_col = u32::try_from(text.rfind("active").unwrap()).unwrap();
            let jump = index
                .resolve_at_byte("active", path, line, byte_col)
                .unwrap();
            assert!(jump.unique);
            assert_eq!(jump.best.start_line, target);
        }
    }

    #[test]
    fn two_fields_do_not_share_an_unresolved_use() {
        let temp = TempDir::new("refs-two-fields");
        fs::write(
            temp.join("a.rs"),
            "struct A { name: u8 }\nfn read_a(a: &A) -> u8 { a.name }\n",
        )
        .unwrap();
        fs::write(
            temp.join("b.rs"),
            "struct B { name: u8 }\nfn read_b(b: &B) -> u8 { b.name }\n",
        )
        .unwrap();
        fs::write(
            temp.join("c.rs"),
            "fn read_c(a: &crate::A) -> u8 { a.name }\n",
        )
        .unwrap();
        let index = index_repo(&temp);
        let left = at(&index, "a.rs", "name", NameRole::Field);
        let right = at(&index, "b.rs", "name", NameRole::Field);
        let ReferenceLookup::Ready(left) = left else {
            panic!("{left:?}");
        };
        let ReferenceLookup::Ready(right) = right else {
            panic!("{right:?}");
        };
        assert!(left.sites.iter().all(|site| site.path == "a.rs"));
        assert!(right.sites.iter().all(|site| site.path == "b.rs"));
        assert_eq!(left.sites.len(), 1);
        assert_eq!(right.sites.len(), 1);
        let text = index.line_text("c.rs", 1).unwrap();
        let column = u32::try_from(text.find("name").unwrap()).unwrap();
        assert!(!index.offers_references("name", "c.rs", Some(1), Some(column), NameRole::Field));
    }

    #[test]
    fn a_function_lists_calls_and_value_passes() {
        let temp = TempDir::new("refs-fn");
        fs::write(
            temp.join("lib.rs"),
            "\
fn target() {}
fn caller() { target(); }
fn pass() { let _ = callback(target); }
fn callback(f: fn()) { f(); }
",
        )
        .unwrap();
        let index = index_repo(&temp);
        let list = at(&index, "lib.rs", "target", NameRole::Value);
        let ReferenceLookup::Ready(list) = list else {
            panic!("{list:?}");
        };
        assert!(!list.tracks_access());
        let mut kinds: Vec<_> = list.sites.iter().map(|site| site.access).collect();
        kinds.sort_by_key(|access| access.label());
        assert_eq!(
            kinds,
            vec![ReferenceAccess::Call, ReferenceAccess::Value],
            "{:?}",
            list.sites
        );
    }

    #[test]
    fn a_unique_const_lists_a_read_in_another_file() {
        let temp = TempDir::new("refs-const");
        fs::write(
            temp.join("lib.rs"),
            "const LIMIT: u8 = 1;\nfn here() -> u8 { LIMIT }\n",
        )
        .unwrap();
        fs::write(temp.join("other.rs"), "fn there() -> u8 { LIMIT }\n").unwrap();
        let index = index_repo(&temp);
        let list = at(&index, "lib.rs", "LIMIT", NameRole::Value);
        let ReferenceLookup::Ready(list) = list else {
            panic!("{list:?}");
        };
        assert_eq!(list.kind, "const");
        assert!(list.tracks_access());
        assert!(
            list.sites
                .iter()
                .any(|site| { site.path == "other.rs" && site.access == ReferenceAccess::Read }),
            "{:?}",
            list.sites
        );
        let text = index.line_text("other.rs", 1).unwrap();
        let column = u32::try_from(text.find("LIMIT").unwrap()).unwrap();
        let marks = index.occurrence_marks("other.rs", 1, column, "LIMIT");
        assert_eq!(marks, index.marks_for_address("other.rs", &list.address));
        assert_eq!(marks.len(), 1);
        assert_eq!(&text[marks[0].start..marks[0].end], "LIMIT");
        assert!(index.offers_references(
            "LIMIT",
            "other.rs",
            Some(1),
            Some(column),
            NameRole::Value
        ));
    }

    #[test]
    fn test_references_do_not_displace_production_uses() {
        use crate::symbols::TestVisibility::{IncludeTests, ProductionOnly};
        let temp = TempDir::new("test-reference-cap");
        let reads = "    let _ = LIMIT;\n".repeat(super::REFERENCE_CAP);
        temp.write(
            "lib.rs",
            &format!(
                "const LIMIT: u8 = 1;
#[test] fn checks_limit() {{
{reads}}}
#[tokio::test] async fn checks_async() {{ let _ = LIMIT; }}
fn production() -> u8 {{ LIMIT }}"
            ),
        );
        let index = index_repo(&temp);
        let ReferenceLookup::Ready(list) = at(&index, "lib.rs", "LIMIT", NameRole::Value) else {
            panic!("expected LIMIT references");
        };
        let mut visible = list.visible_sites(ProductionOnly);
        assert_eq!(visible.next().unwrap().1.enclosing, "production");
        assert!(visible.next().is_none());
        assert_eq!(list.omitted_for(ProductionOnly), 0);
        assert_eq!(
            list.visible_sites(IncludeTests).count(),
            super::REFERENCE_CAP
        );
        assert_eq!(list.omitted_for(IncludeTests), 2);
    }

    #[test]
    fn marks_include_imports_and_reads_beyond_the_reference_list_cap() {
        let temp = TempDir::new("uncapped-marks");
        temp.write("lib.rs", "pub const LIMIT: u8 = 1;");
        let reads = "    let _ = LIMIT;\n".repeat(super::REFERENCE_CAP);
        let path = "other.rs";
        temp.write(path, &format!("use crate::LIMIT;\nfn read() {{\n{reads}}}"));
        let index = index_repo(&temp);
        let ReferenceLookup::Ready(list) = at(&index, "lib.rs", "LIMIT", NameRole::Value) else {
            panic!("expected LIMIT references");
        };
        assert_eq!(list.omitted, 1);
        let marks = index.marks_for_address(path, &list.address);
        assert_eq!(marks.len(), super::REFERENCE_CAP + 1);
        assert_eq!(marks[0].line, 1);
        assert_eq!(
            marks.last().unwrap().line,
            u32::try_from(super::REFERENCE_CAP).unwrap() + 2
        );
    }

    #[test]
    fn two_consts_do_not_share_an_unresolved_use() {
        let temp = TempDir::new("refs-two-consts");
        fs::write(temp.join("a.rs"), "const LIMIT: u8 = 1;\n").unwrap();
        fs::write(temp.join("b.rs"), "const LIMIT: u8 = 2;\n").unwrap();
        fs::write(temp.join("c.rs"), "fn read() -> u8 { LIMIT }\n").unwrap();
        let index = index_repo(&temp);
        for path in ["a.rs", "b.rs"] {
            let list = at(&index, path, "LIMIT", NameRole::Value);
            let ReferenceLookup::Ready(list) = list else {
                panic!("{path} {list:?}");
            };
            assert_eq!(index.marks_for_address("c.rs", &list.address), Vec::new());
            assert!(
                list.sites.iter().all(|site| site.path != "c.rs"),
                "{path} {:?}",
                list.sites
            );
        }
        let text = index.line_text("c.rs", 1).unwrap();
        let column = u32::try_from(text.find("LIMIT").unwrap()).unwrap();
        assert!(!index.offers_references("LIMIT", "c.rs", Some(1), Some(column), NameRole::Value));
    }

    #[test]
    fn rust_enum_qualifiers_are_type_mentions_in_the_resolved_module() {
        let temp = TempDir::new("refs-enum-qualifiers");
        fs::create_dir(temp.join("src")).unwrap();
        fs::write(temp.join("src/lib.rs"), "mod ui; mod other; mod jobs;\n").unwrap();
        fs::write(
            temp.join("src/ui.rs"),
            "pub enum OpenKind { Reconcile }\nfn local() { let _ = OpenKind::Reconcile; }\n",
        )
        .unwrap();
        fs::write(
            temp.join("src/other.rs"),
            "pub enum OpenKind { Reconcile }\n",
        )
        .unwrap();
        fs::write(
            temp.join("src/jobs.rs"),
            "\
fn start() {
    let _ = crate::ui::OpenKind::Reconcile;
    let _ = crate::other::OpenKind::Reconcile;
    let _ = crate::ui::OpenKind::missing;
    let _ = crate::missing::OpenKind::Reconcile;
}
",
        )
        .unwrap();

        let index = index_repo(&temp);
        let result = at(&index, "src/ui.rs", "OpenKind", NameRole::Value);
        let ReferenceLookup::Ready(list) = &result else {
            panic!("{result:?}");
        };
        assert_eq!(
            list.sites
                .iter()
                .map(|site| (site.path.as_str(), site.line, site.access))
                .collect::<Vec<_>>(),
            [
                ("src/jobs.rs", 2, ReferenceAccess::Type),
                ("src/ui.rs", 2, ReferenceAccess::Type)
            ]
        );
        let site = &list.sites[0];
        assert_eq!(
            &index.line_text(&site.path, site.line).unwrap()[site.start..site.end],
            "OpenKind"
        );
        assert_eq!(
            index.references_at(
                "OpenKind",
                &site.path,
                Some(site.line),
                Some(u32::try_from(site.start).unwrap()),
                NameRole::Value
            ),
            result
        );
    }

    #[test]
    fn local_enum_qualifier_shadows_outer_enum_but_not_explicit_crate_path() {
        let temp = TempDir::new("enum-shadow");
        temp.write(
            "src/lib.rs",
            "\
enum E { A }
fn local() {
    enum E { A }
    let _ = E::A;
    let _ = crate::E::A;
}
",
        );
        let index = index_repo(&temp);
        for (line, declaration) in [(4, 3), (5, 1)] {
            let text = index.line_text("src/lib.rs", line).unwrap();
            let column = u32::try_from(text.find('E').unwrap()).unwrap();
            let ReferenceLookup::Ready(list) =
                index.references_at("E", "src/lib.rs", Some(line), Some(column), NameRole::Value)
            else {
                panic!("unresolved E on line {line}");
            };
            assert_eq!(list.line, declaration);
            assert_eq!(list.sites.len(), 1);
            assert_eq!(list.sites[0].line, line);
            assert_eq!(list.sites[0].access, ReferenceAccess::Type);
        }
    }

    #[test]
    fn enum_qualifiers_follow_named_imports_and_block_shadowing() {
        let temp = TempDir::new("enum-binding");
        temp.write("src/lib.rs", "mod ui; mod jobs;\n");
        temp.write("src/ui.rs", "pub enum E { A }\n");
        temp.write(
            "src/jobs.rs",
            "\
use crate::ui::E;
fn imported() { let _ = E::A; }
fn local() {
    enum E { A }
    let _ = E::A;
    { use crate::ui::E; let _ = E::A; }
    let _ = E::A;
}
fn alias() { use crate::ui::E as Other; let _ = Other::A; }
",
        );
        let index = index_repo(&temp);
        let lookup = |line: u32, name: &str| {
            let text = index.line_text("src/jobs.rs", line).unwrap();
            let column = u32::try_from(text.rfind(name).unwrap()).unwrap();
            let ReferenceLookup::Ready(list) = index.references_at(
                name,
                "src/jobs.rs",
                Some(line),
                Some(column),
                NameRole::Value,
            ) else {
                panic!("unresolved {name} on line {line}");
            };
            list
        };
        let imported = lookup(2, "E");
        assert_eq!(imported.path, "src/ui.rs");
        assert_eq!(lookup(6, "E"), imported);
        assert_eq!(lookup(9, "Other"), imported);
        let local = lookup(5, "E");
        assert_eq!(local.path, "src/jobs.rs");
        assert_eq!(local.line, 4);
        assert_eq!(lookup(7, "E"), local);
        let type_lines = |list: &super::ReferenceList| {
            list.sites
                .iter()
                .filter(|site| site.access == ReferenceAccess::Type)
                .map(|site| site.line)
                .collect::<Vec<_>>()
        };
        assert_eq!(type_lines(&imported), [2, 6, 9]);
        assert_eq!(type_lines(&local), [5, 7]);

        let path = "src/jobs.rs";
        let alias = index.line_text(path, 9).unwrap();
        let column = u32::try_from(alias.rfind("Other").unwrap()).unwrap();
        let marks = index.occurrence_marks(path, 9, column, "Other");
        assert_eq!(marks, index.marks_for_address(path, &imported.address));
        assert_eq!(
            marks
                .iter()
                .map(|m| (m.line, m.start, m.end))
                .collect::<Vec<_>>(),
            imported
                .sites
                .iter()
                .filter(|s| s.path == path)
                .map(|s| (s.line, s.start, s.end))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_type_mention_stays_with_the_type() {
        let temp = TempDir::new("refs-type");
        fs::write(
            temp.join("lib.rs"),
            "\
struct Parser;
fn parser() {}
fn here(value: Parser) {}
fn note(value: parser) {}
",
        )
        .unwrap();
        fs::write(temp.join("other.rs"), "fn abroad(value: Parser) {}\n").unwrap();
        let index = index_repo(&temp);
        let function = at(&index, "lib.rs", "parser", NameRole::Value);
        let ReferenceLookup::Ready(function) = function else {
            panic!("{function:?}");
        };
        assert!(
            function
                .sites
                .iter()
                .all(|site| site.access != ReferenceAccess::Type),
            "{:?}",
            function.sites
        );
        let kind = at(&index, "lib.rs", "Parser", NameRole::Value);
        let ReferenceLookup::Ready(kind) = kind else {
            panic!("{kind:?}");
        };
        assert_eq!(kind.kind, "struct");
        assert!(
            kind.sites
                .iter()
                .any(|site| { site.path == "other.rs" && site.access == ReferenceAccess::Type }),
            "{:?}",
            kind.sites
        );
        assert!(
            kind.sites.iter().any(|site| {
                site.path == "lib.rs"
                    && site.access == ReferenceAccess::Type
                    && site.preview.contains("Parser")
            }),
            "{:?}",
            kind.sites
        );
        let note = index.line_text("lib.rs", 4).unwrap();
        let column = u32::try_from(note.find("parser").unwrap()).unwrap();
        let mention =
            index.references_at("parser", "lib.rs", Some(4), Some(column), NameRole::Value);
        assert!(
            matches!(
                mention,
                ReferenceLookup::Missing | ReferenceLookup::Ambiguous
            ),
            "a type mention of a function name is not that function, {mention:?}"
        );
    }
}
