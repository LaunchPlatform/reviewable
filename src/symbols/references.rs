//! Repository-wide reference lookup for any indexed symbol.
//!
//! Functions, local bindings, parameters, constants, fields, structs, enums,
//! traits, and type aliases all use the same published file model. Local
//! bindings stay strictly inside their defining file. Top-level items gather
//! same-file resolved sites, cross-file call sites, unique cross-file sites,
//! and any semantic links returned by `rust-analyzer`.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use reviewable_model::Address;
use reviewable_model::Focus;
use reviewable_model::KIND_VAR;
use reviewable_model::NONE;
use reviewable_model::PackedFile;
use reviewable_model::PackedSym;
use reviewable_model::model::CALL_DYNAMIC;
use reviewable_model::model::CALL_METHOD;
use reviewable_model::model::KIND_IMPL;
use reviewable_model::model::PackedSite;
use reviewable_model::model::REF_CALL;
use reviewable_model::model::REF_IMPORT;
use reviewable_model::model::REF_TYPE;
use reviewable_model::model::REF_VALUE;
use reviewable_model::model::REF_WRITE;
use reviewable_model::model::ROLE_CLOSURE;
use reviewable_model::model::ROLE_CONSTRUCTOR;
use reviewable_model::model::ROLE_LOCAL;
use reviewable_model::model::ROLE_METHOD;
use reviewable_model::model::ROLE_NESTED;
use reviewable_model::model::ROLE_PARAM;

use super::BINDING;
use super::NameRole;
use super::Symbol;
use super::SymbolIndex;
use super::call_targets_symbol;
use super::modules::is_path_keyword;
use super::occurrences::name_range;
use super::packed::line_of_byte;
use super::packed::line_start;
use super::packed::span_hit;
use super::packed::string_id;

/// How a reference site uses the target symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReferenceKind {
    /// A direct function or method call (`foo()` or `x.foo()`).
    Call,
    /// A function or symbol passed as a value (`map(foo)`).
    Value,
    /// Reading a variable, constant, field, or other value.
    Read,
    /// Assigning to or mutating a variable or field.
    Write,
    /// A type position (`x: Foo`, `impl Foo`).
    Type,
    /// An import statement (`use a::Foo`, `import { Foo }`).
    Import,
}

impl ReferenceKind {
    /// Short lowercase badge label for this reference kind.
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Value => "value",
            Self::Read => "read",
            Self::Write => "write",
            Self::Type => "type",
            Self::Import => "import",
        }
    }
}

/// One resolved use of a symbol in the indexed tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SymbolReference {
    /// Repository-relative file path.
    pub(crate) path: String,
    /// 1-based line number.
    pub(crate) line: u32,
    /// 0-based character column where the reference starts on `line`.
    pub(crate) start_col: usize,
    /// 0-based character column just past the end of the reference on `line`.
    pub(crate) end_col: usize,
    /// How this site uses the target symbol.
    pub(crate) kind: ReferenceKind,
    /// Enclosing symbol name (usually the enclosing function), if any.
    pub(crate) enclosing: Option<String>,
    /// True when this reference sits inside a test function.
    pub(crate) test: bool,
    /// Raw source text of `line` without its trailing newline.
    pub(crate) line_text: String,
    /// `reviewable://` reference address for this use.
    pub(crate) address: String,
}

/// Every resolved reference to one symbol in the indexed tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReferenceList {
    /// Target symbol display name.
    pub(crate) target: String,
    /// Target symbol kind (`"function"`, `"binding"`, `"struct"`, `"const"`, ...).
    pub(crate) kind: String,
    /// Target symbol address (`reviewable://...`).
    pub(crate) address: String,
    /// File where the target symbol is defined.
    pub(crate) path: String,
    /// 1-based line where the target symbol is defined.
    pub(crate) line: u32,
    /// True when the target symbol is a function (so a call path is also available).
    pub(crate) is_function: bool,
    /// How many non-binding definitions in the tree share this name (`1` for local bindings).
    pub(crate) definitions: usize,
    /// Resolved uses of the target symbol, defining file first, then path, line, column.
    pub(crate) references: Vec<SymbolReference>,
}

