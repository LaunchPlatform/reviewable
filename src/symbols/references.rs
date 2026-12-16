//! Every use of one symbol.
//!
//! A row is a name the index already tied to that symbol: a read, a write, a
//! call, a function passed by value, a type mention, or an import. The
//! definition itself is not a row. A binding, a field, or a const keeps the
//! read or write the grammar recorded. Two locals that share a spelling stay
//! apart because each use points at one symbol address. A field use in
//! another file is included only when the repository has one field of that
//! name. Several fields stay unresolved rather than guessing. A pattern
//! `Nav { field: local }` reads `field`. A shorthand `Nav { field }` is one
//! token, so it stays the local and is not also a field write or a field read.

use std::collections::HashMap;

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
use super::occurrences::SourceAt;
use super::occurrences::source_at;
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
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) access: ReferenceAccess,
    /// Function that contains the use. Empty at file scope.
    pub(crate) enclosing: String,
    pub(crate) preview: String,
}

/// The symbol and the uses that point at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReferenceList {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) address: String,
    pub(crate) sites: Vec<ReferenceSite>,
    /// Uses past [`REFERENCE_CAP`], after sorting by path and line.
    pub(crate) omitted: usize,
}

impl ReferenceList {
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

#[derive(Clone, Copy)]
enum Cover {
    Symbol(usize),
    External,
}

impl SymbolIndex {
    pub(super) fn rebuild_references(&mut self) {
        let refs = {
            let locators = locator_index(&self.symbols);
            let fields = sole_names(&self.symbols, Symbol::is_field);
            let named = sole_names(&self.symbols, |symbol| {
                symbol.kind != "binding" && symbol.kind != "field"
            });
            let calls = call_targets(self, &locators);
            let semantic = spans_by_file(self.semantic_spans());
            let maps = TargetMaps {
                fields: &fields,
                named: &named,
                calls: &calls,
            };
            let mut refs = vec![Vec::new(); self.symbols.len()];
            for (file_index, file) in self.files.iter().enumerate() {
                let Ok(file_id) = u32::try_from(file_index) else {
                    continue;
                };
                let spans = semantic.get(file.path.as_str()).map(Vec::as_slice);
                for (site_index, site) in file.model.sites.iter().enumerate() {
                    let Some(target) = site_target(self, file_id, &file.path, site, spans, &maps)
                    else {
                        continue;
                    };
                    let Some(bucket) = refs.get_mut(target) else {
                        continue;
                    };
                    let Ok(site_id) = u32::try_from(site_index) else {
                        continue;
                    };
                    bucket.push((file_id, site_id));
                }
            }
            refs
        };
        self.ref_sites = refs;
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

    fn list_for(&self, symbol_index: usize) -> ReferenceList {
        let symbol = &self.symbols[symbol_index];
        let mut sites = Vec::new();
        let empty: &[(u32, u32)] = &[];
        let records = self
            .ref_sites
            .get(symbol_index)
            .map_or(empty, Vec::as_slice);
        for &(file_id, site_id) in records {
            if let Some(site) = self.site_row(file_id, site_id) {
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
        sites.truncate(REFERENCE_CAP);
        ReferenceList {
            name: symbol.name.clone(),
            kind: symbol.kind.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            address: symbol.address.clone(),
            sites,
            omitted,
        }
    }

    fn site_row(&self, file_id: u32, site_id: u32) -> Option<ReferenceSite> {
        let file_index = crate::idx(file_id);
        let file = self.files.get(file_index)?;
        let site = file.model.sites.get(crate::idx(site_id))?;
        let line = line_of_byte(&file.model, site.start);
        let line_at = line_start(&file.model, line);
        let source_line = self.line_text(&file.path, line).unwrap_or("");
        let rel_start = site.start.saturating_sub(line_at);
        let rel_end = site.end.saturating_sub(line_at);
        let (start, end) = char_columns(source_line, rel_start, rel_end);
        Some(ReferenceSite {
            path: file.path.clone(),
            line,
            start,
            end,
            access: ReferenceAccess::from_kind(site.ref_kind),
            enclosing: self.enclosing_name(file_index, site.origin),
            preview: preview_line(source_line),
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
        match source_at(&file.source, absolute) {
            SourceAt::String | SourceAt::PlainComment => return Some(Pick::Missing),
            SourceAt::Code | SourceAt::OuterDoc { .. } | SourceAt::InnerDoc => {}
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
    fields: &'a HashMap<&'a str, usize>,
    named: &'a HashMap<&'a str, usize>,
    calls: &'a HashMap<(&'a str, u32), usize>,
}

fn site_target(
    index: &SymbolIndex,
    file_id: u32,
    path: &str,
    site: &PackedSite,
    spans: Option<&[&SpanHit]>,
    maps: &TargetMaps<'_>,
) -> Option<usize> {
    if let Some(spans) = spans {
        match cover(spans, site.start) {
            Some(Cover::Symbol(target)) => return Some(target),
            Some(Cover::External) => return None,
            None => {}
        }
    }
    if site.target != NONE {
        return index.symbol_position(file_id, site.target);
    }
    let name = index
        .files
        .get(crate::idx(file_id))?
        .model
        .strings
        .get(crate::idx(site.name))?;
    if matches!(site.ref_kind, REF_CALL | REF_VALUE) {
        return maps.calls.get(&(path, site.start)).copied();
    }
    let file = index.files.get(crate::idx(file_id))?;
    if matches!(site.ref_kind, REF_READ | REF_WRITE)
        && span_hit(&file.model.field_spans, site.start)
    {
        return maps.fields.get(name.as_str()).copied();
    }
    if matches!(site.ref_kind, REF_TYPE | REF_IMPORT) {
        return maps.named.get(name.as_str()).copied();
    }
    None
}

fn cover(spans: &[&SpanHit], byte: u32) -> Option<Cover> {
    let mut best: Option<(u32, SpanTarget)> = None;
    for span in spans {
        if byte < span.start || byte >= span.end {
            continue;
        }
        let width = span.end.saturating_sub(span.start);
        if best.as_ref().is_none_or(|(seen, _)| width < *seen) {
            best = Some((width, span.target));
        }
    }
    match best?.1 {
        SpanTarget::Indexed(index) => Some(Cover::Symbol(index)),
        SpanTarget::Module(_) => Some(Cover::External),
    }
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
        let Some((_, fragment)) = symbol.address.split_once('#') else {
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
    let (path, fragment) = target.split_once('#')?;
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

fn preview_line(line: &str) -> String {
    let trimmed = line.trim();
    let mut out = String::new();
    for ch in trimmed.chars().take(120) {
        out.push(ch);
    }
    if trimmed.chars().nth(120).is_some() {
        out.push('…');
    }
    out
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
}