impl ReferenceList {
    /// True when at least one reference sits inside a test function.
    #[must_use]
    pub(crate) fn has_tests(&self) -> bool {
        self.references.iter().any(|item| item.test)
    }

    /// Number of distinct files represented in `refs`.
    #[must_use]
    pub(crate) fn file_count(refs: &[&SymbolReference]) -> usize {
        let paths: BTreeSet<&str> = refs.iter().map(|item| item.path.as_str()).collect();
        paths.len()
    }
}

#[derive(Clone, Copy)]
struct RawRef {
    end: u32,
    kind: ReferenceKind,
    origin_packed: u32,
}

impl SymbolIndex {
    /// True when this occurrence resolves to one indexed symbol with an address
    /// so a References list can be opened for it.
    pub(crate) fn shows_references(
        &self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> bool {
        self.resolve_symbol_for_references(name, from_file, line, column, role)
            .is_some()
    }

    /// Resolves one occurrence to the unique indexed symbol whose references can be listed.
    pub(crate) fn resolve_symbol_for_references(
        &self,
        name: &str,
        from_file: &str,
        line: Option<u32>,
        column: Option<u32>,
        role: NameRole,
    ) -> Option<&Symbol> {
        if name.is_empty() || is_path_keyword(name) {
            return None;
        }
        if let (Some(line), Some(byte_col)) = (line, column) {
            let index = self.hovered_symbol(from_file, line, byte_col, name)?;
            let symbol = self.symbols.get(index)?;
            return (!symbol.address.is_empty()).then_some(symbol);
        }
        if let Some(line) = line
            && let Some(pinned) = self.pin(name, from_file, line)
            && !pinned.best.address.is_empty()
        {
            if pinned.best.kind == "impl"
                && let Some(ty) = self.unique_type_for_impl(name)
            {
                return self.symbols.get(ty);
            }
            return Some(pinned.best);
        }
        let resolved = self.resolve_at_column(name, from_file, line, column, role)?;
        let candidate = if resolved.unique {
            resolved.best
        } else {
            let mut non_impl = std::iter::once(resolved.best)
                .chain(resolved.alternatives.iter().copied())
                .filter(|sym| sym.kind != "impl");
            let first = non_impl.next()?;
            if non_impl.next().is_some() {
                return None;
            }
            first
        };
        if candidate.kind == "impl"
            && let Some(ty) = self.unique_type_for_impl(name)
        {
            return self.symbols.get(ty);
        }
        if candidate.address.is_empty() {
            return self.symbols.iter().find(|item| {
                !item.address.is_empty()
                    && item.path == candidate.path
                    && item.start_line == candidate.start_line
                    && item.name == candidate.name
            });
        }
        Some(candidate)
    }

    /// Collects every resolved reference to the symbol at `address`.
    #[must_use]
    pub(crate) fn references_for(&self, address: &str) -> ReferenceList {
        if address.is_empty() {
            return ReferenceList::default();
        }
        let Some(target_idx) = self
            .symbols
            .iter()
            .position(|symbol| symbol.address == address)
        else {
            return ReferenceList::default();
        };
        let target = &self.symbols[target_idx];
        let origin_info = self.origin.get(target_idx).copied();
        let def_span = origin_info.and_then(|(file_idx, packed_id)| {
            let file = self.files.get(crate::idx(file_idx))?;
            let (start, end) = name_range(&file.model, packed_id)?;
            Some((crate::idx(file_idx), start, end))
        });

        let definitions = if target.kind == BINDING {
            1
        } else {
            self.symbols
                .iter()
                .filter(|sym| sym.name == target.name && sym.kind != BINDING && sym.kind != "impl")
                .count()
                .max(1)
        };

        let mut found: BTreeMap<(usize, u32), RawRef> = BTreeMap::new();

        // Pass A: same-file resolved sites.
        if let Some((origin_file_u32, origin_packed_id)) = origin_info {
            let origin_file_idx = crate::idx(origin_file_u32);
            self.collect_same_file_refs(origin_file_idx, origin_packed_id, target, &mut found);
        }

        // Pass B: cross-file (and any same-file) calls & function values from `tree.calls`.
        if target.is_function() {
            self.collect_tree_call_refs(target, &mut found);
        }

        // Pass C: cross-file non-call references for non-binding symbols.
        if target.kind != BINDING {
            self.collect_cross_file_refs(origin_info, target, &mut found);
        }

        // Pass D: semantic links (e.g. from rust-analyzer) pointing to `target`.
        self.collect_semantic_refs(target, &mut found);

        // Exclude the target's own definition token.
        if let Some((def_file, def_start, _)) = def_span {
            found.remove(&(def_file, def_start));
        }

        let mut references = Vec::with_capacity(found.len());
        for ((file_index, start), raw) in found {
            if let Some(built) = self.build_reference(file_index, start, raw, &target.name) {
                references.push(built);
            }
        }

        let target_path = target.path.as_str();
        references.sort_by(|left, right| {
            let left_home = left.path != target_path;
            let right_home = right.path != target_path;
            (left_home, left.path.as_str(), left.line, left.start_col).cmp(&(
                right_home,
                right.path.as_str(),
                right.line,
                right.start_col,
            ))
        });

        ReferenceList {
            target: target.name.clone(),
            kind: target.kind.clone(),
            address: target.address.clone(),
            path: target.path.clone(),
            line: target.start_line,
            is_function: target.is_function(),
            definitions,
            references,
        }
    }

    fn collect_same_file_refs(
        &self,
        origin_file_idx: usize,
        origin_packed_id: u32,
        target: &Symbol,
        found: &mut BTreeMap<(usize, u32), RawRef>,
    ) {
        let Some(file) = self.files.get(origin_file_idx) else {
            return;
        };
        let origin_name_id = string_id(&file.model, &target.name);
        let sole_non_impl_in_file = target.kind != BINDING
            && target.kind != "impl"
            && !target.is_field()
            && origin_name_id.is_some_and(|name_id| {
                file.model
                    .symbols
                    .iter()
                    .filter(|sym| {
                        sym.name == name_id
                            && sym.kind != KIND_VAR
                            && sym.kind != KIND_IMPL
                            && sym.kind != reviewable_model::KIND_FIELD
                    })
                    .count()
                    == 1
            });

        for site in &file.model.sites {
            let matched = if site.target == origin_packed_id {
                true
            } else if sole_non_impl_in_file && Some(site.name) == origin_name_id {
                self.matches_type_through_impl(&file.model, site, origin_name_id.unwrap_or(NONE))
            } else {
                false
            };
            if !matched {
                continue;
            }
            found
                .entry((origin_file_idx, site.start))
                .or_insert(RawRef {
                    end: site.end,
                    kind: map_ref_kind(site.ref_kind),
                    origin_packed: site.origin,
                });
        }

        if sole_non_impl_in_file && let Some(name_id) = origin_name_id {
            collect_impl_headers(origin_file_idx, file, name_id, &target.name, found);
        }
    }

    fn matches_type_through_impl(
        &self,
        model: &PackedFile,
        site: &PackedSite,
        name_id: u32,
    ) -> bool {
        let _ = self;
        if span_hit(&model.field_spans, site.start) || span_hit(&model.method_spans, site.start) {
            return false;
        }
        if site.target != NONE {
            return model
                .symbols
                .get(crate::idx(site.target))
                .is_some_and(|sym| sym.kind == KIND_IMPL && sym.name == name_id);
        }
        if site.ref_kind == REF_CALL && (site.form == CALL_METHOD || site.form == CALL_DYNAMIC) {
            return false;
        }
        !shadowed_by_local(model, name_id, site.start)
    }

    fn collect_tree_call_refs(&self, target: &Symbol, found: &mut BTreeMap<(usize, u32), RawRef>) {
        for call in &self.tree.calls {
            if !call_targets_symbol(&call.target, target) {
                continue;
            }
            let Some(call_path) = self.tree.paths.get(crate::idx(call.path_index)) else {
                continue;
            };
            let Some(&file_index) = self.file_at.get(call_path.as_str()) else {
                continue;
            };
            let kind = if call.value {
                ReferenceKind::Value
            } else {
                ReferenceKind::Call
            };
            found.entry((file_index, call.start)).or_insert(RawRef {
                end: call.end,
                kind,
                origin_packed: NONE,
            });
        }
    }

    fn collect_cross_file_refs(
        &self,
        origin_info: Option<(u32, u32)>,
        target: &Symbol,
        found: &mut BTreeMap<(usize, u32), RawRef>,
    ) {
        let origin_file_idx = origin_info.map(|(file_idx, _)| crate::idx(file_idx));
        if target.is_field() {
            self.collect_cross_file_field_refs(origin_file_idx, target, found);
            return;
        }
        self.collect_cross_file_item_refs(origin_info, origin_file_idx, target, found);
    }

    fn collect_cross_file_field_refs(
        &self,
        origin_file_idx: Option<usize>,
        target: &Symbol,
        found: &mut BTreeMap<(usize, u32), RawRef>,
    ) {
        let field_count = self
            .symbols
            .iter()
            .filter(|sym| sym.is_field() && sym.name == target.name)
            .count();
        if field_count != 1 {
            return;
        }
        for (file_index, file) in self.files.iter().enumerate() {
            if Some(file_index) == origin_file_idx {
                continue;
            }
            let Some(name_id) = string_id(&file.model, &target.name) else {
                continue;
            };
            for site in &file.model.sites {
                if site.name != name_id || site.target != NONE {
                    continue;
                }
                if !span_hit(&file.model.field_spans, site.start) {
                    continue;
                }
                found.entry((file_index, site.start)).or_insert(RawRef {
                    end: site.end,
                    kind: map_ref_kind(site.ref_kind),
                    origin_packed: site.origin,
                });
            }
        }
    }

    fn collect_cross_file_item_refs(
        &self,
        origin_info: Option<(u32, u32)>,
        origin_file_idx: Option<usize>,
        target: &Symbol,
        found: &mut BTreeMap<(usize, u32), RawRef>,
    ) {
        if let Some((file_idx, packed_id)) = origin_info
            && let Some(origin_sym) = self
                .files
                .get(crate::idx(file_idx))
                .and_then(|file| file.model.symbols.get(crate::idx(packed_id)))
            && is_scoped_member(origin_sym)
        {
            return;
        }
        if target.kind == "impl" {
            return;
        }
        let unique_tree_def = self
            .symbols
            .iter()
            .filter(|sym| {
                sym.name == target.name
                    && sym.kind != BINDING
                    && sym.kind != "impl"
                    && !sym.is_field()
            })
            .count()
            == 1;
        if !unique_tree_def {
            return;
        }
        for (file_index, file) in self.files.iter().enumerate() {
            if Some(file_index) == origin_file_idx {
                continue;
            }
            let Some(name_id) = string_id(&file.model, &target.name) else {
                continue;
            };
            for site in &file.model.sites {
                if !cross_file_site_matches(&file.model, site, name_id, target) {
                    continue;
                }
                found.entry((file_index, site.start)).or_insert(RawRef {
                    end: site.end,
                    kind: map_ref_kind(site.ref_kind),
                    origin_packed: site.origin,
                });
            }
            if !target.is_function() {
                collect_impl_headers(file_index, file, name_id, &target.name, found);
            }
        }
    }

    fn collect_semantic_refs(&self, target: &Symbol, found: &mut BTreeMap<(usize, u32), RawRef>) {
        for (file_path, start, end) in
            self.semantic_refs_to(&target.path, target.start_line, &target.name)
        {
            let Some(&file_index) = self.file_at.get(file_path) else {
                continue;
            };
            let Some(file) = self.files.get(file_index) else {
                continue;
            };
            let (kind, origin_packed) = file
                .model
                .sites
                .iter()
                .find(|site| site.start == start)
                .map_or((ReferenceKind::Read, NONE), |site| {
                    (map_ref_kind(site.ref_kind), site.origin)
                });
            found.entry((file_index, start)).or_insert(RawRef {
                end,
                kind,
                origin_packed,
            });
        }
    }

    fn build_reference(
        &self,
        file_index: usize,
        start: u32,
        raw: RawRef,
        expected_name: &str,
    ) -> Option<SymbolReference> {
        let file = self.files.get(file_index)?;
        let start_usize = usize::try_from(start).ok()?;
        let end_usize = usize::try_from(raw.end).ok()?;
        if end_usize <= start_usize
            || end_usize > file.source.len()
            || !file.source.is_char_boundary(start_usize)
            || !file.source.is_char_boundary(end_usize)
        {
            return None;
        }
        if &file.source[start_usize..end_usize] != expected_name {
            return None;
        }
        let line = line_of_byte(&file.model, start);
        let line_at = usize::try_from(line_start(&file.model, line)).unwrap_or(0);
        if line_at > start_usize || !file.source.is_char_boundary(line_at) {
            return None;
        }
        let line_text = self.line_text(&file.path, line).unwrap_or("").to_owned();
        let start_col = file.source[line_at..start_usize].chars().count();
        let end_col = start_col + file.source[start_usize..end_usize].chars().count();
        let (enclosing, test) = self.enclosing_info(file_index, raw.origin_packed, start);
        let address = Address::worktree(&file.path)
            .with_focus(Focus::Reference {
                start,
                end: raw.end,
            })
            .to_string();
        Some(SymbolReference {
            path: file.path.clone(),
            line,
            start_col,
            end_col,
            kind: raw.kind,
            enclosing,
            test,
            line_text,
            address,
        })
    }

    fn enclosing_info(
        &self,
        file_index: usize,
        origin_packed: u32,
        byte: u32,
    ) -> (Option<String>, bool) {
        let Some(file) = self.files.get(file_index) else {
            return (None, false);
        };
        let mut current = if origin_packed == NONE {
            tightest_enclosing(&file.model, byte)
        } else {
            origin_packed
        };
        let mut enclosing = None;
        let mut test = false;
        for _ in 0..32 {
            if current == NONE {
                break;
            }
            let Some(sym) = file.model.symbols.get(crate::idx(current)) else {
                break;
            };
            if enclosing.is_none()
                && let Some(name) = file.model.strings.get(crate::idx(sym.name))
                && !name.is_empty()
            {
                enclosing = Some(name.clone());
            }
            if self.packed_is_test(file_index, current) {
                test = true;
            }
            current = sym.parent;
        }
        (enclosing, test)
    }
}

fn collect_impl_headers(
    file_index: usize,
    file: &super::IndexedSource,
    name_id: u32,
    target_name: &str,
    found: &mut BTreeMap<(usize, u32), RawRef>,
) {
    for (index, sym) in file.model.symbols.iter().enumerate() {
        if sym.kind != KIND_IMPL || sym.name != name_id {
            continue;
        }
        let Ok(packed_id) = u32::try_from(index) else {
            continue;
        };
        let Some((start, end)) = name_range(&file.model, packed_id) else {
            continue;
        };
        let start_usize = crate::idx(start);
        let end_usize = crate::idx(end);
        if file
            .source
            .get(start_usize..end_usize)
            .is_some_and(|slice| slice == target_name)
        {
            found.entry((file_index, start)).or_insert(RawRef {
                end,
                kind: ReferenceKind::Type,
                origin_packed: sym.parent,
            });
        }
    }
}

fn cross_file_site_matches(
    model: &PackedFile,
    site: &PackedSite,
    name_id: u32,
    target: &Symbol,
) -> bool {
    if site.name != name_id {
        return false;
    }
    if span_hit(&model.field_spans, site.start) || span_hit(&model.method_spans, site.start) {
        return false;
    }
    if target.is_function() && (site.ref_kind == REF_CALL || site.ref_kind == REF_VALUE) {
        return false;
    }
    if !target.is_function()
        && site.ref_kind == REF_CALL
        && (site.form == CALL_METHOD || site.form == CALL_DYNAMIC)
    {
        return false;
    }
    if site.target == NONE {
        !shadowed_by_local(model, name_id, site.start)
    } else {
        !target.is_function()
            && model
                .symbols
                .get(crate::idx(site.target))
                .is_some_and(|sym| sym.kind == KIND_IMPL && sym.name == name_id)
    }
}

fn map_ref_kind(ref_kind: u8) -> ReferenceKind {
    match ref_kind {
        REF_CALL => ReferenceKind::Call,
        REF_VALUE => ReferenceKind::Value,
        REF_WRITE => ReferenceKind::Write,
        REF_TYPE => ReferenceKind::Type,
        REF_IMPORT => ReferenceKind::Import,
        _ => ReferenceKind::Read,
    }
}

fn is_scoped_member(sym: &PackedSym) -> bool {
    matches!(
        sym.role,
        ROLE_METHOD | ROLE_CONSTRUCTOR | ROLE_NESTED | ROLE_CLOSURE | ROLE_PARAM | ROLE_LOCAL
    )
}

fn shadowed_by_local(model: &PackedFile, name_id: u32, byte: u32) -> bool {
    model.symbols.iter().any(|sym| {
        sym.name == name_id
            && sym.kind == KIND_VAR
            && sym.span_start <= byte
            && byte < sym.scope_end
    })
}

fn tightest_enclosing(model: &PackedFile, byte: u32) -> u32 {
    let mut best: Option<(u32, u32)> = None;
    for (index, sym) in model.symbols.iter().enumerate() {
        if sym.kind == KIND_VAR {
            continue;
        }
        if sym.span_start <= byte && byte < sym.span_end {
            let len = sym.span_end - sym.span_start;
            let Ok(id) = u32::try_from(index) else {
                continue;
            };
            if best.is_none_or(|(prev, _)| len < prev) {
                best = Some((len, id));
            }
        }
    }
    best.map_or(NONE, |(_, id)| id)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::ReferenceKind;
    use crate::symbols::NameRole;
    use crate::symbols::SymbolIndex;
    use crate::symbols::index_repo;
    use crate::test_support::TempDir;

    fn index_files(files: &[(&str, &str)]) -> (TempDir, SymbolIndex) {
        let dir = TempDir::new("refs");
        for (rel, body) in files {
            let full = dir.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create_dir_all");
            }
            fs::write(&full, body).expect("write");
        }
        let index = index_repo(&dir);
        (dir, index)
    }

    fn col_of(source: &str, line: u32, needle: &str) -> u32 {
        let text = source
            .lines()
            .nth(usize::try_from(line - 1).expect("line"))
            .expect("line text");
        let byte = text.find(needle).expect("needle on line");
        u32::try_from(byte).expect("u32 col")
    }

    #[test]
    fn function_references_cover_same_file_cross_file_imports_values_and_tests() {
        let a = "\
pub fn helper(n: usize) -> usize {
    n + 1
}

pub fn local_caller() -> usize {
    helper(2)
}

#[test]
fn tests_helper() {
    let out = helper(3);
    assert_eq!(out, 4);
}
";
        let b = "\
use crate::a::helper;

fn apply(f: fn(usize) -> usize) -> usize {
    f(5)
}

pub fn remote_caller() -> usize {
    let x = helper(10);
    x + apply(helper)
}
";
        let (_dir, index) = index_files(&[("src/a.rs", a), ("src/b.rs", b)]);
        let col = col_of(a, 1, "helper");
        assert!(index.shows_toolbar("helper", "src/a.rs", Some(1), Some(col), NameRole::Value));
        assert!(index.shows_references("helper", "src/a.rs", Some(1), Some(col), NameRole::Value));

        let sym = index
            .resolve_symbol_for_references(
                "helper",
                "src/a.rs",
                Some(1),
                Some(col),
                NameRole::Value,
            )
            .expect("resolved helper");
        let refs = index.references_for(&sym.address);

        assert_eq!(refs.target, "helper");
        assert!(refs.is_function);
        assert_eq!(refs.path, "src/a.rs");
        assert_eq!(refs.line, 1);

        let summary: Vec<(&str, u32, ReferenceKind, bool)> = refs
            .references
            .iter()
            .map(|r| (r.path.as_str(), r.line, r.kind, r.test))
            .collect();
        // Defining file appears first, definition line 1 is excluded.
        assert_eq!(
            summary,
            vec![
                ("src/a.rs", 6, ReferenceKind::Call, false),
                ("src/a.rs", 11, ReferenceKind::Call, true),
                ("src/b.rs", 1, ReferenceKind::Import, false),
                ("src/b.rs", 8, ReferenceKind::Call, false),
                ("src/b.rs", 9, ReferenceKind::Value, false),
            ]
        );
        assert!(refs.has_tests());
        assert_eq!(
            refs.references[0].enclosing.as_deref(),
            Some("local_caller")
        );
        assert_eq!(
            refs.references[1].enclosing.as_deref(),
            Some("tests_helper")
        );
    }

    #[test]
    fn variable_and_parameter_references_track_reads_writes_and_stay_scoped() {
        let src = "\
pub fn process(count: usize) -> usize {
    let mut total = count;
    total = total + 1;
    let _ = \"total\";
    // total in comment
    total
}

pub fn unrelated(count: usize) -> usize {
    let total = count * 2;
    total
}
";
        let (_dir, index) = index_files(&[("src/calc.rs", src)]);

        // Parameter `count` in `process`: offers References, NOT Call path.
        let count_col = col_of(src, 1, "count");
        assert!(!index.shows_toolbar(
            "count",
            "src/calc.rs",
            Some(1),
            Some(count_col),
            NameRole::Value
        ));
        assert!(index.shows_references(
            "count",
            "src/calc.rs",
            Some(1),
            Some(count_col),
            NameRole::Value
        ));
        let count_sym = index
            .resolve_symbol_for_references(
                "count",
                "src/calc.rs",
                Some(1),
                Some(count_col),
                NameRole::Value,
            )
            .expect("count param");
        let count_refs = index.references_for(&count_sym.address);
        assert_eq!(count_refs.target, "count");
        assert!(!count_refs.is_function);
        assert_eq!(count_refs.references.len(), 1);
        assert_eq!(count_refs.references[0].line, 2);
        assert_eq!(count_refs.references[0].kind, ReferenceKind::Read);

        // Local variable `total` in `process`: captures write and reads, ignores string, comment, and `unrelated`.
        let total_col = col_of(src, 2, "total");
        let total_sym = index
            .resolve_symbol_for_references(
                "total",
                "src/calc.rs",
                Some(2),
                Some(total_col),
                NameRole::Value,
            )
            .expect("total local");
        let total_refs = index.references_for(&total_sym.address);
        let got: Vec<(u32, ReferenceKind)> = total_refs
            .references
            .iter()
            .map(|r| (r.line, r.kind))
            .collect();
        assert_eq!(
            got,
            vec![
                (3, ReferenceKind::Write),
                (3, ReferenceKind::Read),
                (6, ReferenceKind::Read),
            ]
        );

        // String and comment occurrences do NOT offer References.
        let str_col = col_of(src, 4, "total");
        let cmt_col = col_of(src, 5, "total");
        assert!(!index.shows_references(
            "total",
            "src/calc.rs",
            Some(4),
            Some(str_col),
            NameRole::Value
        ));
        assert!(!index.shows_references(
            "total",
            "src/calc.rs",
            Some(5),
            Some(cmt_col),
            NameRole::Value
        ));
    }

    #[test]
    fn struct_with_impl_references_work_across_files() {
        let a = "\
pub struct Widget {
    pub tally: usize,
}

impl Widget {
    pub fn make() -> Widget {
        Widget { tally: 0 }
    }
}
";
        let b = "\
use crate::a::Widget;

pub fn inspect(w: &Widget) -> usize {
    w.tally
}
";
        let (_dir, index) = index_files(&[("src/a.rs", a), ("src/b.rs", b)]);
        let widget_col = col_of(b, 3, "Widget");
        assert!(index.shows_references(
            "Widget",
            "src/b.rs",
            Some(3),
            Some(widget_col),
            NameRole::Value
        ));
        let widget_sym = index
            .resolve_symbol_for_references(
                "Widget",
                "src/b.rs",
                Some(3),
                Some(widget_col),
                NameRole::Value,
            )
            .expect("Widget from src/b.rs");
        assert_eq!(widget_sym.kind, "struct");
        let widget_refs = index.references_for(&widget_sym.address);
        let widget_lines: Vec<(&str, u32)> = widget_refs
            .references
            .iter()
            .map(|r| (r.path.as_str(), r.line))
            .collect();
        assert!(
            widget_lines.contains(&("src/a.rs", 5)),
            "impl Widget header: {widget_lines:?}"
        );
        assert!(
            widget_lines.contains(&("src/a.rs", 6)),
            "return type inside impl Widget: {widget_lines:?}"
        );
        assert!(
            widget_lines.contains(&("src/b.rs", 1)),
            "use import in src/b.rs: {widget_lines:?}"
        );
        assert!(
            widget_lines.contains(&("src/b.rs", 3)),
            "parameter type in src/b.rs: {widget_lines:?}"
        );
    }

    #[test]
    fn const_and_field_references_work_across_files() {
        let a = "\
pub const LIMIT: usize = 10;

pub struct Widget {
    pub tally: usize,
}

impl Widget {
    pub fn reset(&mut self) {
        self.tally = 0;
    }

    pub fn make() -> Widget {
        Widget { tally: LIMIT }
    }
}
";
        let b = "\
use crate::a::LIMIT;
use crate::a::Widget;

pub fn inspect(w: &Widget) -> usize {
    w.tally + LIMIT
}
";
        let (_dir, index) = index_files(&[("src/a.rs", a), ("src/b.rs", b)]);

        let limit_col = col_of(a, 1, "LIMIT");
        assert!(!index.shows_toolbar(
            "LIMIT",
            "src/a.rs",
            Some(1),
            Some(limit_col),
            NameRole::Value
        ));
        assert!(index.shows_references(
            "LIMIT",
            "src/a.rs",
            Some(1),
            Some(limit_col),
            NameRole::Value
        ));
        let limit_sym = index
            .resolve_symbol_for_references(
                "LIMIT",
                "src/a.rs",
                Some(1),
                Some(limit_col),
                NameRole::Value,
            )
            .expect("LIMIT");
        let limit_refs = index.references_for(&limit_sym.address);
        let limit_lines: Vec<(&str, u32)> = limit_refs
            .references
            .iter()
            .map(|r| (r.path.as_str(), r.line))
            .collect();
        assert_eq!(
            limit_lines,
            vec![("src/a.rs", 13), ("src/b.rs", 1), ("src/b.rs", 5)]
        );

        let tally_col = col_of(a, 4, "tally");
        let tally_sym = index
            .resolve_symbol_for_references(
                "tally",
                "src/a.rs",
                Some(4),
                Some(tally_col),
                NameRole::Field,
            )
            .expect("tally field");
        let tally_refs = index.references_for(&tally_sym.address);
        let tally_lines: Vec<(&str, u32)> = tally_refs
            .references
            .iter()
            .map(|r| (r.path.as_str(), r.line))
            .collect();
        assert_eq!(
            tally_lines,
            vec![("src/a.rs", 9), ("src/a.rs", 13), ("src/b.rs", 5)]
        );
    }

    #[test]
    fn python_variable_and_function_references_work() {
        let py = "\
def compute(factor):
    result = factor * 2
    result = result + factor
    return result

def caller():
    return compute(3)
";
        let (_dir, index) = index_files(&[("app.py", py)]);
        let factor_col = col_of(py, 1, "factor");
        let factor_sym = index
            .resolve_symbol_for_references(
                "factor",
                "app.py",
                Some(1),
                Some(factor_col),
                NameRole::Value,
            )
            .expect("python param");
        let factor_refs = index.references_for(&factor_sym.address);
        let lines: Vec<u32> = factor_refs.references.iter().map(|r| r.line).collect();
        assert_eq!(lines, vec![2, 3]);

        let fn_col = col_of(py, 1, "compute");
        let fn_sym = index
            .resolve_symbol_for_references(
                "compute",
                "app.py",
                Some(1),
                Some(fn_col),
                NameRole::Value,
            )
            .expect("python fn");
        let fn_refs = index.references_for(&fn_sym.address);
        assert_eq!(fn_refs.references.len(), 1);
        assert_eq!(fn_refs.references[0].line, 7);
        assert_eq!(fn_refs.references[0].kind, ReferenceKind::Call);
    }

    #[test]
    fn path_keywords_do_not_offer_references() {
        let src = "pub(in crate::ui) fn show() {}\n";
        let (_dir, index) = index_files(&[("src/lib.rs", src)]);
        let crate_col = col_of(src, 1, "crate");
        assert!(!index.shows_references(
            "crate",
            "src/lib.rs",
            Some(1),
            Some(crate_col),
            NameRole::Value
        ));
    }
}
